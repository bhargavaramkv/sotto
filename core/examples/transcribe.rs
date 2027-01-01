//! Run WAV files (16 kHz mono) through the same path as a dictation.
//! transcribe <models folder> <speed> <repeat> <file.wav> [dictionary term]...
//! Speed 1 is real time; higher feeds faster. Reports delay, CPU use and memory.
use sotto_core::asr::{SpeechEngine, TinyAsr};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

fn cpu() -> f64 {
    let (mut c, mut e, mut k, mut u) = <(FILETIME, FILETIME, FILETIME, FILETIME)>::default();
    unsafe { GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u) }.unwrap();
    let s = |t: FILETIME| ((u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)) as f64 / 1e7;
    s(k) + s(u)
}

fn memory() -> usize {
    let mut m = PROCESS_MEMORY_COUNTERS::default();
    unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut m, size_of_val(&m) as u32) }.unwrap();
    m.PagefileUsage >> 20
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let dir = std::path::Path::new(&a[1]);
    let (speed, repeat): (f64, usize) = (a[2].parse().unwrap(), a[3].parse().unwrap());
    let engine = TinyAsr::load(&dir.join("en-ru-uk.tzf"), &dir.join("silero_vad.onnx"), Some(&dir.join("tinypar.tpar"))).unwrap();
    let audio: Vec<f32> = hound::WavReader::open(&a[4]).unwrap().samples::<i16>().map(|s| f32::from(s.unwrap()) / 32768.0).collect();
    let audio = audio.repeat(repeat);
    let phrases: Vec<&str> = a[5..].iter().map(String::as_str).collect();
    let mut asr = engine.start("en", &phrases).unwrap();
    println!("loaded: {} MB", memory());
    let (start, cpu0) = (Instant::now(), cpu());
    let mut worst = Duration::ZERO;
    for (i, chunk) in audio.chunks(1600).enumerate() {
        let due = start + Duration::from_secs_f64((i + 1) as f64 * 0.1 / speed);
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
        asr.push(chunk, speed <= 1.0);
        worst = worst.max(due.elapsed());
        if i % 1200 == 1199 {
            println!("{:>4} s: {} MB", (i + 1) / 10, memory());
        }
    }
    let used = cpu() - cpu0;
    let t = Instant::now();
    let text = asr.finish();
    let seconds = audio.len() as f64 / 16000.0;
    println!("{seconds:.0} s of audio; {:.0}% of one core; furthest behind {} ms; finished in {} ms; {} words", 100.0 * used / seconds, worst.as_millis(), t.elapsed().as_millis(), text.split_whitespace().count());
    println!("{}", text.chars().take(600).collect::<String>());
}
