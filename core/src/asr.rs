//! Speech recognition behind a small interface, with TinyASR as the implementation.
//!
//! TinyASR offers a live session and a more accurate pass over finished audio. Both run here at once: the live one,
//! set to its cheapest options, only feeds the on-screen preview; the accurate one consumes the same audio sentence by
//! sentence while the user is still talking, so little is left to decode when they stop, and gives the final text.

use std::path::Path;
use tinyasr::{Event, Models, Options, Session, Transcription, Word};

/// 16 kHz mono f32 in [-1, 1] is what every engine gets.
pub const SAMPLE_RATE: u32 = tinyasr::SAMPLE_RATE;

/// Four threads were fastest on a 6-core i7-10750H; six were slower.
const THREADS: usize = 4;

/// TinyASR ignores biasing phrases past this many.
pub const MAX_PHRASES: usize = 64;

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct AsrError(pub String);

pub trait SpeechEngine {
    /// Begin one dictation. `phrases` are words the speaker is likely to use.
    fn start<'a>(&'a self, language: &str, phrases: &[&str]) -> Result<Box<dyn Recognition + 'a>, AsrError>;
}

pub trait Recognition {
    /// Feed audio. `preview` false skips the live text, to catch up quickly once recording has stopped.
    fn push(&mut self, audio: &[f32], preview: bool);
    /// The live text so far.
    fn preview(&self) -> String;
    /// End of audio: the final transcript, empty if nobody spoke.
    fn finish(self: Box<Self>) -> String;
}

pub struct TinyAsr {
    models: Models,
}

impl TinyAsr {
    pub fn load(recognizer: &Path, vad: &Path, paragraphs: Option<&Path>) -> Result<TinyAsr, AsrError> {
        let err = |e: &str| AsrError(format!("The speech model could not be loaded: {e}"));
        let mut models = Models::load_file(recognizer, vad).map_err(err)?;
        models.set_para_file(paragraphs).map_err(err)?;
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        models.set_threads(THREADS.min((cores / 2).max(1)));
        Ok(TinyAsr { models })
    }
}

impl SpeechEngine for TinyAsr {
    fn start<'a>(&'a self, language: &str, phrases: &[&str]) -> Result<Box<dyn Recognition + 'a>, AsrError> {
        let options = Options { beam: 1, low_cpu: true, ..Options::default() };
        let mut live = Session::new(&self.models, language, options).map_err(AsrError)?;
        let mut accurate = Transcription::new(&self.models, language, tinyasr::DEFAULT_BEAM).map_err(AsrError)?;
        live.set_context_phrases(phrases, tinyasr::DEFAULT_CONTEXT_SCORE);
        accurate.set_context_phrases(phrases, tinyasr::DEFAULT_CONTEXT_SCORE);
        Ok(Box::new(Running { live, accurate, committed: Vec::new(), open: Vec::new(), words: Vec::new() }))
    }
}

struct Running<'m> {
    live: Session<'m>,
    accurate: Transcription<'m>,
    committed: Vec<Word>,
    open: Vec<Word>,
    words: Vec<Word>,
}

impl Recognition for Running<'_> {
    fn push(&mut self, audio: &[f32], preview: bool) {
        self.accurate.push(audio);
        for words in self.accurate.by_ref() {
            self.words.extend(words);
        }
        if !preview {
            return;
        }
        for event in self.live.push(audio) {
            match event {
                Event::Commit(words) => {
                    self.committed.extend(words);
                    self.open.clear();
                }
                Event::Replace(words) => self.committed = words,
                Event::Partial { mut open, tail } => {
                    open.extend(tail);
                    self.open = open;
                }
                Event::Eou { .. } => {}
            }
        }
    }

    fn preview(&self) -> String {
        // the overlay shows only the end of a long dictation
        let from = self.committed.len().saturating_sub(60);
        join(self.committed[from..].iter().chain(&self.open))
    }

    fn finish(mut self: Box<Self>) -> String {
        self.accurate.finish();
        for words in self.accurate.by_ref() {
            self.words.extend(words);
        }
        join(&self.words)
    }
}

/// Words to text. Line breaks arrive as words of their own, and some scripts mark words written without a space.
fn join<'w>(words: impl IntoIterator<Item = &'w Word>) -> String {
    let mut out = String::new();
    for w in words {
        let is_break = w.text.starts_with('\n');
        if !(out.is_empty() || out.ends_with('\n') || is_break || w.join) {
            out.push(' ');
        }
        if !(is_break && out.is_empty()) {
            out.push_str(&w.text);
        }
    }
    out.truncate(out.trim_end().len());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(text: &str, join: bool) -> Word {
        Word { text: text.into(), start: 0.0, end: 0.0, join }
    }

    #[test]
    fn joins_words_breaks_and_unspaced_scripts() {
        let words = [w("\n", false), w("One.", false), w("\n\n", false), w("Two", false), w("x", true), w("three", false), w("\n", false)];
        assert_eq!(join(&words), "One.\n\nTwox three");
    }
}
