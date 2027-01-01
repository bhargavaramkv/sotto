//! Which application will receive the text. The window title only helps classify browser tabs; it is never stored,
//! logged or sent anywhere.

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND};
use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, OpenProcess, OpenProcessToken, PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetForegroundWindow, GetWindowTextW, GetWindowThreadProcessId};
use windows::core::PWSTR;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AppKind {
    Ide,
    Terminal,
    Email,
    Chat,
    AiChat,
    Editor,
    #[default]
    Other,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct App {
    pub exe: String,
    /// Shown to the user: "VS Code", "Gmail".
    pub name: String,
    pub kind: AppKind,
    /// Runs as administrator while Sotto doesn't: Windows blocks input to it.
    pub protected: bool,
    /// One of Sotto's own windows.
    pub own: bool,
}

const APPS: &[(&str, &str, AppKind)] = &[
    ("code.exe", "VS Code", AppKind::Ide), ("code - insiders.exe", "VS Code", AppKind::Ide), ("cursor.exe", "Cursor", AppKind::Ide),
    ("windsurf.exe", "Windsurf", AppKind::Ide), ("zed.exe", "Zed", AppKind::Ide), ("devenv.exe", "Visual Studio", AppKind::Ide),
    ("rider64.exe", "Rider", AppKind::Ide), ("idea64.exe", "IntelliJ IDEA", AppKind::Ide), ("webstorm64.exe", "WebStorm", AppKind::Ide),
    ("pycharm64.exe", "PyCharm", AppKind::Ide), ("clion64.exe", "CLion", AppKind::Ide), ("goland64.exe", "GoLand", AppKind::Ide),
    ("rustrover64.exe", "RustRover", AppKind::Ide), ("studio64.exe", "Android Studio", AppKind::Ide), ("sublime_text.exe", "Sublime Text", AppKind::Ide),
    ("windowsterminal.exe", "Terminal", AppKind::Terminal), ("conhost.exe", "Console", AppKind::Terminal), ("cmd.exe", "Command Prompt", AppKind::Terminal),
    ("powershell.exe", "PowerShell", AppKind::Terminal), ("pwsh.exe", "PowerShell", AppKind::Terminal), ("mintty.exe", "Git Bash", AppKind::Terminal),
    ("alacritty.exe", "Alacritty", AppKind::Terminal), ("wezterm-gui.exe", "WezTerm", AppKind::Terminal), ("warp.exe", "Warp", AppKind::Terminal),
    ("outlook.exe", "Outlook", AppKind::Email), ("olk.exe", "Outlook", AppKind::Email), ("thunderbird.exe", "Thunderbird", AppKind::Email),
    ("ms-teams.exe", "Teams", AppKind::Chat), ("teams.exe", "Teams", AppKind::Chat), ("slack.exe", "Slack", AppKind::Chat),
    ("discord.exe", "Discord", AppKind::Chat), ("telegram.exe", "Telegram", AppKind::Chat), ("whatsapp.exe", "WhatsApp", AppKind::Chat),
    ("whatsapp.root.exe", "WhatsApp", AppKind::Chat), ("signal.exe", "Signal", AppKind::Chat),
    ("chatgpt.exe", "ChatGPT", AppKind::AiChat), ("claude.exe", "Claude", AppKind::AiChat), ("copilot.exe", "Copilot", AppKind::AiChat),
    ("notepad.exe", "Notepad", AppKind::Editor), ("notepad++.exe", "Notepad++", AppKind::Editor),
];

const BROWSERS: &[(&str, &str)] = &[
    ("chrome.exe", "Chrome"), ("msedge.exe", "Edge"), ("brave.exe", "Brave"), ("firefox.exe", "Firefox"), ("opera.exe", "Opera"),
    ("vivaldi.exe", "Vivaldi"), ("arc.exe", "Arc"), ("zen.exe", "Zen"), ("comet.exe", "Comet"),
];

/// Sites recognized by how their tab titles end or begin.
const SITES: &[(&str, AppKind)] = &[
    ("Gmail", AppKind::Email), ("Outlook", AppKind::Email), ("Proton Mail", AppKind::Email), ("Microsoft Teams", AppKind::Chat),
    ("Slack", AppKind::Chat), ("Discord", AppKind::Chat), ("WhatsApp", AppKind::Chat), ("Telegram Web", AppKind::Chat),
    ("Messenger", AppKind::Chat), ("ChatGPT", AppKind::AiChat), ("Claude", AppKind::AiChat), ("Google Gemini", AppKind::AiChat),
    ("Gemini", AppKind::AiChat), ("Perplexity", AppKind::AiChat), ("Microsoft Copilot", AppKind::AiChat), ("Visual Studio Code", AppKind::Ide),
];

/// Name and kind from an executable name and window title.
pub fn classify(exe: &str, title: &str) -> (String, AppKind) {
    let lower = exe.to_lowercase();
    if let Some((_, name, kind)) = APPS.iter().find(|(e, ..)| *e == lower) {
        return (name.to_string(), *kind);
    }
    if let Some((_, browser)) = BROWSERS.iter().find(|(e, _)| *e == lower) {
        // "Inbox - me@x.com - Gmail - Brave": compare whole segments, so a page about Slack isn't Slack
        let parts: Vec<&str> = title.split(['-', '–', '—', '|']).map(str::trim).collect();
        let site = SITES.iter().find(|(s, _)| {
            let last = parts.iter().rev().take(3);
            parts.first() == Some(s) || last.into_iter().any(|p| p == s)
        });
        return site.map_or((browser.to_string(), AppKind::Other), |(s, k)| (s.to_string(), *k));
    }
    let stem = exe.strip_suffix(".exe").or(exe.strip_suffix(".EXE")).unwrap_or(exe);
    (stem.to_string(), AppKind::Other)
}

/// The application that has keyboard focus, or None on the desktop, taskbar or lock screen.
pub fn current() -> Option<App> {
    // SAFETY: plain queries on a window handle that may go stale; each then fails cleanly.
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_invalid() || is_shell(hwnd) {
            return None;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let exe = exe_name(pid)?;
        let mut buf = [0u16; 512];
        let n = GetWindowTextW(hwnd, &mut buf) as usize;
        let (name, kind) = classify(&exe, &String::from_utf16_lossy(&buf[..n]));
        Some(App { exe, name, kind, protected: elevated(pid) && !self_elevated(), own: pid == GetCurrentProcessId() })
    }
}

unsafe fn is_shell(hwnd: HWND) -> bool {
    let mut buf = [0u16; 64];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) } as usize;
    matches!(String::from_utf16_lossy(&buf[..n]).as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd")
}

