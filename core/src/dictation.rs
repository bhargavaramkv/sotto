//! Recording and recognition on one dedicated thread. Audio waits in an unbounded queue, so neither a slow decode nor
//! loading the model loses any of it.

use crate::asr::{AsrError, Recognition, SAMPLE_RATE, SpeechEngine, TinyAsr};
use crate::audio::{AudioError, Capture, Level};
use std::any::Any;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Recording goes on this long after stop: people let go of the key on their last syllable.
const TAIL: Duration = Duration::from_millis(150);
/// A microphone that delivers nothing for this long is treated as gone. Bluetooth ones need a second or two to start.
const STALLED: Duration = Duration::from_secs(4);
/// How long to look for another microphone when one disappears mid-dictation.
const RECONNECT: Duration = Duration::from_secs(3);
/// A recording in which nothing new was said for this long was probably forgotten.
const FORGOTTEN: Duration = Duration::from_secs(300);
/// The model's ~120 MB are given back after this long without use; loading it again takes about 0.3 s.
const UNLOAD_AFTER: Duration = Duration::from_secs(600);

#[derive(Clone, Debug, PartialEq)]
pub struct ModelPaths {
    pub recognizer: PathBuf,
    pub vad: PathBuf,
    pub paragraphs: PathBuf,
}

#[derive(Clone, Debug)]
pub struct Job {
    pub model: ModelPaths,
    pub language: String,
    pub phrases: Vec<String>,
    pub microphone: Option<String>,
}

#[derive(Clone, Debug)]
pub enum DictationEvent {
    /// The microphone is open. `after` is the time since the request.
    Recording { device: String, after: Duration },
    Preview(String),
    /// Recording has ended and the last words are being recognized.
    Finishing,
    Finished(Finished),
    Cancelled,
    Failed(String),
}

#[derive(Clone, Debug)]
pub struct Finished {
    /// Empty if nobody spoke.
    pub text: String,
    pub recorded: Duration,
    /// From the stop request to the final text.
    pub latency: Duration,
    /// The microphone disappeared and no other could take over.
    pub microphone_lost: bool,
}

enum Msg {
    Preload(ModelPaths),
    Start(Box<Job>, Instant),
    Audio(u64, Vec<f32>),
    Lost(u64),
    Stop(Instant),
    Cancel,
    Quit,
}

/// Where audio goes; given to whatever opens the microphone.
pub struct Sink {
    tx: Sender<Msg>,
    stream: u64,
}

impl Sink {
    pub fn audio(&self, samples: Vec<f32>) {
        let _ = self.tx.send(Msg::Audio(self.stream, samples));
    }

    pub fn lost(&self) {
        let _ = self.tx.send(Msg::Lost(self.stream));
    }
}

/// An open microphone, closed when dropped, and its name.
type Opened = (Box<dyn Any>, String);
pub type OpenMicrophone = Box<dyn FnMut(Option<&str>, Level, Sink) -> Result<Opened, AudioError> + Send>;

fn open_real(id: Option<&str>, level: Level, sink: Sink) -> Result<Opened, AudioError> {
    let lost = Sink { tx: sink.tx.clone(), stream: sink.stream };
    let c = Capture::open(id, level, move |x| sink.audio(x), move || lost.lost())?;
    let name = c.device.clone();
    Ok((Box::new(c), name))
}

pub struct Dictation {
    tx: Sender<Msg>,
    thread: Option<JoinHandle<()>>,
    pub level: Level,
}

impl Dictation {
    /// `on_event` runs on the dictation thread.
    pub fn new(on_event: impl FnMut(DictationEvent) + Send + 'static) -> Dictation {
        std::thread::spawn(crate::audio::warm_up);
        Dictation::with_microphone(Box::new(open_real), on_event)
    }

    pub fn with_microphone(open: OpenMicrophone, on_event: impl FnMut(DictationEvent) + Send + 'static) -> Dictation {
        let (tx, rx) = channel();
        let level = Level::default();
        let mut worker = Worker { tx: tx.clone(), rx, open, level: level.clone(), emit: Box::new(on_event), engine: None, streams: 0 };
        let thread = std::thread::Builder::new().name("dictation".into()).spawn(move || worker.run()).expect("a thread can be started");
        Dictation { tx, thread: Some(thread), level }
    }

    /// Load the model ahead of the first dictation.
    pub fn preload(&self, model: ModelPaths) {
        let _ = self.tx.send(Msg::Preload(model));
    }

    pub fn start(&self, job: Job) {
        let _ = self.tx.send(Msg::Start(Box::new(job), Instant::now()));
    }

    pub fn stop(&self) {
        let _ = self.tx.send(Msg::Stop(Instant::now()));
    }

    pub fn cancel(&self) {
        let _ = self.tx.send(Msg::Cancel);
    }
}

impl Drop for Dictation {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Quit);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

struct Worker {
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    open: OpenMicrophone,
    level: Level,
    emit: Box<dyn FnMut(DictationEvent) + Send>,
    engine: Option<(ModelPaths, TinyAsr)>,
    streams: u64, // tells audio of the current stream from leftovers of earlier ones
}

enum End {
    Finished(Finished),
    Cancelled,
    Quit,
}

