//! The global shortcut. A low-level keyboard hook, unlike RegisterHotKey, reports releases (for hold-to-talk) and
//! allows modifier-only shortcuts such as Ctrl+Win. The hook sees every key but only compares it with the shortcut:
//! keys are never stored or logged.

use crate::inject::{SIGNATURE, tap_dummy_key};
use crate::settings::Activation;
use std::collections::BTreeSet;
use std::sync::{Mutex, MutexGuard, OnceLock};
use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, GetKeyNameTextW, MAPVK_VK_TO_VSC_EX, MapVirtualKeyW};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, HC_ACTION, KBDLLHOOKSTRUCT, LLKHF_UP, MSG, PostThreadMessageW, SetTimer, SetWindowsHookExW, UnhookWindowsHookEx,
    WH_KEYBOARD_LL, WM_APP, WM_QUIT, WM_TIMER,
};

const SHIFT: u16 = 0x10;
const CTRL: u16 = 0x11;
const ALT: u16 = 0x12;
const ESC: u16 = 0x1B;
const WIN: u16 = 0x5B;

/// Another key this soon after a modifier-only shortcut means a different shortcut was intended (Ctrl+Win+Right).
const OTHER_SHORTCUT_MS: u32 = 700;

#[derive(Clone, Debug, PartialEq)]
pub enum HotkeyEvent {
    Start,
    Stop,
    Cancel,
    /// The user pressed a new shortcut while choosing one; None if they backed out with Esc.
    Chosen(Option<Vec<u16>>),
}

fn is_modifier(vk: u16) -> bool {
    matches!(vk, SHIFT | CTRL | ALT | WIN)
}

/// Left and right modifiers are one key.
fn normalize(vk: u16) -> u16 {
    match vk {
        0xA0 | 0xA1 => SHIFT,
        0xA2 | 0xA3 => CTRL,
        0xA4 | 0xA5 => ALT,
        0x5C => WIN,
        _ => vk,
    }
}

/// Whether a shortcut can be used without getting in the way of typing.
pub fn is_usable(keys: &[u16]) -> bool {
    let modifiers = keys.iter().filter(|k| is_modifier(**k)).count();
    let others = keys.len() - modifiers;
    let function_key = keys.iter().any(|k| matches!(k, 0x70..=0x87 | 0x13 | 0x91)); // F1-F24, Pause, Scroll Lock
    let beyond_shift = keys.iter().any(|k| matches!(*k, CTRL | ALT | WIN));
    match others {
        0 => modifiers >= 2,
        1 => function_key || beyond_shift,
        _ => false,
    }
}

/// Decides what key events mean. Separate from the hook so it can be tested.
struct Machine {
    keys: BTreeSet<u16>,
    activation: Activation,
    down: BTreeSet<u16>,
    swallowed: BTreeSet<u16>, // keys other applications didn't see go down
    held: Option<u32>,        // the shortcut is being held, since this time
    recording: bool,
    choosing: Option<BTreeSet<u16>>,
}

impl Machine {
    fn key(&mut self, vk: u16, down: bool, time: u32) -> (bool, Option<HotkeyEvent>) {
        let first = if down { self.down.insert(vk) } else { self.down.remove(&vk) };
        if self.choosing.is_some() {
            return (true, self.choose(vk, down));
        }
        if !down {
            let swallow = self.swallowed.remove(&vk);
            let released = self.keys.contains(&vk) && self.held.take().is_some();
            let stop = released && self.activation == Activation::Hold && self.recording;
            return (swallow, stop.then(|| self.end(HotkeyEvent::Stop)));
        }
        if !first {
            return (self.swallowed.contains(&vk), None); // auto-repeat
        }
        if vk == ESC && self.recording && self.down.len() == 1 + self.held.map_or(0, |_| self.keys.len()) {
            self.swallowed.insert(vk);
            return (true, Some(self.end(HotkeyEvent::Cancel)));
        }
        if let Some(since) = self.held {
            let modifiers_only = self.keys.iter().all(|k| is_modifier(*k));
            if modifiers_only && self.recording && time.wrapping_sub(since) < OTHER_SHORTCUT_MS {
                return (false, Some(self.end(HotkeyEvent::Cancel)));
            }
            return (false, None);
        }
        if self.down != self.keys {
            return (false, None);
        }
        self.held = Some(time);
        let swallow = !is_modifier(vk);
        if swallow {
            self.swallowed.insert(vk);
        }
        if self.recording {
            return (swallow, Some(self.end(HotkeyEvent::Stop)));
        }
        self.recording = true;
        (swallow, Some(HotkeyEvent::Start))
    }