unsafe fn exe_name(pid: u32) -> Option<String> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut n = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(process, PROCESS_NAME_FORMAT(0), PWSTR(buf.as_mut_ptr()), &mut n).is_ok();
        let _ = CloseHandle(process);
        let path = ok.then(|| String::from_utf16_lossy(&buf[..n as usize]))?;
        path.rsplit('\\').next().map(str::to_string)
    }
}

unsafe fn elevated(pid: u32) -> bool {
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return true };
        let r = token_elevated(process);
        let _ = CloseHandle(process);
        // an ordinary process may not open an elevated one's token
        r.unwrap_or(true)
    }
}

fn self_elevated() -> bool {
    // SAFETY: the pseudo-handle of this process is always valid.
    unsafe { token_elevated(GetCurrentProcess()) }.unwrap_or(false)
}

unsafe fn token_elevated(process: HANDLE) -> windows::core::Result<bool> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(process, TOKEN_QUERY, &mut token)?;
        let (mut e, mut n) = (TOKEN_ELEVATION::default(), 0);
        let r = GetTokenInformation(token, TokenElevation, Some((&raw mut e).cast()), size_of::<TOKEN_ELEVATION>() as u32, &mut n);
        let _ = CloseHandle(token);
        r.map(|()| e.TokenIsElevated != 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_apps_and_sites() {
        let c = |e, t| { let (n, k) = classify(e, t); (n, k) };
        assert_eq!(c("Code.exe", "main.rs - sotto"), ("VS Code".into(), AppKind::Ide));
        assert_eq!(c("brave.exe", "Inbox (3) - me@example.com - Gmail - Brave"), ("Gmail".into(), AppKind::Email));
        assert_eq!(c("chrome.exe", "ChatGPT - Google Chrome"), ("ChatGPT".into(), AppKind::AiChat));
        assert_eq!(c("msedge.exe", "General | Microsoft Teams - Work - Microsoft Edge"), ("Microsoft Teams".into(), AppKind::Chat));
        assert_eq!(c("chrome.exe", "Why Slack is popular - Blog - Google Chrome"), ("Chrome".into(), AppKind::Other));
        assert_eq!(c("WINWORD.EXE", "x"), ("WINWORD".into(), AppKind::Other));
    }
}
