//! One dictation from shortcut to inserted text, and what the overlay shows meanwhile.

use serde::Serialize;
use sotto_core::dictation::{Dictation, DictationEvent, Finished, Job, ModelPaths};
use sotto_core::foreground::{self, AppKind};
use sotto_core::hotkey;
use sotto_core::inject;
use sotto_core::models::{ModelError, ModelStore, PARAGRAPHS, VAD};
use sotto_core::refine::{self, Request};
use sotto_core::settings::{Mode, Settings};
use sotto_core::store::{Entry, Store, Term, now_ms};
use sotto_core::{overlay, secrets, text};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};

pub const OVERLAY_SIZE: (f64, f64) = (440.0, 96.0);

pub enum Command {
    Start,
    Stop,
    Cancel,
    Chosen(Option<Vec<u16>>),
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    Idle,
    Recording,
    Finishing,
    Refining,
}

/// What the overlay displays.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct View<'a> {
    phase: Phase,
    /// The microphone is open. Until then, words would be lost.
    listening: bool,
    mode: Mode,
    app: &'a str,
    /// The language model about to see the text, if any.
    ai: Option<&'a str>,
    notice: Option<Notice<'a>>,
}

#[derive(Clone, Serialize)]
struct Notice<'a> {
    text: &'a str,
    error: bool,
}

#[derive(Serialize, Clone)]
struct Chosen {
    keys: Vec<u16>,
    label: Vec<String>,
    usable: bool,
}

struct Current {
    phase: Phase,
    listening: bool,
    /// Counts dictations. Work that belongs to an earlier one is dropped.
    id: u64,
    mode: Mode,
    app: String,
    ai: Option<String>,
}

struct Shared {
    app: AppHandle,
    store: Store,
    models: ModelStore,
    settings: Mutex<Settings>,
    current: Mutex<Current>,
    /// Counts overlay changes, so a timer only hides what it was started for.
    shown: AtomicU64,
    overlay: WebviewWindow,
    /// Asking the window for it waits for the main thread, which on exit waits for the dictation thread.
    overlay_handle: isize,
}

pub struct Flow {
    shared: Arc<Shared>,
    dictation: Arc<Mutex<Option<Dictation>>>,
    commands: Sender<Command>,
}

impl Flow {
    pub fn new(app: AppHandle, store: Store, models: ModelStore, overlay: WebviewWindow) -> Flow {
        let settings = store.settings().unwrap_or_else(|e| {
            tracing::error!("settings: {e}");
            Settings::default()
        });
        if let Err(e) = store.prune(settings.retention_days) {
            tracing::warn!("retention: {e}");
        }
        hotkey::configure(&settings.shortcut, settings.activation);
        let current = Current { phase: Phase::Idle, listening: false, id: 0, mode: settings.mode, app: String::new(), ai: None };
        let overlay_handle = overlay.hwnd().map_or(0, |h| h.0 as isize);
        let shared = Arc::new(Shared {
            app, store, models, settings: Mutex::new(settings), current: Mutex::new(current), shown: AtomicU64::new(0), overlay, overlay_handle,
        });

        let events = shared.clone();
        let on_event = move |e| events.on_dictation(e);
        #[cfg(feature = "test-mic")]
        let dictation = match crate::test_mic::open() {
            Some(mic) => Dictation::with_microphone(mic, on_event),
            None => Dictation::new(on_event),
        };
        #[cfg(not(feature = "test-mic"))]
        let dictation = Dictation::new(on_event);
        if let Ok(m) = shared.model_paths(&shared.settings().language) {
            dictation.preload(m);
        }
        let dictation = Arc::new(Mutex::new(Some(dictation)));

        // commands run on their own thread: the keyboard hook must never wait
        let (commands, inbox) = channel();
        let (s, d) = (shared.clone(), dictation.clone());
        std::thread::Builder::new().name("flow".into()).spawn(move || run(&s, &d, &inbox)).expect("a thread can be started");
        Flow { shared, dictation, commands }
    }

    pub fn commands(&self) -> Sender<Command> {
        self.commands.clone()
    }

    pub fn store(&self) -> &Store {
        &self.shared.store
    }

    pub fn models(&self) -> &ModelStore {
        &self.shared.models
    }

    pub fn settings(&self) -> Settings {
        self.shared.settings().clone()
    }

