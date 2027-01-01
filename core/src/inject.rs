//! Puts text at the cursor of the focused application: by default through the clipboard and Ctrl+V, restoring what was
//! on the clipboard afterwards, or by simulated typing.

use crate::foreground::{App, AppKind};
use crate::settings::Insertion;
use std::sync::Mutex;
use std::thread::sleep;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData, GetClipboardSequenceNumber, OpenClipboard, RegisterClipboardFormatW,
    SetClipboardData,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, SendInput,
    VIRTUAL_KEY, VK_CONTROL, VK_INSERT, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_RCONTROL, VK_RETURN, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT, VK_V,
};
use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, HWND_MESSAGE, WINDOW_EX_STYLE, WINDOW_STYLE};
use windows::core::{PCWSTR, w};

/// Marks our own key events so the hotkey hook ignores them.
pub const SIGNATURE: usize = 0x5077_0001;
const CF_UNICODETEXT: u32 = 13;
/// How long the target gets to read the clipboard before the old contents return.
const RESTORE_AFTER: Duration = Duration::from_millis(700);
/// Clipboards larger than this aren't copied aside; the text is typed instead, which leaves them alone.
const MAX_SAVED: usize = 64 << 20;

#[derive(Debug, thiserror::Error)]
pub enum InjectError {
    #[error("{0} runs as administrator, so Windows doesn't let Sotto type into it")]
    Protected(String),
    #[error("No application has keyboard focus")]
    NoTarget,
    #[error("The clipboard is in use by another application")]
    ClipboardBusy,
    #[error("Windows blocked the simulated key presses")]
    Blocked,
}

/// One insertion at a time: the next must not mistake our text for the user's clipboard.
static BUSY: Mutex<()> = Mutex::new(());

/// Insert text into `app`, the focused application. Blocks until done, including restoring the clipboard, so call it
/// from a worker thread. `inserted` runs once the text is in.
pub fn insert(text: &str, app: Option<&App>, how: Insertion, inserted: impl FnOnce()) -> Result<(), InjectError> {
    let app = app.ok_or(InjectError::NoTarget)?;
    if app.protected {
        return Err(InjectError::Protected(app.name.clone()));
    }
    let _busy = BUSY.lock().unwrap_or_else(|e| e.into_inner());
    let text = for_target(text, app.kind);
    release_modifiers();
    if how == Insertion::Paste {
        // its own statement: inside the `if let`, the clipboard would stay open while `paste` tries to open it
        let saved = Clipboard::open()?.save();
        if let Some(saved) = saved {
            return paste(&text, app, saved, inserted);
        }
    }
    type_text(&text, app.kind)?;
    inserted();
    Ok(())
}

/// A line break in a terminal would run the command.
fn for_target(text: &str, kind: AppKind) -> String {
    if kind == AppKind::Terminal { text.split_whitespace().collect::<Vec<_>>().join(" ") } else { text.to_string() }
}

fn paste(text: &str, app: &App, saved: Vec<(u32, Vec<u8>)>, inserted: impl FnOnce()) -> Result<(), InjectError> {
    Clipboard::open()?.set_text(text, true)?;
    // SAFETY: no arguments.
    let ours = unsafe { GetClipboardSequenceNumber() };
    let sent = if app.exe.eq_ignore_ascii_case("mintty.exe") { chord(VK_SHIFT, VK_INSERT) } else { chord(VK_CONTROL, VK_V) };
    if sent.is_ok() {
        inserted();
        sleep(RESTORE_AFTER);
    }
    // SAFETY: as above. If anything else was copied meanwhile, that stays.
    if unsafe { GetClipboardSequenceNumber() } == ours {
        match Clipboard::open() {
            Ok(c) => c.restore(&saved),
            Err(e) => tracing::warn!("clipboard not restored: {e}"),
        }
    }
    sent
}

/// Put text on the clipboard for good, for the user to paste.
pub fn copy(text: &str) -> Result<(), InjectError> {
    let _busy = BUSY.lock().unwrap_or_else(|e| e.into_inner());
    Clipboard::open()?.set_text(text, false)
}

