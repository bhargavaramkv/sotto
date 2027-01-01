//! The whole recording path with the real model. A WAV file stands in for the microphone.
//! Needs the bundled models: node scripts/fetch-models.mjs

use sotto_core::audio::AudioError;
use sotto_core::dictation::{Dictation, DictationEvent as E, Finished, Job, ModelPaths, OpenMicrophone};
use sotto_core::models::{ModelStore, PARAGRAPHS, VAD};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

const JFK: &str = "and so my fellow americans ask not what your country can do for you ask what you can do for your country";

/// Words alone: how a speech is punctuated is a matter of taste.
fn words(s: &str) -> String {
    s.to_lowercase().split_whitespace().map(|w| w.trim_matches(|c: char| !c.is_alphanumeric())).collect::<Vec<_>>().join(" ")
}

static MODEL: LazyLock<ModelPaths> = LazyLock::new(|| {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let store = ModelStore::new(root.join("target/test-models"));
    store.install_bundled(&root.join("src-tauri/resources/models")).unwrap();
    let m = ModelPaths { recognizer: store.path("en-ru-uk.tzf"), vad: store.path(VAD), paragraphs: store.path(PARAGRAPHS) };
    assert!(m.recognizer.exists(), "run: node scripts/fetch-models.mjs");
    m
});

fn speech() -> Vec<f32> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/jfk.wav");
    hound::WavReader::open(path).unwrap().samples::<i16>().map(|s| f32::from(s.unwrap()) / 32768.0).collect()
}

fn job() -> Job {
    Job { model: MODEL.clone(), language: "en".into(), phrases: vec![], microphone: None }
}

/// A microphone that plays `audio`, `speed` times as fast as real time, then silence. After `breaks` samples the first
/// one opened disappears; the next carries on from there.
fn microphone(audio: Vec<f32>, speed: f64, breaks: Option<usize>, others: bool) -> OpenMicrophone {
    let (at, opened) = (Arc::new(AtomicUsize::new(0)), AtomicUsize::new(0));
    Box::new(move |_, _, sink| {
        let nth = opened.fetch_add(1, Ordering::Relaxed);
        if nth > 0 && !others {
            return Err(AudioError::NoDevice);
        }
        let (audio, at) = (audio.clone(), at.clone());
        let (open, closed) = channel::<()>();
        std::thread::spawn(move || {
            while let Err(std::sync::mpsc::TryRecvError::Empty) = closed.try_recv() {
                let i = at.fetch_add(160, Ordering::Relaxed);
                if nth == 0 && breaks.is_some_and(|b| i >= b) {
                    at.fetch_sub(160, Ordering::Relaxed);
                    return sink.lost();
                }
                sink.audio(audio.get(i..i + 160).map_or_else(|| vec![0.0; 160], <[f32]>::to_vec));
                std::thread::sleep(Duration::from_secs_f64(0.01 / speed));
            }
        });
        Ok((Box::new(open), format!("mic {nth}")))
    })
}

fn start(mic: OpenMicrophone) -> (Dictation, Receiver<E>) {
    let (tx, rx) = channel();
    let d = Dictation::with_microphone(mic, move |e| drop(tx.send(e)));
    d.start(job());
    (d, rx)
}

fn finish(rx: &Receiver<E>) -> (Finished, Vec<String>) {
    let mut previews = vec![];
    loop {
        match rx.recv_timeout(Duration::from_secs(60)).expect("an event") {
            E::Finished(f) => return (f, previews),
            E::Preview(p) => previews.push(p),
            E::Failed(e) => panic!("{e}"),
            E::Cancelled => panic!("cancelled"),
            E::Recording { .. } | E::Finishing => {}
        }
    }
}

#[test]
fn transcribes_live_at_real_speed() {
    let (d, rx) = start(microphone(speech(), 1.0, None, true));
    std::thread::sleep(Duration::from_millis(11_200));
    d.stop();
    let (f, previews) = finish(&rx);
    println!("latency {:?}, {} previews, recorded {:?}", f.latency, previews.len(), f.recorded);
    assert_eq!(words(&f.text), JFK);
    assert!(previews.len() > 5 && previews.iter().any(|p| p.contains("fellow Americans")), "{previews:?}");
    assert!(f.latency < Duration::from_secs(3));
}

#[test]
fn nothing_is_lost_when_audio_outruns_recognition() {
    let (d, rx) = start(microphone(speech().repeat(4), 15.0, None, true));
    std::thread::sleep(Duration::from_millis(6_000));
    d.stop();
    let (f, _) = finish(&rx);
    assert_eq!(f.text.matches("fellow Americans").count(), 4, "{}", f.text);
}

#[test]
fn silence_gives_no_text() {
    let (d, rx) = start(microphone(vec![], 10.0, None, true));
    std::thread::sleep(Duration::from_millis(500));
    d.stop();
    assert_eq!(finish(&rx).0.text, "");
}

#[test]
fn cancel_discards_and_the_next_dictation_works() {
    let (d, rx) = start(microphone(speech(), 10.0, None, true));
    std::thread::sleep(Duration::from_millis(400));
    d.cancel();
    let t = Instant::now();
    while !matches!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), E::Cancelled) {}
    assert!(t.elapsed() < Duration::from_secs(2));
    d.start(job());
    std::thread::sleep(Duration::from_millis(1500));
    d.stop();
    assert!(finish(&rx).0.text.contains("your country"));
}

#[test]
fn carries_on_when_the_microphone_disappears() {
    let (d, rx) = start(microphone(speech(), 5.0, Some(80_000), true));
    std::thread::sleep(Duration::from_millis(4_500));
    d.stop();
    let (f, _) = finish(&rx);
    assert_eq!((words(&f.text).as_str(), f.microphone_lost), (JFK, false));
}

#[test]
fn keeps_what_was_said_when_no_microphone_is_left() {
    let (_d, rx) = start(microphone(speech(), 5.0, Some(80_000), false));
    let (f, _) = finish(&rx);
    assert!(f.microphone_lost && words(&f.text).starts_with("and so my fellow americans"), "{}", f.text);
}