    /// Save settings and put them into effect.
    pub fn apply(&self, new: Settings) -> Result<(), String> {
        if !hotkey::is_usable(&new.shortcut) {
            return Err("That shortcut would get in the way of typing.".into());
        }
        let model = self.shared.model_paths(&new.language).map_err(|e| e.to_string())?;
        self.shared.store.save_settings(&new).map_err(|e| e.to_string())?;
        let old = std::mem::replace(&mut *self.shared.settings(), new.clone());
        if (&old.shortcut, old.activation) != (&new.shortcut, new.activation) {
            hotkey::configure(&new.shortcut, new.activation);
        }
        if old.language != new.language
            && let Some(d) = lock(&self.dictation).as_ref() {
                d.preload(model);
            }
        if old.retention_days != new.retention_days {
            self.shared.store.prune(new.retention_days).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// Close the microphone and wait for the dictation thread.
    pub fn shut_down(&self) {
        drop(lock(&self.dictation).take());
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn run(s: &Arc<Shared>, dictation: &Mutex<Option<Dictation>>, inbox: &Receiver<Command>) {
    for command in inbox {
        let dictation = lock(dictation);
        let Some(d) = dictation.as_ref() else { return };
        match command {
            Command::Start => s.start(d),
            Command::Stop if s.phase() == Phase::Recording => d.stop(),
            Command::Cancel => match s.phase() {
                Phase::Idle => {}
                Phase::Recording => d.cancel(),
                // the result is dropped when it arrives
                Phase::Finishing | Phase::Refining => s.end(None),
            },
            Command::Stop => {}
            Command::Chosen(keys) => {
                let chosen = keys.map(|keys| Chosen { label: hotkey::describe(&keys), usable: hotkey::is_usable(&keys), keys });
                let _ = s.app.emit_to("main", "shortcut", chosen);
            }
        }
    }
}

impl Shared {
    fn settings(&self) -> MutexGuard<'_, Settings> {
        lock(&self.settings)
    }

    fn phase(&self) -> Phase {
        lock(&self.current).phase
    }

    fn model_paths(&self, language: &str) -> Result<ModelPaths, ModelError> {
        let recognizer = self.models.path(&self.models.for_language(language)?.file);
        if !recognizer.exists() {
            return Err(ModelError::UnknownLanguage(language.into()));
        }
        Ok(ModelPaths { recognizer, vad: self.models.path(VAD), paragraphs: self.models.path(PARAGRAPHS) })
    }

    fn terms(&self) -> Vec<Term> {
        self.store.terms().unwrap_or_else(|e| {
            tracing::error!("dictionary: {e}");
            Vec::new()
        })
    }

    fn start(self: &Arc<Self>, d: &Dictation) {
        let settings = self.settings().clone();
        let app = foreground::current().unwrap_or_default();
        let id = {
            let mut c = lock(&self.current);
            if c.phase != Phase::Idle {
                // the last one is still being finished
                hotkey::set_recording(c.phase == Phase::Recording);
                return;
            }
            c.id += 1;
            c.phase = Phase::Recording;
            c.listening = false;
            c.mode = settings.mode_for(&app);
            c.app = app.name;
            c.ai = (settings.refinement && settings.ai.enabled && c.mode.uses_ai()).then(|| settings.ai.model.clone());
            c.id
        };
        let model = match self.model_paths(&settings.language) {
            Ok(m) => m,
            Err(e) => return self.end(Some((&e.to_string(), true))),
        };
        hotkey::set_recording(true);
        self.show(None);
        let terms = self.terms();
        let phrases = text::phrases(&terms).into_iter().map(str::to_string).collect();
        d.start(Job { model, language: settings.language, phrases, microphone: settings.microphone });

        let (s, level) = (self.clone(), d.level.clone());
        std::thread::spawn(move || {
            while { let c = lock(&s.current); c.id == id && c.phase == Phase::Recording } {
                let _ = s.app.emit_to("overlay", "level", level.get());
                std::thread::sleep(Duration::from_millis(33));
            }
        });
    }

    fn on_dictation(self: &Arc<Self>, e: DictationEvent) {
        match e {
            DictationEvent::Recording { after, .. } => {
                tracing::info!(ms = after.as_millis() as u64, "microphone open");
                lock(&self.current).listening = true;
                self.show(None);
            }
            DictationEvent::Preview(t) => drop(self.app.emit_to("overlay", "preview", t)),
            DictationEvent::Finishing => {
                // releases Esc and the shortcut at once, also when recording ended by itself
                hotkey::set_recording(false);
                self.enter(Phase::Finishing);
            }
            DictationEvent::Cancelled => self.end(None),
            DictationEvent::Failed(e) => {
                tracing::error!("dictation: {e}");
                self.end(Some((&e, true)));
            }
            DictationEvent::Finished(f) => {
                tracing::info!(recorded_ms = f.recorded.as_millis() as u64, latency_ms = f.latency.as_millis() as u64, "recognized");
                if self.phase() == Phase::Finishing {
                    let s = self.clone();
                    std::thread::spawn(move || s.deliver(f));
                }
            }
        }
    }

    /// Turn the transcript into the final text and insert it.
    fn deliver(&self, f: Finished) {
        let started = Instant::now();
        let settings = self.settings().clone();
        let (id, mode) = { let c = lock(&self.current); (c.id, c.mode) };
        let terms = self.terms();
        let rules = if settings.refinement { mode } else { Mode::Verbatim };
        let mut result = text::process(&f.text, rules, &settings.language, &terms);
        if result.is_empty() {
            return self.end(Some(("No speech heard", false)));
        }

        let mut problem = f.microphone_lost.then(|| "The microphone was disconnected".to_string());
        let mut ai_model = None;
        if settings.refinement && settings.ai.enabled && mode.uses_ai() {
            self.enter(Phase::Refining);
            let kind = if settings.context_aware { foreground::current().map_or(AppKind::Other, |a| a.kind) } else { AppKind::Other };
            let request = Request { text: &result, mode, kind, terms: &text::phrases(&terms) };
            match refine::refine(&settings.ai, secrets::get(settings.ai.provider).as_deref(), &request) {
                Ok(t) => {
                    result = t;
                    ai_model = Some(settings.ai.model.clone());
                }
                Err(e) => {
                    tracing::warn!("refinement: {e}");
                    problem = Some(format!("{e} Inserted without AI."));
                }
            }
            let c = lock(&self.current);
            if c.id != id || c.phase != Phase::Refining {
                return; // cancelled while waiting
            }
        }

        // wherever the focus is now, even if it moved while speaking
        let target = foreground::current();
        if settings.history {
            let entry = Entry {
                id: 0, created_at: now_ms(), raw: f.text, text: result.clone(), mode,
                app: target.as_ref().map(|a| a.name.clone()).unwrap_or_default(), duration_ms: f.recorded.as_millis() as i64, ai_model,
            };
            if let Err(e) = self.store.add_entry(&entry).and_then(|_| self.store.prune(settings.retention_days)) {
                tracing::error!("history: {e}");
            }
            let _ = self.app.emit_to("main", "history", ());
        }
        let text = if settings.trailing_space && !result.ends_with('\n') { format!("{result} ") } else { result.clone() };
        let inserted = inject::insert(&text, target.as_ref(), settings.insertion, || {
            tracing::info!(ms = started.elapsed().as_millis() as u64, "inserted");
            self.end(problem.as_deref().map(|p| (p, true)));
        });
        if let Err(e) = inserted {
            tracing::warn!("insertion: {e}");
            let notice = match inject::copy(&result) {
                Ok(()) => format!("{e}. The text was copied: press Ctrl+V to paste it."),
                Err(_) => format!("{e}. You can find the text in History."),
            };
            self.end(Some((&notice, true)));
        }
    }

    fn enter(&self, phase: Phase) {
        {
            let mut c = lock(&self.current);
            if c.phase == Phase::Idle {
                return;
            }
            c.phase = phase;
        }
        self.show(None);
    }

    /// Back to idle. A notice stays up for a moment.
    fn end(&self, notice: Option<(&str, bool)>) {
        lock(&self.current).phase = Phase::Idle;
        hotkey::set_recording(false);
        let Some((text, error)) = notice else {
            self.shown.fetch_add(1, Ordering::SeqCst);
            return self.hide();
        };
        let shown = self.show(Some(Notice { text, error }));
        let app = self.app.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(if error { 5000 } else { 1400 }));
            let shared = &app.state::<Flow>().shared;
            if shared.shown.load(Ordering::SeqCst) == shown {
                shared.hide();
            }
        });
    }

    fn show(&self, notice: Option<Notice>) -> u64 {
        {
            let c = lock(&self.current);
            let view = View { phase: c.phase, listening: c.listening, mode: c.mode, app: &c.app, ai: c.ai.as_deref(), notice };
            let _ = self.app.emit_to("overlay", "view", view);
        }
        let shown = self.shown.fetch_add(1, Ordering::SeqCst) + 1;
        overlay::place(self.overlay_handle, OVERLAY_SIZE.0, OVERLAY_SIZE.1);
        // never takes focus, as the window isn't focusable
        if let Err(e) = self.overlay.show() {
            tracing::error!("overlay: {e}");
        }
        shown
    }

    fn hide(&self) {
        if let Err(e) = self.overlay.hide() {
            tracing::error!("overlay: {e}");
        }
    }
}
