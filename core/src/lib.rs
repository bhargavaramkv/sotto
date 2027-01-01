//! Everything Sotto does apart from drawing windows. Each module owns one concern:
//!
//! `audio` captures the microphone, `asr` recognizes speech, `dictation` runs the two together on one thread,
//! `text` cleans up transcripts locally, `refine` optionally rewrites them with a language model, `foreground`
//! identifies the target application, `inject` puts text into it, `hotkey` watches the global shortcut, and
//! `overlay` places the floating window, and `store`, `secrets`, `settings` and `models` keep state.

pub mod asr;
pub mod audio;
pub mod dictation;
pub mod foreground;
pub mod hotkey;
mod http;
pub mod inject;
pub mod models;
pub mod overlay;
pub mod refine;
pub mod secrets;
pub mod settings;
pub mod store;
pub mod text;