    fn end(&mut self, e: HotkeyEvent) -> HotkeyEvent {
        self.recording = false;
        e
    }

    /// Collect keys until all are released.
    fn choose(&mut self, vk: u16, down: bool) -> Option<HotkeyEvent> {
        let chosen = self.choosing.as_mut()?;
        if down {
            if vk == ESC && chosen.is_empty() {
                self.choosing = None;
                self.swallowed.insert(vk); // its release too
                return Some(HotkeyEvent::Chosen(None));
            }
            chosen.insert(vk);
            return None;
        }
        if !self.down.is_empty() || chosen.is_empty() {
            return None;
        }
        let keys: Vec<u16> = chosen.iter().copied().collect();
        self.choosing = None;
        Some(HotkeyEvent::Chosen(Some(keys)))
    }

    /// Forget keys that are no longer down. Releases go unseen while the lock screen or a permission prompt is up.
    fn sync(&mut self, is_down: impl Fn(u16) -> bool) -> Option<HotkeyEvent> {
        if self.choosing.is_some() {
            return None;
        }
        let stale: Vec<u16> = self.down.iter().copied().filter(|k| !self.swallowed.contains(k) && !is_down(*k)).collect();
        let events: Vec<HotkeyEvent> = stale.into_iter().filter_map(|k| self.key(k, false, 0).1).collect();
        events.into_iter().next() // at most one: the first release ends the dictation
    }
}

static MACHINE: Mutex<Machine> = Mutex::new(Machine {
    keys: BTreeSet::new(),
    activation: Activation::Hold,
    down: BTreeSet::new(),
    swallowed: BTreeSet::new(),
    held: None,
    recording: false,
    choosing: None,
});
static LISTENER: OnceLock<Box<dyn Fn(HotkeyEvent) + Send + Sync>> = OnceLock::new();
static THREAD: OnceLock<u32> = OnceLock::new();
const TAP_DUMMY: u32 = WM_APP + 1;

fn machine() -> MutexGuard<'static, Machine> {
    MACHINE.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn configure(keys: &[u16], activation: Activation) {
    let mut m = machine();
    m.keys = keys.iter().map(|k| normalize(*k)).collect();
    m.activation = activation;
    m.held = None;
}

/// Tell the shortcut whether a dictation is running, as it can also start and end elsewhere. Esc is only taken from
/// other applications while one is.
pub fn set_recording(on: bool) {
    machine().recording = on;
}

/// Begin or abandon choosing a new shortcut. Keys don't reach other applications meanwhile.
pub fn choose(on: bool) {
    let mut m = machine();
    m.choosing = on.then(BTreeSet::new);
    m.down.clear();
}

/// Install the hook. `listener` runs on the hook's thread and must return at once. Call once per process.
pub fn start(listener: impl Fn(HotkeyEvent) + Send + Sync + 'static) -> Result<(), String> {
    LISTENER.set(Box::new(listener)).map_err(|_| "the shortcut is already being watched".to_string())?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("hotkey".into())
        .spawn(move || {
            // SAFETY: the hook lives on this thread, which pumps messages until told to quit.
            unsafe {
                let hook = match SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), None, 0) {
                    Ok(h) => h,
                    Err(e) => return drop(tx.send(Err(e.to_string()))),
                };
                let _ = THREAD.set(GetCurrentThreadId());
                let _ = tx.send(Ok(()));
                SetTimer(None, 0, 250, None);
                let mut msg = MSG::default();
                while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                    match msg.message {
                        TAP_DUMMY => tap_dummy_key(),
                        WM_TIMER => {
                            let event = machine().sync(physically_down);
                            report(event);
                        }
                        _ => {}
                    }
                }
                let _ = UnhookWindowsHookEx(hook);
            }
        })
        .map_err(|e| e.to_string())?;
    rx.recv().map_err(|e| e.to_string())?
}

