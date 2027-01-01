//! Microphone capture, converted to 16 kHz mono.

use crate::asr::SAMPLE_RATE;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Device, ErrorKind, FromSample, SampleFormat, SizedSample};
use serde::Serialize;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

#[derive(Debug, thiserror::Error)]
pub enum AudioError {
    #[error("No microphone was found. Connect one, or choose another in Settings.")]
    NoDevice,
    #[error("Windows is blocking microphone access. Allow it in Settings > Privacy & security > Microphone.")]
    Blocked,
    #[error("The microphone could not be opened: {0}")]
    Open(String),
}

impl From<cpal::Error> for AudioError {
    fn from(e: cpal::Error) -> Self {
        match e.kind() {
            ErrorKind::PermissionDenied => AudioError::Blocked,
            ErrorKind::DeviceNotAvailable => AudioError::NoDevice,
            _ => AudioError::Open(e.to_string()),
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Microphone {
    pub id: String,
    pub name: String,
}

pub fn microphones() -> Result<Vec<Microphone>, AudioError> {
    Ok(cpal::default_host()
        .input_devices()?
        .filter_map(|d| Some(Microphone { id: d.id().ok()?.to_string(), name: d.description().ok()?.name().to_string() }))
        .collect())
}

/// Load Windows' audio system and find the default microphone without opening it: the first time takes a few hundred
/// milliseconds, which would otherwise cut into the first dictation.
pub fn warm_up() {
    if let Some(d) = cpal::default_host().default_input_device() {
        let _ = d.default_input_config();
    }
}

/// Loudness of the newest audio, 0 to 1, shared with whoever draws the meter.
#[derive(Clone, Default)]
pub struct Level(Arc<AtomicU32>);

impl Level {
    pub fn get(&self) -> f32 {
        f32::from_bits(self.0.load(Ordering::Relaxed))
    }

    pub fn clear(&self) {
        self.set(0.0);
    }

    fn set(&self, v: f32) {
        self.0.store(v.to_bits(), Ordering::Relaxed);
    }

    /// Speech sits roughly between -55 and -15 dBFS; map that range onto the meter.
    pub fn measure(&self, mono: &[f32]) {
        if mono.is_empty() {
            return;
        }
        let rms = (mono.iter().map(|x| x * x).sum::<f32>() / mono.len() as f32).sqrt();
        let db = 20.0 * rms.max(1e-7).log10();
        self.set(((db + 55.0) / 40.0).clamp(0.0, 1.0));
    }
}

/// An open microphone. Dropping it closes the device.
pub struct Capture {
    _stream: cpal::Stream,
    pub device: String,
}

impl Capture {
    /// Open `id`, or the default device if it is None or no longer there. `on_audio` and `on_lost` run on audio
    /// threads and must not block.
    pub fn open(
        id: Option<&str>,
        level: Level,
        on_audio: impl FnMut(Vec<f32>) + Send + 'static,
        on_lost: impl FnMut() + Send + 'static,
    ) -> Result<Capture, AudioError> {
        let host = cpal::default_host();
        let device = id
            .and_then(|id| id.parse().ok())
            .and_then(|id| host.device_by_id(&id))
            .filter(|d| d.default_input_config().is_ok())
            .or_else(|| host.default_input_device())
            .ok_or(AudioError::NoDevice)?;
        let format = device.default_input_config()?.sample_format();
        let stream = match format {
            SampleFormat::F32 => build::<f32>(&device, level, on_audio, on_lost),
            SampleFormat::I16 => build::<i16>(&device, level, on_audio, on_lost),
            SampleFormat::I32 => build::<i32>(&device, level, on_audio, on_lost),
            SampleFormat::U8 => build::<u8>(&device, level, on_audio, on_lost),
            other => Err(AudioError::Open(format!("unsupported sample format {other}"))),
        }?;
        stream.play()?;
        Ok(Capture { _stream: stream, device: device.description().map_or_else(|_| "Microphone".into(), |d| d.name().to_string()) })
    }
}

fn build<T>(
    device: &Device,
    level: Level,
    mut on_audio: impl FnMut(Vec<f32>) + Send + 'static,
    mut on_lost: impl FnMut() + Send + 'static,
) -> Result<cpal::Stream, AudioError>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let config: cpal::StreamConfig = device.default_input_config()?.into();
    let channels = config.channels as usize;
    let mut resampler = Resampler::new(config.sample_rate, SAMPLE_RATE);
    Ok(device.build_input_stream(
        config,
        move |data: &[T], _: &_| {
            let mono: Vec<f32> =
                data.chunks_exact(channels).map(|f| f.iter().map(|s| s.to_sample::<f32>()).sum::<f32>() / channels as f32).collect();
            level.measure(&mono);
            on_audio(resampler.push(&mono));
        },
        move |e| match e.kind() {
            // the stream keeps running after these
            ErrorKind::DeviceChanged | ErrorKind::Xrun | ErrorKind::RealtimeDenied => tracing::warn!("audio stream: {e}"),
            _ => {
                tracing::warn!("audio stream lost: {e}");
                on_lost();
            }
        },
        None,
    )?)
}

/// Streaming windowed-sinc resampler for whole-number sample rates.
pub struct Resampler {
    from: u64,
    to: u64,
    half: usize,      // taps on each side of the output position
    kernel: Vec<f32>, // `phases` rows of 2 * half taps
    phases: usize,
    buf: Vec<f32>, // input from sample `start` on, with `half` samples of history
    start: u64,
    next: u64, // index of the next output sample
}

impl Resampler {
    pub fn new(from: u32, to: u32) -> Resampler {
        let g = gcd(from, to);
        let (from, to) = (u64::from(from / g), u64::from(to / g));
        let cutoff = (to as f64 / from as f64).min(1.0) * 0.94;
        let half = (16.0 / cutoff).ceil() as usize;
        let phases = to as usize;
        let mut kernel = Vec::with_capacity(phases * 2 * half);
        for p in 0..phases {
            let frac = p as f64 / to as f64;
            let row: Vec<f64> = (0..2 * half)
                .map(|i| {
                    let x = i as f64 - (half as f64 - 1.0) - frac;
                    let t = std::f64::consts::PI * x;
                    let sinc = if x.abs() < 1e-9 { cutoff } else { (t * cutoff).sin() / t };
                    let window = 0.5 + 0.5 * (t / half as f64).cos();
                    if x.abs() < half as f64 { sinc * window } else { 0.0 }
                })
                .collect();
            let sum: f64 = row.iter().sum();
            kernel.extend(row.iter().map(|k| (k / sum) as f32));
        }
        Resampler { from, to, half, kernel, phases, buf: vec![0.0; half - 1], start: 0, next: 0 }
    }

    pub fn push(&mut self, x: &[f32]) -> Vec<f32> {
        if self.from == self.to {
            return x.to_vec();
        }
        self.buf.extend_from_slice(x);
        let mut out = Vec::with_capacity(x.len() * self.to as usize / self.from as usize + 1);
        loop {
            let pos = self.next * self.from;
            let i = (pos / self.to - self.start) as usize;
            if i + 2 * self.half > self.buf.len() {
                self.buf.drain(..i.min(self.buf.len()));
                self.start += i as u64;
                return out;
            }
            let phase = (pos % self.to) as usize % self.phases;
            let row = &self.kernel[phase * 2 * self.half..][..2 * self.half];
            out.push(self.buf[i..i + 2 * self.half].iter().zip(row).map(|(a, b)| a * b).sum());
            self.next += 1;
        }
    }
}

fn gcd(a: u32, b: u32) -> u32 {
    if b == 0 { a } else { gcd(b, a % b) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(hz: f64, rate: u32, n: usize) -> Vec<f32> {
        (0..n).map(|i| (std::f64::consts::TAU * hz * i as f64 / f64::from(rate)).sin() as f32).collect()
    }

    fn resample(x: &[f32], rate: u32, chunk: usize) -> Vec<f32> {
        let mut r = Resampler::new(rate, 16_000);
        x.chunks(chunk).flat_map(|c| r.push(c)).collect()
    }

    #[test]
    fn keeps_speech_frequencies_exactly_in_place() {
        for rate in [44_100, 48_000, 96_000, 8_000] {
            let out = resample(&sine(1000.0, rate, rate as usize), rate, 480);
            assert!((15_900..=16_000).contains(&out.len()), "{rate}: {} samples", out.len());
            let want = sine(1000.0, 16_000, out.len());
            let worst = out[200..].iter().zip(&want[200..]).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
            assert!(worst < 0.01, "{rate}: off by {worst}");
        }
    }

    #[test]
    fn removes_what_would_alias() {
        let out = resample(&sine(11_000.0, 48_000, 48_000), 48_000, 480);
        assert!(out[200..].iter().all(|x| x.abs() < 0.01));
    }

    #[test]
    fn chunk_size_does_not_matter() {
        let x = sine(440.0, 44_100, 20_000);
        let (a, b) = (resample(&x, 44_100, 1), resample(&x, 44_100, 7_777));
        assert_eq!(a[..a.len().min(b.len())], b[..a.len().min(b.len())]);
    }

    #[test]
    fn level_maps_speech_loudness() {
        let l = Level::default();
        l.measure(&[0.0; 100]);
        assert_eq!(l.get(), 0.0);
        l.measure(&sine(200.0, 16_000, 1600));
        assert_eq!(l.get(), 1.0);
    }
}
