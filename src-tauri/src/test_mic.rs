//! Stands in for the microphone in end-to-end tests: plays a 16 kHz WAV file in real time, then silence.

use sotto_core::audio::AudioError;
use sotto_core::dictation::OpenMicrophone;
use std::sync::mpsc::{TryRecvError, channel};
use std::time::{Duration, Instant};

pub fn open() -> Option<OpenMicrophone> {
    let path = std::env::var_os("SOTTO_TEST_WAV")?;
    Some(Box::new(move |_, level, sink| {
        let mut wav = hound::WavReader::open(&path).map_err(|e| AudioError::Open(e.to_string()))?;
        let audio: Vec<f32> = wav.samples::<i16>().map(|s| f32::from(s.unwrap_or(0)) / 32768.0).collect();
        let (open, closed) = channel::<()>();
        std::thread::spawn(move || {
            let start = Instant::now();
            for i in 0.. {
                if closed.try_recv() == Err(TryRecvError::Disconnected) {
                    return;
                }
                let x = audio.get(i * 160..(i + 1) * 160).map_or_else(|| vec![0.0; 160], <[f32]>::to_vec);
                level.measure(&x);
                sink.audio(x);
                std::thread::sleep((start + Duration::from_millis(10 * (i as u64 + 1))).saturating_duration_since(Instant::now()));
            }
        });
        Ok((Box::new(open), "Test recording".into()))
    }))
}