pub fn stop() {
    if let Some(id) = THREAD.get() {
        // SAFETY: posting to a thread that may have ended just fails.
        let _ = unsafe { PostThreadMessageW(*id, WM_QUIT, WPARAM(0), LPARAM(0)) };
    }
}

fn physically_down(vk: u16) -> bool {
    // SAFETY: no pointers involved.
    let down = |k: i32| unsafe { GetAsyncKeyState(k) } < 0;
    down(i32::from(vk)) || (vk == WIN && down(0x5C))
}

fn report(event: Option<HotkeyEvent>) {
    if let (Some(e), Some(listener)) = (event, LISTENER.get()) {
        listener(e);
    }
}

unsafe extern "system" fn on_key(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: for HC_ACTION, lparam points to this structure for the duration of the call.
        let k = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        if k.dwExtraInfo != SIGNATURE {
            let (swallow, event) = {
                let mut m = machine();
                let r = m.key(normalize(k.vkCode as u16), !k.flags.contains(LLKHF_UP), k.time);
                if r.1.is_some() && m.keys.contains(&WIN)
                    && let Some(id) = THREAD.get() {
                        // SAFETY: this very thread.
                        let _ = unsafe { PostThreadMessageW(*id, TAP_DUMMY, WPARAM(0), LPARAM(0)) };
                    }
                r
            };
            report(event);
            if swallow {
                return LRESULT(1);
            }
        }
    }
    // SAFETY: passing on the arguments as received.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// A shortcut as people write it: "Ctrl + Win + Space".
pub fn describe(keys: &[u16]) -> Vec<String> {
    let order = |k: &u16| [CTRL, WIN, ALT, SHIFT].iter().position(|m| m == k).unwrap_or(9);
    let mut keys = keys.to_vec();
    keys.sort_by_key(order);
    keys.into_iter().map(name).collect()
}

