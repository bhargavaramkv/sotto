//! Speech model files: which exist, which are installed, and fetching them.
//!
//! Downloads come from a fixed revision of Telegram's Hugging Face repository and must match a recorded SHA-256. They
//! only happen when the user asks for another language: the English files ship with the app.

use flate2::read::GzDecoder;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{self, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

const REVISION: &str = "688bb321efd4609a4ff1378647faba0a6ce4e48e";
pub const VAD: &str = "silero_vad.onnx";
pub const PARAGRAPHS: &str = "tinypar.tpar";

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ModelFile {
    pub file: String,
    pub languages: Vec<String>,
    /// Of the gzipped download.
    pub sha256: String,
    pub size: u64,
}

static FILES: LazyLock<Vec<ModelFile>> = LazyLock::new(|| serde_json::from_str(include_str!("models.json")).expect("models.json is valid"));

#[derive(Debug, thiserror::Error)]
pub enum ModelError {
    #[error("There is no speech model for \"{0}\".")]
    UnknownLanguage(String),
    #[error("The download failed: {0}")]
    Network(String),
    #[error("The downloaded file is damaged or was changed. Try again.")]
    Checksum,
    #[error("The model could not be saved: {0}")]
    Disk(#[from] io::Error),
}

#[derive(Clone, Debug, Serialize)]
pub struct LanguagePack {
    pub file: String,
    pub languages: Vec<String>,
    pub size: u64,
    pub installed: bool,
}

pub struct ModelStore {
    dir: PathBuf,
}

impl ModelStore {
    pub fn new(dir: PathBuf) -> ModelStore {
        ModelStore { dir }
    }

    pub fn path(&self, file: &str) -> PathBuf {
        self.dir.join(file)
    }

    pub fn packs(&self) -> Vec<LanguagePack> {
        FILES
            .iter()
            .filter(|f| f.file.ends_with(".tzf"))
            .map(|f| LanguagePack { file: f.file.clone(), languages: f.languages.clone(), size: f.size, installed: self.path(&f.file).exists() })
            .collect()
    }

    pub fn for_language(&self, language: &str) -> Result<&'static ModelFile, ModelError> {
        FILES.iter().find(|f| f.file.ends_with(".tzf") && f.languages.iter().any(|l| l == language)).ok_or_else(|| ModelError::UnknownLanguage(language.into()))
    }

    /// Unpack the files shipped with the app that are not installed yet.
    pub fn install_bundled(&self, bundle: &Path) -> Result<(), ModelError> {
        for f in FILES.iter().filter(|f| !self.path(&f.file).exists()) {
            if let Ok(gz) = File::open(bundle.join(format!("{}.gz", f.file))) {
                self.install(f, BufReader::new(gz), |_| {})?;
            }
        }
        Ok(())
    }

    /// Download the model for a language. `progress` gets the fraction done.
    pub fn download(&self, language: &str, progress: impl FnMut(f32)) -> Result<(), ModelError> {
        let f = self.for_language(language)?;
        let url = format!("https://huggingface.co/TelegramMessenger/TinyASR/resolve/{REVISION}/models/{}.gz", f.file);
        let response = crate::http::agent(None, 5).get(&url).call().map_err(|e| ModelError::Network(e.to_string()))?;
        if response.status() != 200 {
            return Err(ModelError::Network(format!("HTTP {}", response.status().as_u16())));
        }
        self.install(f, response.into_body().into_reader(), progress)
    }

    pub fn remove(&self, file: &str) -> Result<(), ModelError> {
        // only names from the list, so a caller can't reach outside the folder
        if let Some(f) = FILES.iter().find(|f| f.file == file) {
            fs::remove_file(self.path(&f.file))?;
        }
        Ok(())
    }

    /// Unpack to a temporary file, check the hash of what was read, then move into place.
    fn install(&self, f: &ModelFile, source: impl Read, progress: impl FnMut(f32)) -> Result<(), ModelError> {
        fs::create_dir_all(&self.dir)?;
        let part = self.path(&format!("{}.part", f.file));
        let result = unpack(f, source, &part, progress).and_then(|()| Ok(fs::rename(&part, self.path(&f.file))?));
        if result.is_err() {
            let _ = fs::remove_file(&part);
        }
        result
    }
}

fn unpack(f: &ModelFile, source: impl Read, part: &Path, progress: impl FnMut(f32)) -> Result<(), ModelError> {
    let mut tap = Tap { source, hash: Sha256::new(), read: 0, size: f.size, progress };
    let mut out = File::create(part)?;
    let unpacked = io::copy(&mut GzDecoder::new(&mut tap), &mut out);
    // read to the end even if unpacking failed: a bad hash explains it better than a gzip error
    io::copy(&mut tap, &mut io::sink()).map_err(|e| ModelError::Network(e.to_string()))?;
    if format!("{:x}", tap.hash.finalize()) != f.sha256 {
        return Err(ModelError::Checksum);
    }
    unpacked?;
    out.flush()?;
    Ok(out.sync_all()?)
}

/// Hashes and counts what passes through.
struct Tap<R, P> {
    source: R,
    hash: Sha256,
    read: u64,
    size: u64,
    progress: P,
}

impl<R: Read, P: FnMut(f32)> Read for Tap<R, P> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.source.read(buf)?;
        self.hash.update(&buf[..n]);
        self.read += n as u64;
        (self.progress)((self.read as f32 / self.size as f32).min(1.0));
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gz(data: &[u8]) -> Vec<u8> {
        let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        e.write_all(data).unwrap();
        e.finish().unwrap()
    }

    fn store(name: &str) -> ModelStore {
        let dir = std::env::temp_dir().join(format!("sotto-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        ModelStore::new(dir)
    }

    fn entry(data: &[u8]) -> ModelFile {
        ModelFile { file: "x.tzf".into(), languages: vec![], sha256: format!("{:x}", Sha256::digest(data)), size: data.len() as u64 }
    }

    #[test]
    fn installs_verified_files() {
        let (s, data) = (store("ok"), gz(b"model"));
        let mut last = 0.0;
        s.install(&entry(&data), &data[..], |p| last = p).unwrap();
        assert_eq!(fs::read(s.path("x.tzf")).unwrap(), b"model");
        assert_eq!(last, 1.0);
        fs::remove_dir_all(&s.dir).unwrap();
    }

    #[test]
    fn rejects_changed_and_cut_files() {
        let (s, data) = (store("bad"), gz(b"model"));
        for bad in [gz(b"other"), data[..data.len() - 3].to_vec()] {
            assert!(matches!(s.install(&entry(&data), &bad[..], |_| {}), Err(ModelError::Checksum)));
            assert!(fs::read_dir(&s.dir).unwrap().next().is_none(), "nothing is left behind");
        }
        fs::remove_dir_all(&s.dir).unwrap();
    }

    #[test]
    #[ignore = "downloads 32 MB"]
    fn downloads_a_language() {
        let s = store("download");
        let mut done = 0.0;
        s.download("fr", |p| done = p).unwrap();
        assert!(done == 1.0 && s.packs().iter().any(|p| p.installed && p.languages.contains(&"fr".to_string())));
        fs::remove_dir_all(&s.dir).unwrap();
    }

    #[test]
    fn registry_covers_languages() {
        let s = store("registry");
        assert_eq!(s.for_language("en").unwrap().file, "en-ru-uk.tzf");
        assert_eq!(s.for_language("te").unwrap().file, "ta-te-kn-ml.tzf");
        assert!(s.for_language("xx").is_err());
        assert!(s.packs().iter().all(|p| !p.installed));
        for helper in [VAD, PARAGRAPHS] {
            assert!(FILES.iter().any(|f| f.file == helper));
        }
    }
}
