//! How quickly the microphone starts. Opens it three times for half a second and discards the audio.
//! With --closed, only times the preparation the app does at launch, which leaves the microphone off.
use sotto_core::audio::{Capture, Level};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

fn main() {
    let t = Instant::now();
    sotto_core::audio::warm_up();
    println!("warm-up, without opening: {} ms", t.elapsed().as_millis());
    if std::env::args().any(|a| a == "--closed") {
        return;
    }
    for _ in 0..3 {
        let (tx, rx) = channel();
        let t = Instant::now();
        let mic = Capture::open(None, Level::default(), move |x| { let _ = tx.send((Instant::now(), x.len())); }, || {}).unwrap();
        let open = t.elapsed();
        std::thread::sleep(Duration::from_millis(500));
        let name = mic.device.clone();
        drop(mic);
        let got: Vec<_> = rx.iter().collect();
        let n: usize = got.iter().map(|g| g.1).sum();
        let first = got.first().map(|g| (g.0 - t).as_millis());
        println!("{name}: open {} ms, first audio after {first:?} ms, {n} samples at 16 kHz", open.as_millis());
    }
}