fn name(vk: u16) -> String {
    match vk {
        CTRL => "Ctrl".into(),
        SHIFT => "Shift".into(),
        ALT => "Alt".into(),
        WIN => "Win".into(),
        0x13 => "Pause".into(),
        _ => {
            let mut buf = [0u16; 32];
            // SAFETY: the buffer's length is passed along with it.
            let n = unsafe {
                let scan = MapVirtualKeyW(u32::from(vk), MAPVK_VK_TO_VSC_EX);
                let extended = i32::from(scan & 0xFF00 != 0 || matches!(vk, 0x21..=0x2E)) << 24;
                GetKeyNameTextW(((scan & 0xFF) << 16) as i32 | extended, &mut buf)
            };
            if n > 0 { String::from_utf16_lossy(&buf[..n as usize]) } else { format!("Key {vk}") }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::HotkeyEvent::*;
    use super::*;

    const SPACE: u16 = 0x20;
    const RIGHT: u16 = 0x27;

    fn machine(keys: &[u16], activation: Activation) -> Machine {
        Machine {
            keys: keys.iter().copied().collect(), activation, down: BTreeSet::new(), swallowed: BTreeSet::new(),
            held: None, recording: false, choosing: None,
        }
    }

    #[test]
    fn hold_to_talk() {
        let mut m = machine(&[CTRL, WIN], Activation::Hold);
        assert_eq!(m.key(CTRL, true, 0), (false, None));
        assert_eq!(m.key(WIN, true, 10), (false, Some(Start)));
        assert_eq!(m.key(WIN, true, 500), (false, None), "auto-repeat");
        assert_eq!(m.key(0x41, true, 5000), (false, None), "a stray key later changes nothing");
        assert_eq!(m.key(0x41, false, 5050), (false, None));
        assert_eq!(m.key(CTRL, false, 6000), (false, Some(Stop)));
        assert_eq!(m.key(WIN, false, 6010), (false, None));
        assert_eq!((m.key(WIN, true, 7000).1, m.key(CTRL, true, 7010).1), (None, Some(Start)), "either order");
    }

    #[test]
    fn longer_shortcuts_are_left_alone() {
        let mut m = machine(&[CTRL, WIN], Activation::Hold);
        m.key(CTRL, true, 0);
        m.key(WIN, true, 10);
        assert_eq!(m.key(RIGHT, true, 200), (false, Some(Cancel)));
        assert_eq!(m.key(CTRL, false, 300).1, None);
        let mut m = machine(&[CTRL, WIN], Activation::Hold);
        m.key(SHIFT, true, 0);
        m.key(CTRL, true, 0);
        assert_eq!(m.key(WIN, true, 10).1, None, "Ctrl+Shift+Win is another shortcut");
    }

    #[test]
    fn toggle() {
        let mut m = machine(&[CTRL, SPACE], Activation::Toggle);
        m.key(CTRL, true, 0);
        assert_eq!(m.key(SPACE, true, 1), (true, Some(Start)), "the space isn't typed");
        assert_eq!(m.key(SPACE, true, 400), (true, None));
        assert_eq!(m.key(SPACE, false, 500), (true, None));
        assert_eq!(m.key(CTRL, false, 510), (false, None));
        assert_eq!(m.key(SPACE, true, 600), (false, None), "typing goes on");
        m.key(SPACE, false, 610);
        m.key(CTRL, true, 700);
        assert_eq!(m.key(SPACE, true, 710), (true, Some(Stop)));
    }

    #[test]
    fn escape_cancels_only_while_recording() {
        let mut m = machine(&[CTRL, WIN], Activation::Toggle);
        assert_eq!(m.key(ESC, true, 0), (false, None));
        m.key(ESC, false, 1);
        m.recording = true;
        assert_eq!(m.key(ESC, true, 2), (true, Some(Cancel)));
        assert_eq!(m.key(ESC, false, 3), (true, None));
        assert_eq!(m.key(ESC, true, 4), (false, None));
        m.key(ESC, false, 5);
        let mut m = machine(&[CTRL, WIN], Activation::Hold);
        m.key(CTRL, true, 0);
        m.key(WIN, true, 0);
        assert_eq!(m.key(ESC, true, 2000), (true, Some(Cancel)), "also while holding the shortcut");
        assert_eq!(m.key(CTRL, false, 2100).1, None);
    }

    #[test]
    fn missed_releases_end_the_dictation() {
        let mut m = machine(&[CTRL, WIN], Activation::Hold);
        m.key(CTRL, true, 0);
        m.key(WIN, true, 0);
        assert_eq!(m.sync(|_| true), None);
        assert_eq!(m.sync(|_| false), Some(Stop));
        assert!(m.down.is_empty());
    }

    #[test]
    fn choosing() {
        let mut m = machine(&[CTRL, WIN], Activation::Hold);
        m.choosing = Some(BTreeSet::new());
        assert_eq!(m.key(ALT, true, 0), (true, None));
        assert_eq!(m.key(SPACE, true, 0), (true, None));
        assert_eq!(m.key(SPACE, false, 0), (true, None));
        assert_eq!(m.key(ALT, false, 0), (true, Some(Chosen(Some(vec![ALT, SPACE])))));
        m.choosing = Some(BTreeSet::new());
        assert_eq!(m.key(ESC, true, 0), (true, Some(Chosen(None))));
        assert_eq!(m.key(ESC, false, 0), (true, None));
    }

    #[test]
    fn usable_shortcuts() {
        for ok in [&[CTRL, WIN][..], &[CTRL, SPACE], &[0x78], &[SHIFT, 0x78], &[CTRL, SHIFT, 0x44]] {
            assert!(is_usable(ok), "{ok:?}");
        }
        for bad in [&[][..], &[CTRL], &[0x41], &[SHIFT, 0x41], &[CTRL, 0x41, 0x42]] {
            assert!(!is_usable(bad), "{bad:?}");
        }
        assert_eq!(describe(&[SHIFT, CTRL, 0x78]), ["Ctrl", "Shift", "F9"]);
    }
}