/// The open clipboard, owned by a window of our own (Windows wants an owner to accept data).
struct Clipboard {
    owner: windows::Win32::Foundation::HWND,
}

impl Clipboard {
    fn open() -> Result<Clipboard, InjectError> {
        // SAFETY: a message-only window of a built-in class, destroyed on this same thread in `drop`.
        let owner = unsafe {
            CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), PCWSTR::null(), WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, None, None)
        }
        .map_err(|_| InjectError::ClipboardBusy)?;
        for _ in 0..40 {
            // SAFETY: `owner` is a live window.
            if unsafe { OpenClipboard(Some(owner)) }.is_ok() {
                return Ok(Clipboard { owner });
            }
            sleep(Duration::from_millis(10));
        }
        // SAFETY: created above.
        let _ = unsafe { DestroyWindow(owner) };
        Err(InjectError::ClipboardBusy)
    }

    /// Copy everything on the clipboard, or None if it is too large. Formats that are drawing handles are left out:
    /// Windows recreates them from the plain-memory versions.
    fn save(&self) -> Option<Vec<(u32, Vec<u8>)>> {
        let (mut all, mut total, mut format) = (Vec::new(), 0, 0);
        loop {
            // SAFETY: the clipboard is open.
            format = unsafe { EnumClipboardFormats(format) };
            if format == 0 {
                return Some(all);
            }
            if matches!(format, 2 | 3 | 9 | 14 | 0x80..=0x8F | 0x200..=0x3FF) {
                continue;
            }
            // SAFETY: the remaining formats are global memory, valid while the clipboard is open.
            let data = unsafe {
                let Ok(h) = GetClipboardData(format) else { continue };
                let h = HGLOBAL(h.0);
                let (size, p) = (GlobalSize(h), GlobalLock(h));
                if p.is_null() {
                    continue;
                }
                total += size;
                let data = (total <= MAX_SAVED).then(|| std::slice::from_raw_parts(p.cast::<u8>(), size).to_vec());
                let _ = GlobalUnlock(h);
                data?
            };
            all.push((format, data));
        }
    }

    fn restore(&self, saved: &[(u32, Vec<u8>)]) {
        // SAFETY: the clipboard is open.
        let _ = unsafe { EmptyClipboard() };
        for (format, data) in saved {
            self.put(*format, data);
        }
    }

    /// `private` asks clipboard history and cloud sync to skip it: it's only passing through.
    fn set_text(&self, text: &str, private: bool) -> Result<(), InjectError> {
        // SAFETY: the clipboard is open and ours.
        unsafe { EmptyClipboard() }.map_err(|_| InjectError::ClipboardBusy)?;
        let wide: Vec<u8> = text.replace('\n', "\r\n").encode_utf16().chain([0]).flat_map(u16::to_ne_bytes).collect();
        if !self.put(CF_UNICODETEXT, &wide) {
            return Err(InjectError::ClipboardBusy);
        }
        if private {
            for name in [w!("ExcludeClipboardContentFromMonitorProcessing"), w!("CanIncludeInClipboardHistory"), w!("CanUploadToCloudClipboard")] {
                // SAFETY: a static string.
                self.put(unsafe { RegisterClipboardFormatW(name) }, &0u32.to_ne_bytes());
            }
        }
        Ok(())
    }

    fn put(&self, format: u32, data: &[u8]) -> bool {
        // SAFETY: the block is at least as large as `data`; the clipboard takes it over only on success.
        unsafe {
            let Ok(h) = GlobalAlloc(GMEM_MOVEABLE, data.len().max(1)) else { return false };
            let p = GlobalLock(h);
            if p.is_null() {
                let _ = GlobalFree(Some(h));
                return false;
            }
            std::ptr::copy_nonoverlapping(data.as_ptr(), p.cast(), data.len());
            let _ = GlobalUnlock(h);
            let ok = SetClipboardData(format, Some(HANDLE(h.0))).is_ok();
            if !ok {
                let _ = GlobalFree(Some(h));
            }
            ok
        }
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        // SAFETY: opened and created by this value.
        unsafe {
            let _ = CloseClipboard();
            let _ = DestroyWindow(self.owner);
        }
    }
}

