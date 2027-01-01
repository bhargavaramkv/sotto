//! Accuracy and latency of the recognition strategies on a folder of 16 kHz WAVs with refs.tsv.
//! bench <model.tzf> <silero.onnx> <folder> <threads> <mode> [max clips]
//! mode: full | beam1 | low | low1 (live session: options), file (second pass only)
use std::time::Instant;
use tinyasr::{Event, Models, Options, Session, Transcription, Word};

fn norm(s: &str) -> Vec<String> {
    s.to_lowercase().replace('-', " ").split_whitespace()
        .map(|w| w.chars().filter(|c| c.is_alphanumeric() || *c == '\'').collect::<String>())
        .filter(|w| !w.is_empty())
        .map(|w| match w.as_str() { "mr" => "mister".into(), "mrs" => "missus".into(), _ => w })
        .collect()
}
fn edits(a: &[String], b: &[String]) -> usize {
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut diag = row[0]; row[0] = i;
        for j in 1..=b.len() {
            let v = (diag + (a[i - 1] != b[j - 1]) as usize).min(row[j] + 1).min(row[j - 1] + 1);
            diag = row[j]; row[j] = v;
        }
    }
    row[b.len()]
}
fn text(w: &[Word]) -> String { w.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ") }
fn pct(v: &mut [f64], p: f64) -> f64 { v.sort_by(f64::total_cmp); v[((v.len() - 1) as f64 * p) as usize] * 1000.0 }

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (dir, threads) = (std::path::Path::new(&a[3]), a[4].parse().unwrap());
    let t = Instant::now();
    let mut m = Models::load_file(&a[1], &a[2]).unwrap();
    m.set_threads(threads);
    println!("threads {threads}; load {:.0} ms; chunk {} ms", t.elapsed().as_secs_f64() * 1e3, m.chunk_ms());
    let mode = a[5].as_str();
    let max = a.get(6).map_or(usize::MAX, |n| n.parse().unwrap());
    let (mut words, mut dur) = (0, 0.0);
    let mut err = [0usize; 2];
    let (mut live_t, mut file_t) = (0.0, 0.0);
    let (mut push, mut fin_live, mut fin_file, mut whole) = (vec![], vec![], vec![], vec![]);
    for line in std::fs::read_to_string(dir.join("refs.tsv")).unwrap().lines().take(max) {
        let (f, r) = line.split_once('\t').unwrap();
        let x: Vec<f32> = hound::WavReader::open(dir.join(f)).unwrap().samples::<i16>().map(|s| s.unwrap() as f32 / 32768.0).collect();
        dur += x.len() as f64 / 16000.0;
        let r = norm(r);
        words += r.len();
        let mut s = Session::new(&m, "en", Options { beam: if mode.ends_with('1') { 1 } else { 4 }, low_cpu: mode.starts_with("low"), ..Default::default() }).unwrap();
        let mut f = Transcription::new(&m, "en", 4).unwrap();
        // BIAS="score,term,term": what an unrelated dictionary does to accuracy
        if let Ok(b) = std::env::var("BIAS") {
            let mut b = b.split(',');
            let score = b.next().unwrap().parse().unwrap();
            f.set_context_phrases(&b.collect::<Vec<_>>(), score);
        }
        let (mut live, mut file) = (vec![], vec![]);
        let take = |ev: Vec<Event>, o: &mut Vec<Word>| for e in ev { match e { Event::Commit(w) => o.extend(w), Event::Replace(w) => *o = w, _ => {} } };
        for c in x.chunks(1600) {
            if mode != "file" { let t = Instant::now(); take(s.push(c), &mut live); let e = t.elapsed().as_secs_f64(); push.push(e); live_t += e; continue }
            let t = Instant::now(); f.push(c); for w in f.by_ref() { file.extend(w) } file_t += t.elapsed().as_secs_f64();
        }
        if mode != "file" { let t = Instant::now(); take(s.finish(), &mut live); let e = t.elapsed().as_secs_f64(); fin_live.push(e); live_t += e; } else {
        let t = Instant::now(); f.finish(); for w in f { file.extend(w) } let e = t.elapsed().as_secs_f64(); fin_file.push(e); file_t += e;
        let t = Instant::now(); let mut g = Transcription::new(&m, "en", 4).unwrap(); g.push(&x); g.finish(); let _ = g.by_ref().count(); whole.push(t.elapsed().as_secs_f64()); }
        let (l, fl) = (text(&live), text(&file));
        err[0] += edits(&r, &norm(&l)); err[1] += edits(&r, &norm(&fl));
        if max < 5 { println!("{l}{fl}"); }
    }
    println!("audio {dur:.0} s, {words} words");
    let live = mode != "file";
    println!("{mode}: WER {:.2}%  {:.1}x realtime", 100.0 * err[!live as usize] as f64 / words as f64, dur / if live { live_t } else { file_t });
    if live { println!("  push (100 ms audio) p50 {:.1} p95 {:.1} max {:.1} ms", pct(&mut push, 0.5), pct(&mut push, 0.95), pct(&mut push, 1.0)); }
    for (n, v) in [("live finish", &mut fin_live), ("incremental finish", &mut fin_file), ("one-shot", &mut whole)] {
        if !v.is_empty() { println!("  after stop: {n:<18} p50 {:.0} p95 {:.0} max {:.0} ms", pct(v, 0.5), pct(v, 0.95), pct(v, 1.0)); }
    }
}
