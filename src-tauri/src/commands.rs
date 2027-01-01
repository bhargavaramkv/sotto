//! What the main window can ask for. Anything that may take a while is `async`, which keeps it off the UI thread.

use crate::flow::{Command, Flow};
use serde::Serialize;
use sotto_core::audio::{self, Microphone};
use sotto_core::models::LanguagePack;
use sotto_core::refine::{self, Request};
use sotto_core::settings::{Mode, Provider, Settings};
use sotto_core::store::{Entry, Stats, Term, now_ms};
use sotto_core::{foreground::AppKind, hotkey, inject, secrets};
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_autostart::ManagerExt;

type Result<T> = std::result::Result<T, String>;

fn text(e: impl ToString) -> String {
    e.to_string()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    settings: Settings,
    shortcut_label: Vec<String>,
    languages: Vec<LanguagePack>,
    /// The chosen AI provider has an API key stored.
    has_key: bool,
    ai_is_local: bool,
    week: Stats,
    version: &'static str,
}

#[tauri::command(async)]
pub fn snapshot(flow: State<Flow>) -> Result<Snapshot> {
    let settings = flow.settings();
    Ok(Snapshot {
        shortcut_label: hotkey::describe(&settings.shortcut),
        languages: flow.models().packs(),
        has_key: secrets::get(settings.ai.provider).is_some(),
        ai_is_local: refine::is_local(&settings.ai.base_url),
        week: flow.store().stats(now_ms() - 7 * 86_400_000).map_err(text)?,
        version: env!("CARGO_PKG_VERSION"),
        settings,
    })
}

#[tauri::command(async)]
pub fn save_settings(app: AppHandle, flow: State<Flow>, settings: Settings) -> Result<()> {
    if settings.launch_at_login != flow.settings().launch_at_login {
        let entry = app.autolaunch();
        if settings.launch_at_login { entry.enable() } else { entry.disable() }.map_err(text)?;
    }
    flow.apply(settings)
}

#[tauri::command]
pub fn choose_shortcut(on: bool) {
    hotkey::choose(on);
}

/// Start, stop or cancel from a button.
#[tauri::command]
pub fn dictation(flow: State<Flow>, action: &str) {
    let command = match action {
        "start" => Command::Start,
        "stop" => Command::Stop,
        _ => Command::Cancel,
    };
    let _ = flow.commands().send(command);
}

#[tauri::command(async)]
pub fn microphones() -> Result<Vec<Microphone>> {
    audio::microphones().map_err(text)
}

#[tauri::command(async)]
pub fn history(flow: State<Flow>, query: String, limit: u32, offset: u32) -> Result<Vec<Entry>> {
    flow.store().history(&query, limit, offset).map_err(text)
}

#[tauri::command(async)]
pub fn edit_entry(flow: State<Flow>, id: i64, text: String) -> Result<()> {
    flow.store().edit_entry(id, &text).map_err(self::text)
}

#[tauri::command(async)]
pub fn delete_entry(flow: State<Flow>, id: i64) -> Result<()> {
    flow.store().delete_entry(id).map_err(text)
}

#[tauri::command(async)]
pub fn clear_history(flow: State<Flow>) -> Result<()> {
    flow.store().clear_history().map_err(text)
}

#[tauri::command(async)]
pub fn copy_text(text: String) -> Result<()> {
    inject::copy(&text).map_err(self::text)
}

#[tauri::command(async)]
pub fn terms(flow: State<Flow>) -> Result<Vec<Term>> {
    flow.store().terms().map_err(text)
}

#[tauri::command(async)]
pub fn save_term(flow: State<Flow>, term: Term) -> Result<()> {
    if term.term.trim().is_empty() {
        return Err("Enter a word or phrase.".into());
    }
    flow.store().save_term(&term).map_err(text)
}

#[tauri::command(async)]
pub fn delete_term(flow: State<Flow>, id: i64) -> Result<()> {
    flow.store().delete_term(id).map_err(text)
}

#[derive(Clone, Serialize)]
struct Progress<'a> {
    language: &'a str,
    done: f32,
}

#[tauri::command(async)]
pub fn download_language(app: AppHandle, flow: State<Flow>, language: String) -> Result<()> {
    let mut last = 0.0;
    let report = |done: f32| {
        if done - last >= 0.01 {
            last = done;
            let _ = app.emit_to("main", "download", Progress { language: &language, done });
        }
    };
    flow.models().download(&language, report).map_err(text)
}

#[tauri::command(async)]
pub fn remove_language(flow: State<Flow>, file: String) -> Result<()> {
    let in_use = flow.models().for_language(&flow.settings().language).is_ok_and(|m| m.file == file);
    if in_use {
        return Err("This language is in use. Choose another one first.".into());
    }
    flow.models().remove(&file).map_err(text)
}

#[tauri::command(async)]
pub fn set_api_key(provider: Provider, key: String) -> Result<()> {
    secrets::set(provider, &key).map_err(text)
}

/// Send a fixed sentence through the AI settings as saved.
#[tauri::command(async)]
pub fn test_ai(flow: State<Flow>) -> Result<String> {
    let ai = flow.settings().ai;
    let request = Request { text: "um so this is a a test of the connection", mode: Mode::Clean, kind: AppKind::Other, terms: &[] };
    refine::refine(&ai, secrets::get(ai.provider).as_deref(), &request).map_err(text)
}
