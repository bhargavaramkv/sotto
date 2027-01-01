//! User settings, stored as one JSON document. Unknown or missing fields fall back to defaults, so old files load.

use crate::foreground::AppKind;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    Verbatim,
    Clean,
    Polished,
    Professional,
    Technical,
}

impl Mode {
    /// Verbatim promises the speaker's own words, so a language model never sees it.
    pub fn uses_ai(self) -> bool {
        self != Mode::Verbatim
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Activation {
    Hold,
    Toggle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Insertion {
    Paste,
    Type,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Provider {
    Ollama,
    OpenAi,
    Anthropic,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AiSettings {
    pub enabled: bool,
    pub provider: Provider,
    pub base_url: String,
    pub model: String,
    /// The user agreed that transcript text may leave this computer. Needed for any address that isn't local.
    pub cloud_consent: bool,
}

impl Default for AiSettings {
    fn default() -> Self {
        AiSettings {
            enabled: false,
            provider: Provider::Ollama,
            base_url: "http://localhost:11434".into(),
            model: String::new(),
            cloud_consent: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppRule {
    /// Executable name, such as `slack.exe`.
    pub exe: String,
    pub mode: Mode,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    /// Virtual-key codes held together. Left and right modifiers count as the same key.
    pub shortcut: Vec<u16>,
    pub activation: Activation,
    /// None follows the Windows default device.
    pub microphone: Option<String>,
    pub language: String,
    pub mode: Mode,
    /// Off: the transcript is inserted exactly as recognized, whatever the mode.
    pub refinement: bool,
    pub ai: AiSettings,
    pub context_aware: bool,
    pub kind_modes: BTreeMap<AppKind, Mode>,
    pub app_rules: Vec<AppRule>,
    pub insertion: Insertion,
    /// End each insertion with a space, so the next one doesn't run into it.
    pub trailing_space: bool,
    pub history: bool,
    /// None keeps history until it is deleted by hand.
    pub retention_days: Option<u32>,
    pub launch_at_login: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            shortcut: vec![0x11, 0x5B], // Ctrl + Win
            activation: Activation::Hold,
            microphone: None,
            language: "en".into(),
            mode: Mode::Clean,
            refinement: true,
            ai: AiSettings::default(),
            context_aware: true,
            kind_modes: BTreeMap::from([
                (AppKind::Ide, Mode::Technical),
                (AppKind::Terminal, Mode::Technical),
                (AppKind::AiChat, Mode::Technical),
                (AppKind::Email, Mode::Professional),
                (AppKind::Chat, Mode::Clean),
                (AppKind::Editor, Mode::Verbatim),
            ]),
            app_rules: Vec::new(),
            insertion: Insertion::Paste,
            trailing_space: true,
            history: true,
            retention_days: Some(30),
            launch_at_login: false,
        }
    }
}

impl Settings {
    /// The writing mode for an application: its own rule, then its kind's, then the default.
    pub fn mode_for(&self, app: &crate::foreground::App) -> Mode {
        if !self.context_aware {
            return self.mode;
        }
        self.app_rules
            .iter()
            .find(|r| r.exe.eq_ignore_ascii_case(&app.exe))
            .map(|r| r.mode)
            .or_else(|| self.kind_modes.get(&app.kind).copied())
            .unwrap_or(self.mode)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::foreground::App;

    fn app(exe: &str, kind: AppKind) -> App {
        App { exe: exe.into(), kind, ..App::default() }
    }

    #[test]
    fn mode_precedence() {
        let mut s = Settings::default();
        assert_eq!(s.mode_for(&app("Code.exe", AppKind::Ide)), Mode::Technical);
        assert_eq!(s.mode_for(&app("foo.exe", AppKind::Other)), Mode::Clean);
        s.app_rules.push(AppRule { exe: "code.exe".into(), mode: Mode::Verbatim });
        assert_eq!(s.mode_for(&app("Code.exe", AppKind::Ide)), Mode::Verbatim);
        s.context_aware = false;
        assert_eq!(s.mode_for(&app("Code.exe", AppKind::Ide)), Mode::Clean);
    }

    #[test]
    fn partial_json_keeps_defaults() {
        let s: Settings = serde_json::from_str(r#"{"language":"ru","ai":{"enabled":true},"gone":1}"#).unwrap();
        assert_eq!((s.language.as_str(), s.ai.enabled, s.ai.cloud_consent), ("ru", true, false));
        assert_eq!(s.shortcut, vec![0x11, 0x5B]);
        let round: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(round, s);
    }
}