fn key(vk: VIRTUAL_KEY, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: SIGNATURE } } }
}

fn send(keys: &[INPUT]) -> Result<(), InjectError> {
    // SAFETY: a valid slice of fully initialized events.
    let n = unsafe { SendInput(keys, size_of::<INPUT>() as i32) };
    if n as usize == keys.len() { Ok(()) } else { Err(InjectError::Blocked) }
}

fn chord(modifier: VIRTUAL_KEY, vk: VIRTUAL_KEY) -> Result<(), InjectError> {
    let ext = if vk == VK_INSERT { KEYEVENTF_EXTENDEDKEY } else { KEYBD_EVENT_FLAGS(0) };
    send(&[key(modifier, 0, KEYBD_EVENT_FLAGS(0)), key(vk, 0, ext), key(vk, 0, ext | KEYEVENTF_KEYUP), key(modifier, 0, KEYEVENTF_KEYUP)])
}

/// Press an unassigned key, so that letting go of the Windows key doesn't open the Start menu.
pub fn tap_dummy_key() {
    let _ = send(&[key(VIRTUAL_KEY(0xE8), 0, KEYBD_EVENT_FLAGS(0)), key(VIRTUAL_KEY(0xE8), 0, KEYEVENTF_KEYUP)]);
}

/// Wait for the user to let go of the shortcut: held modifiers would turn Ctrl+V into something else.
fn release_modifiers() {
    const ALL: [VIRTUAL_KEY; 8] = [VK_LCONTROL, VK_RCONTROL, VK_LSHIFT, VK_RSHIFT, VK_LMENU, VK_RMENU, VK_LWIN, VK_RWIN];
    // SAFETY: no pointers involved.
    let held = || ALL.into_iter().filter(|k| unsafe { GetAsyncKeyState(i32::from(k.0)) } < 0).collect::<Vec<_>>();
    let start = Instant::now();
    while !held().is_empty() {
        if start.elapsed() > Duration::from_secs(2) {
            tap_dummy_key();
            let ups: Vec<INPUT> = held().into_iter().map(|k| key(k, 0, KEYEVENTF_KEYUP)).collect();
            let _ = send(&ups);
            return;
        }
        sleep(Duration::from_millis(10));
    }
}

fn type_text(text: &str, kind: AppKind) -> Result<(), InjectError> {
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            // Enter alone sends the message in chat applications
            if matches!(kind, AppKind::Chat | AppKind::AiChat) {
                chord(VK_SHIFT, VK_RETURN)?;
            } else {
                send(&[key(VK_RETURN, 0, KEYBD_EVENT_FLAGS(0)), key(VK_RETURN, 0, KEYEVENTF_KEYUP)])?;
            }
        }
        let units: Vec<u16> = line.encode_utf16().collect();
        for part in units.chunks(32) {
            let keys: Vec<INPUT> = part
                .iter()
                .flat_map(|&u| [key(VIRTUAL_KEY(0), u, KEYEVENTF_UNICODE), key(VIRTUAL_KEY(0), u, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP)])
                .collect();
            send(&keys)?;
            sleep(Duration::from_millis(4)); // slow applications drop events from a full queue
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminals_never_get_line_breaks() {
        assert_eq!(for_target("rm a\n\nls b", AppKind::Terminal), "rm a ls b");
        assert_eq!(for_target("a\n\nb", AppKind::Email), "a\n\nb");
    }

    #[test]
    fn refuses_unreachable_targets() {
        let app = App { name: "Registry Editor".into(), protected: true, ..App::default() };
        assert!(matches!(insert("x", Some(&app), Insertion::Paste, || panic!()), Err(InjectError::Protected(_))));
        assert!(matches!(insert("x", None, Insertion::Paste, || panic!()), Err(InjectError::NoTarget)));
    }
}
