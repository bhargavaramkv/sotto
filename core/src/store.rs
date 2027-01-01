//! Local database: history, dictionary and settings.

use crate::settings::{Mode, Settings};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::{Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("The local database failed: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("Saved data could not be read: {0}")]
    Json(#[from] serde_json::Error),
}

type Result<T> = std::result::Result<T, StoreError>;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub id: i64,
    /// Unix milliseconds.
    pub created_at: i64,
    /// What was recognized.
    pub raw: String,
    /// What was inserted.
    pub text: String,
    pub mode: Mode,
    pub app: String,
    pub duration_ms: i64,
    /// Name of the language model that rewrote it, if one did.
    pub ai_model: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Term {
    #[serde(default)]
    pub id: i64,
    /// How it should be written.
    pub term: String,
    /// What the recognizer tends to write instead.
    #[serde(default)]
    pub heard_as: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct Stats {
    pub dictations: i64,
    pub words: i64,
    #[serde(rename = "durationMs")]
    pub duration_ms: i64,
}

pub struct Store {
    db: Mutex<Connection>,
}

pub fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

impl Store {
    pub fn open(path: &Path) -> Result<Store> {
        Store::init(Connection::open(path)?)
    }

    fn init(db: Connection) -> Result<Store> {
        // secure_delete: deleted dictations are overwritten, not left in free pages
        db.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA secure_delete = ON;
             CREATE TABLE IF NOT EXISTS settings (id INTEGER PRIMARY KEY CHECK (id = 1), json TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS dictionary (
                 id INTEGER PRIMARY KEY, term TEXT NOT NULL UNIQUE COLLATE NOCASE, heard_as TEXT NOT NULL DEFAULT '[]');
             CREATE TABLE IF NOT EXISTS history (
                 id INTEGER PRIMARY KEY, created_at INTEGER NOT NULL, raw TEXT NOT NULL, text TEXT NOT NULL,
                 mode TEXT NOT NULL, app TEXT NOT NULL, duration_ms INTEGER NOT NULL, ai_model TEXT);
             CREATE INDEX IF NOT EXISTS history_created ON history (created_at);",
        )?;
        Ok(Store { db: Mutex::new(db) })
    }

    fn db(&self) -> MutexGuard<'_, Connection> {
        self.db.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn settings(&self) -> Result<Settings> {
        let json: Option<String> = self.db().query_row("SELECT json FROM settings", [], |r| r.get(0)).optional()?;
        Ok(json.map(|j| serde_json::from_str(&j)).transpose()?.unwrap_or_default())
    }

    pub fn save_settings(&self, s: &Settings) -> Result<()> {
        self.db().execute("INSERT OR REPLACE INTO settings (id, json) VALUES (1, ?1)", [serde_json::to_string(s)?])?;
        Ok(())
    }

    pub fn add_entry(&self, e: &Entry) -> Result<i64> {
        let db = self.db();
        db.execute(
            "INSERT INTO history (created_at, raw, text, mode, app, duration_ms, ai_model) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![e.created_at, e.raw, e.text, serde_json::to_string(&e.mode)?, e.app, e.duration_ms, e.ai_model],
        )?;
        Ok(db.last_insert_rowid())
    }

    /// Newest first. An empty query matches everything.
    pub fn history(&self, query: &str, limit: u32, offset: u32) -> Result<Vec<Entry>> {
        let escaped = query.trim().replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
        let db = self.db();
        let mut q = db.prepare_cached(
            "SELECT id, created_at, raw, text, mode, app, duration_ms, ai_model FROM history
             WHERE text LIKE ?1 ESCAPE '\\' OR raw LIKE ?1 ESCAPE '\\' OR app LIKE ?1 ESCAPE '\\'
             ORDER BY created_at DESC, id DESC LIMIT ?2 OFFSET ?3",
        )?;
        let rows = q.query_map(params![format!("%{escaped}%"), limit, offset], entry)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn edit_entry(&self, id: i64, text: &str) -> Result<()> {
        self.db().execute("UPDATE history SET text = ?2 WHERE id = ?1", params![id, text])?;
        Ok(())
    }

    pub fn delete_entry(&self, id: i64) -> Result<()> {
        self.db().execute("DELETE FROM history WHERE id = ?1", [id])?;
        self.checkpoint();
        Ok(())
    }

    pub fn clear_history(&self) -> Result<()> {
        self.db().execute("DELETE FROM history", [])?;
        self.checkpoint();
        Ok(())
    }

    /// Delete entries older than the retention period.
    pub fn prune(&self, days: Option<u32>) -> Result<usize> {
        let Some(days) = days else { return Ok(0) };
        let n = self.db().execute("DELETE FROM history WHERE created_at < ?1", [now_ms() - i64::from(days) * 86_400_000])?;
        if n > 0 {
            self.checkpoint();
        }
        Ok(n)
    }

    /// Empty the write-ahead log, which still holds deleted text otherwise.
    fn checkpoint(&self) {
        if let Err(e) = self.db().query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(())) {
            tracing::warn!("checkpoint failed: {e}");
        }
    }

    pub fn stats(&self, since_ms: i64) -> Result<Stats> {
        let db = self.db();
        let mut q = db.prepare_cached("SELECT text, duration_ms FROM history WHERE created_at >= ?1")?;
        let mut stats = Stats::default();
        let rows = q.query_map([since_ms], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
        for row in rows {
            let (text, ms) = row?;
            stats.dictations += 1;
            stats.words += text.split_whitespace().count() as i64;
            stats.duration_ms += ms;
        }
        Ok(stats)
    }

    pub fn terms(&self) -> Result<Vec<Term>> {
        let db = self.db();
        let mut q = db.prepare_cached("SELECT id, term, heard_as FROM dictionary ORDER BY id DESC")?;
        let rows = q.query_map([], |r| {
            let heard: String = r.get(2)?;
            Ok(Term { id: r.get(0)?, term: r.get(1)?, heard_as: serde_json::from_str(&heard).unwrap_or_default() })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Add a term, or replace the one with the same id or spelling.
    pub fn save_term(&self, t: &Term) -> Result<()> {
        let heard: Vec<&str> = t.heard_as.iter().map(|h| h.trim()).filter(|h| !h.is_empty()).collect();
        let id = (t.id > 0).then_some(t.id);
        self.db().execute(
            "INSERT OR REPLACE INTO dictionary (id, term, heard_as) VALUES (?1, ?2, ?3)",
            params![id, t.term.trim(), serde_json::to_string(&heard)?],
        )?;
        Ok(())
    }

    pub fn delete_term(&self, id: i64) -> Result<()> {
        self.db().execute("DELETE FROM dictionary WHERE id = ?1", [id])?;
        Ok(())
    }
}

fn entry(r: &Row) -> rusqlite::Result<Entry> {
    let mode: String = r.get(4)?;
    Ok(Entry {
        id: r.get(0)?,
        created_at: r.get(1)?,
        raw: r.get(2)?,
        text: r.get(3)?,
        mode: serde_json::from_str(&mode).unwrap_or(Mode::Clean),
        app: r.get(5)?,
        duration_ms: r.get(6)?,
        ai_model: r.get(7)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> Store {
        Store::init(Connection::open_in_memory().unwrap()).unwrap()
    }

    fn add(s: &Store, text: &str, age_days: i64) -> i64 {
        let e = Entry {
            id: 0, created_at: now_ms() - age_days * 86_400_000, raw: text.into(), text: text.into(),
            mode: Mode::Technical, app: "Code".into(), duration_ms: 1000, ai_model: None,
        };
        s.add_entry(&e).unwrap()
    }

    #[test]
    fn history_search_edit_delete() {
        let s = store();
        add(&s, "fifty percent", 2);
        let id = add(&s, "a 50% discount", 1);
        assert_eq!(s.history("", 10, 0).unwrap().iter().map(|e| e.id).collect::<Vec<_>>(), [2, 1]);
        assert_eq!(s.history("%", 10, 0).unwrap().len(), 1, "wildcards are literal");
        assert_eq!(s.history("PERCENT", 10, 0).unwrap().len(), 1);
        s.edit_entry(id, "edited").unwrap();
        let e = &s.history("edited", 10, 0).unwrap()[0];
        assert_eq!((e.raw.as_str(), e.mode), ("a 50% discount", Mode::Technical));
        s.delete_entry(id).unwrap();
        assert_eq!(s.stats(0).unwrap().words, 2);
        s.clear_history().unwrap();
        assert!(s.history("", 10, 0).unwrap().is_empty());
    }

    #[test]
    fn retention() {
        let s = store();
        add(&s, "old", 40);
        add(&s, "new", 1);
        assert_eq!(s.prune(None).unwrap(), 0);
        assert_eq!(s.prune(Some(30)).unwrap(), 1);
        assert_eq!(s.history("", 10, 0).unwrap()[0].text, "new");
    }

    #[test]
    fn settings_and_terms() {
        let s = store();
        assert_eq!(s.settings().unwrap(), Settings::default());
        s.save_settings(&Settings { language: "de".into(), ..Settings::default() }).unwrap();
        assert_eq!(s.settings().unwrap().language, "de");
        s.save_term(&Term { id: 0, term: " Kubernetes ".into(), heard_as: vec!["cooper netties".into(), " ".into()] }).unwrap();
        s.save_term(&Term { id: 0, term: "kubernetes".into(), heard_as: vec![] }).unwrap();
        let t = s.terms().unwrap();
        assert_eq!((t.len(), t[0].term.as_str()), (1, "kubernetes"));
        s.delete_term(t[0].id).unwrap();
        assert!(s.terms().unwrap().is_empty());
    }

    #[test]
    fn deleted_text_leaves_the_disk() {
        let dir = std::env::temp_dir().join(format!("sotto-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let s = Store::open(&dir.join("s.db")).unwrap();
        add(&s, "xyzzy-secret-dictation", 0);
        s.clear_history().unwrap();
        for f in std::fs::read_dir(&dir).unwrap() {
            let bytes = std::fs::read(f.unwrap().path()).unwrap();
            assert!(!bytes.windows(12).any(|w| w == b"xyzzy-secret"));
        }
        drop(s);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