impl Worker {
    fn run(&mut self) {
        loop {
            match self.rx.recv_timeout(UNLOAD_AFTER) {
                Ok(Msg::Start(job, at)) => {
                    let end = catch_unwind(AssertUnwindSafe(|| self.dictate(&job, at)));
                    self.level.clear();
                    match end {
                        Ok(Ok(End::Finished(f))) => (self.emit)(DictationEvent::Finished(f)),
                        Ok(Ok(End::Cancelled)) => (self.emit)(DictationEvent::Cancelled),
                        Ok(Ok(End::Quit)) => return,
                        Ok(Err(e)) => (self.emit)(DictationEvent::Failed(e)),
                        Err(_) => {
                            self.engine = None;
                            (self.emit)(DictationEvent::Failed("Speech recognition stopped unexpectedly.".into()));
                        }
                    }
                }
                Ok(Msg::Preload(m)) => {
                    if let Err(e) = self.load(&m) {
                        tracing::warn!("preload: {e}");
                    }
                }
                Ok(Msg::Quit) | Err(RecvTimeoutError::Disconnected) => return,
                Ok(_) => {}
                Err(RecvTimeoutError::Timeout) => self.engine = None,
            }
        }
    }

    fn load(&mut self, m: &ModelPaths) -> Result<(), AsrError> {
        if self.engine.as_ref().is_none_or(|(loaded, _)| loaded != m) {
            self.engine = None; // free the old one first
            let t = Instant::now();
            let engine = TinyAsr::load(&m.recognizer, &m.vad, Some(&m.paragraphs))?;
            tracing::info!(ms = t.elapsed().as_millis() as u64, "speech model loaded");
            self.engine = Some((m.clone(), engine));
        }
        Ok(())
    }

    fn open_stream(&mut self, id: Option<&str>) -> Result<Opened, AudioError> {
        self.streams += 1;
        (self.open)(id, self.level.clone(), Sink { tx: self.tx.clone(), stream: self.streams })
    }

    fn dictate(&mut self, job: &Job, requested: Instant) -> Result<End, String> {
        // the microphone first: audio queues up while the model loads
        let (mut mic, device) = self.open_stream(job.microphone.as_deref()).map_err(|e| e.to_string())?;
        (self.emit)(DictationEvent::Recording { device, after: requested.elapsed() });
        self.load(&job.model).map_err(|e| e.to_string())?;
        // moved out while in use, so the recognition can borrow it next to `self`
        let (paths, engine) = self.engine.take().expect("just loaded");
        let phrases: Vec<&str> = job.phrases.iter().map(String::as_str).collect();
        let result = match engine.start(&job.language, &phrases) {
            Ok(asr) => Ok(self.listen(asr, &mut mic)),
            Err(e) => Err(e.to_string()),
        };
        self.engine = Some((paths, engine));
        result
    }

    fn listen(&mut self, mut asr: Box<dyn Recognition + '_>, mic: &mut Box<dyn Any>) -> End {
        let mut samples = 0usize;
        let mut shown = String::new();
        let (mut last_audio, mut last_news) = (Instant::now(), Instant::now());
        let mut stop: Option<Instant> = None;
        let mut lost = false;
        loop {
            let wait = stop.map_or(Duration::from_millis(200), |s| (s + TAIL).saturating_duration_since(Instant::now()));
            let mut next = self.rx.recv_timeout(wait).ok();
            let mut audio: Vec<f32> = Vec::new();
            // take everything that has queued up as one piece
            while let Some(msg) = next {
                match msg {
                    Msg::Audio(s, x) if s == self.streams => audio.extend(x),
                    Msg::Lost(s) if s == self.streams => lost = true,
                    Msg::Stop(at) => stop = stop.or(Some(at)),
                    Msg::Cancel => return End::Cancelled,
                    Msg::Quit => return End::Quit,
                    _ => {}
                }
                next = self.rx.try_recv().ok();
            }
            if !audio.is_empty() {
                last_audio = Instant::now();
                samples += audio.len();
                // more than a second behind: the preview can wait
                let preview = stop.is_none() && audio.len() < SAMPLE_RATE as usize;
                asr.push(&audio, preview);
                let text = asr.preview();
                if preview && text != shown {
                    (self.emit)(DictationEvent::Preview(text.clone()));
                    shown = text;
                    last_news = Instant::now();
                }
            }
            if stop.is_none() && (lost || last_audio.elapsed() > STALLED) {
                match self.reconnect() {
                    Some(m) => {
                        *mic = m;
                        lost = false;
                        last_audio = Instant::now();
                    }
                    None => {
                        lost = true;
                        stop = Some(Instant::now() - TAIL);
                    }
                }
            }
            if stop.is_none() && last_news.elapsed() > FORGOTTEN {
                tracing::info!("nothing said for a long time, stopping");
                stop = Some(Instant::now());
            }
            if let Some(at) = stop.filter(|s| s.elapsed() >= TAIL) {
                *mic = Box::new(());
                self.level.clear();
                (self.emit)(DictationEvent::Finishing);
                // what arrived between the last look and closing the microphone
                while let Ok(msg) = self.rx.try_recv() {
                    match msg {
                        Msg::Audio(s, x) if s == self.streams => {
                            samples += x.len();
                            asr.push(&x, false);
                        }
                        Msg::Cancel => return End::Cancelled,
                        Msg::Quit => return End::Quit,
                        _ => {}
                    }
                }
                let text = asr.finish();
                let recorded = Duration::from_secs_f64(samples as f64 / f64::from(SAMPLE_RATE));
                return End::Finished(Finished { text, recorded, latency: at.elapsed(), microphone_lost: lost });
            }
        }
    }

    /// Carry on with the default microphone when the one in use disappears.
    fn reconnect(&mut self) -> Option<Box<dyn Any>> {
        let start = Instant::now();
        loop {
            match self.open_stream(None) {
                Ok((mic, _)) => {
                    tracing::info!("continuing with another microphone");
                    return Some(mic);
                }
                Err(e) if start.elapsed() > RECONNECT => {
                    tracing::warn!("no microphone left: {e}");
                    return None;
                }
                Err(_) => std::thread::sleep(Duration::from_millis(300)),
            }
        }
    }
}
