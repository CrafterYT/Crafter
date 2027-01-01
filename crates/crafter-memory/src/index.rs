//! `index.db`: what is in the notes, for fast answers. It can be deleted at any time.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, UNIX_EPOCH};

use crafter_core::vault::{Entry, Hit};
use crafter_core::{CrafterError, Result};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};

use crate::notes::Note;
use crate::vault::join;
use crate::writer::hash;

/// Raise it whenever the tables or what goes into them change. The index is then made anew.
const VERSION: i64 = 1;

const TABLES: &str = r#"
CREATE TABLE about(name TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;
CREATE TABLE notes(
    id INTEGER PRIMARY KEY, path TEXT NOT NULL UNIQUE, folder TEXT NOT NULL, name TEXT NOT NULL,
    type TEXT NOT NULL, title TEXT NOT NULL, summary TEXT NOT NULL, tags TEXT NOT NULL,
    project TEXT NOT NULL, status TEXT NOT NULL, seen INTEGER NOT NULL, updated TEXT NOT NULL,
    mtime INTEGER NOT NULL, size INTEGER NOT NULL, hash TEXT NOT NULL);
CREATE INDEX notes_folder ON notes(folder);
CREATE INDEX notes_name ON notes(name COLLATE NOCASE);
CREATE VIRTUAL TABLE notes_fts USING fts5(title, summary, tags, aliases, body,
    content='', contentless_delete=1, tokenize="unicode61 remove_diacritics 0");
CREATE TABLE links(src TEXT NOT NULL, dst TEXT NOT NULL, PRIMARY KEY(src, dst)) WITHOUT ROWID;
CREATE INDEX links_dst ON links(dst);
CREATE TABLE written(path TEXT PRIMARY KEY, hash TEXT NOT NULL) WITHOUT ROWID;
"#;

/// How much a word counts in the title, summary, tags, aliases and body.
pub(crate) const WEIGHTS: &str = "bm25(notes_fts, 6.0, 3.0, 4.0, 5.0, 1.0)";

const BATCH: usize = 100;
const MAX_DEPTH: usize = 40;

/// What a look at the folder has changed in the index.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Changes {
    pub read: usize,
    pub removed: usize,
}

pub(crate) struct Index {
    vault: PathBuf,
    subtree: String,
    max_bytes: u64,
    /// Two connections, so that questions never wait for the indexer.
    writer: Mutex<Connection>,
    reader: Mutex<Connection>,
}

struct Found {
    path: String,
    mtime: i64,
    size: i64,
}

pub(crate) fn failed(e: rusqlite::Error) -> CrafterError {
    CrafterError::app("The index of your notes has a problem. Rebuild it in Settings.")
        .with_source(e)
}

fn lock(connection: &Mutex<Connection>) -> MutexGuard<'_, Connection> {
    connection.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Index {
    pub(crate) fn open(file: &Path, vault: &Path, subtree: &str, max_bytes: u64) -> Result<Self> {
        let source = format!("{}|{subtree}", vault.display());
        let connection = match connect(file, &source) {
            Ok(connection) => connection,
            Err(error) => {
                tracing::warn!(%error, "the index is made anew");
                for end in ["", "-wal", "-shm"] {
                    let mut name = file.as_os_str().to_owned();
                    name.push(end);
                    let _ = fs::remove_file(name);
                }
                connect(file, &source).map_err(failed)?
            }
        };
        let reader = Connection::open(file).map_err(failed)?;
        reader
            .execute_batch("PRAGMA query_only = 1; PRAGMA cache_size = -4000;")
            .map_err(failed)?;
        Ok(Self {
            vault: vault.to_owned(),
            subtree: subtree.to_owned(),
            max_bytes,
            writer: Mutex::new(connection),
            reader: Mutex::new(reader),
        })
    }

    pub(crate) fn read<T>(
        &self,
        ask: impl FnOnce(&Connection) -> rusqlite::Result<T>,
    ) -> Result<T> {
        ask(&lock(&self.reader)).map_err(failed)
    }

    fn change<T>(&self, change: impl FnOnce(&Transaction<'_>) -> rusqlite::Result<T>) -> Result<T> {
        let mut connection = lock(&self.writer);
        let run = |connection: &mut Connection| {
            let transaction = connection.transaction()?;
            let done = change(&transaction)?;
            transaction.commit()?;
            Ok(done)
        };
        run(&mut connection).map_err(failed)
    }

    /// Forgets the notes, but not which of them Crafter wrote.
    pub(crate) fn clear(&self) -> Result<()> {
        self.change(|t| {
            t.execute_batch("DELETE FROM notes; DELETE FROM notes_fts; DELETE FROM links;")
        })
    }

    pub(crate) fn count(&self) -> Result<u32> {
        self.read(|c| c.query_row("SELECT count(*) FROM notes", [], |r| r.get(0)))
    }

    /// The hash of a note when Crafter last wrote it.
    pub(crate) fn written(&self, path: &str) -> Result<Option<String>> {
        self.read(|c| {
            c.prepare_cached("SELECT hash FROM written WHERE path = ?1")?
                .query_row([path], |r| r.get(0))
                .optional()
        })
    }

    pub(crate) fn set_written(&self, path: &str, bytes: &[u8]) -> Result<()> {
        self.change(|t| {
            t.prepare_cached("INSERT OR REPLACE INTO written VALUES (?1, ?2)")?
                .execute([path, &hash(bytes)])
                .map(drop)
        })
    }

    /// Compares names, sizes and times, and reads only the notes that changed.
    pub(crate) fn reconcile(&self, stop: &AtomicBool) -> Result<Changes> {
        let mut known: HashMap<String, (i64, i64)> = self.read(|c| {
            c.prepare("SELECT path, mtime, size FROM notes")?
                .query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?
                .collect()
        })?;
        let mut found = Vec::new();
        walk(
            &self.vault.join(&self.subtree),
            &self.subtree,
            0,
            &mut found,
        )?;
        // Same size and time: not read again.
        found.retain(|note| known.remove(&note.path) != Some((note.mtime, note.size)));
        let mut changes = Changes::default();
        for batch in found.chunks(BATCH) {
            if stop.load(Ordering::Relaxed) {
                return Ok(changes);
            }
            changes.read += self.take_in(batch)?;
        }
        // What is left was in the index and is not on the disk.
        for path in known.keys() {
            // A note whose size or time changed was taken out of `known` as well.
            self.change(|t| forget(t, path))?;
            changes.removed += 1;
        }
        Ok(changes)
    }

    /// Looks again at single files or folders.
    pub(crate) fn refresh(&self, note: &str) -> Result<bool> {
        let path = self.vault.join(note);
        match fs::metadata(&path) {
            Ok(meta) if meta.is_file() => {
                let found = found(note.to_owned(), &meta);
                let same = self.read(|c| {
                    c.prepare_cached(
                        "SELECT 1 FROM notes WHERE path = ?1 AND mtime = ?2 AND size = ?3",
                    )?
                    .exists(params![found.path, found.mtime, found.size])
                })?;
                Ok(!same && self.take_in(&[found])? > 0)
            }
            Ok(_) => Ok(false),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                self.change(|t| forget(t, note)).map(|removed| removed > 0)
            }
            // Another program holds it. The next look finds it.
            Err(_) => Ok(false),
        }
    }

    fn take_in(&self, batch: &[Found]) -> Result<usize> {
        let read: Vec<_> = batch
            .iter()
            .filter_map(|found| {
                if u64::try_from(found.size).unwrap_or(u64::MAX) > self.max_bytes {
                    return Some((found, String::new(), String::new()));
                }
                let bytes = fs::read(self.vault.join(&found.path)).ok()?;
                let text = String::from_utf8_lossy(&bytes).into_owned();
                Some((found, text, hash(&bytes)))
            })
            .collect();
        self.change(|t| {
            for (found, text, hash) in &read {
                insert(t, found, &Note::parse(text), hash)?;
            }
            Ok(read.len())
        })
    }

    /// The notes and folders directly in `folder`, folders first.
    pub(crate) fn folder(&self, folder: &str) -> Result<Vec<Entry>> {
        self.read(|c| {
            // `0` is the character after `/`.
            let (from, to) = (format!("{folder}/"), format!("{folder}0"));
            let mut below: BTreeMap<String, u32> = BTreeMap::new();
            let mut counts = c.prepare_cached(
                "SELECT folder, count(*) FROM notes WHERE folder > ?1 AND folder < ?2 GROUP BY folder",
            )?;
            let mut rows = counts.query([&from, &to])?;
            while let Some(row) = rows.next()? {
                let path: String = row.get(0)?;
                let rest = &path[from.len()..];
                let name = rest.split_once('/').map_or(rest, |(name, _)| name);
                *below.entry(name.to_owned()).or_default() += row.get::<_, u32>(1)?;
            }
            let folders = below.into_iter().map(|(name, notes)| Entry {
                path: join(folder, &name),
                name,
                kind: String::new(),
                notes,
            });
            let mut entries: Vec<_> = folders.collect();
            let mut notes = c.prepare_cached(
                "SELECT path, name, type FROM notes WHERE folder = ?1 ORDER BY name COLLATE NOCASE",
            )?;
            let notes = notes.query_map([folder], |r| {
                Ok(Entry {
                    path: r.get(0)?,
                    name: r.get(1)?,
                    kind: r.get(2)?,
                    notes: 0,
                })
            })?;
            for note in notes {
                entries.push(note?);
            }
            Ok(entries)
        })
    }

    /// Name, title and summary of the notes in a folder, without its own `_index.md`.
    pub(crate) fn listed(&self, folder: &str) -> Result<Vec<(String, String, String)>> {
        self.read(|c| {
            c.prepare_cached(
                "SELECT name, title, summary FROM notes WHERE folder = ?1 AND name <> '_index.md' ORDER BY name COLLATE NOCASE",
            )?
            .query_map([folder], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect()
        })
    }

    pub(crate) fn search(&self, text: &str, limit: usize) -> Result<Vec<Hit>> {
        let words = words(text);
        let Some((last, first)) = words.split_last() else {
            return Ok(Vec::new());
        };
        // The user may still be typing the last word.
        let all: String = first.iter().map(|word| format!("\"{word}\" ")).collect();
        let hits = self.find(&format!("{all}\"{last}\"*"), limit)?;
        if !hits.is_empty() || first.is_empty() {
            return Ok(hits);
        }
        let any: Vec<_> = words.iter().map(|word| format!("\"{word}\"")).collect();
        self.find(&any.join(" OR "), limit)
    }

    fn find(&self, query: &str, limit: usize) -> Result<Vec<Hit>> {
        let sql = format!(
            "SELECT path, notes.title, notes.summary, type, -{WEIGHTS} FROM notes_fts
             JOIN notes ON notes.id = notes_fts.rowid
             WHERE notes_fts MATCH ?1 AND name <> '_index.md' ORDER BY {WEIGHTS}, path LIMIT ?2"
        );
        self.read(|c| {
            c.prepare_cached(&sql)?
                .query_map(
                    params![query, i64::try_from(limit).unwrap_or(i64::MAX)],
                    hit,
                )?
                .collect()
        })
    }

    /// The path of the note a wikilink means. Like Obsidian, the shortest path wins.
    pub(crate) fn resolve(&self, link: &str) -> Result<Option<String>> {
        let link = target(link);
        let name = link.rsplit('/').next().unwrap_or_default();
        let candidates: Vec<String> = self.read(|c| {
            c.prepare_cached(
                "SELECT path FROM notes WHERE name = ?1 COLLATE NOCASE ORDER BY length(path), path",
            )?
            .query_map([format!("{name}.md")], |r| r.get(0))?
            .collect()
        })?;
        let end = format!("/{link}.md").to_lowercase();
        let fits = |path: &String| format!("/{path}").to_lowercase().ends_with(&end);
        Ok(candidates.into_iter().find(fits))
    }

    #[cfg(test)]
    pub(crate) fn dump(&self) -> Vec<String> {
        let rows = |sql: &str| -> Vec<String> {
            self.read(|c| {
                let mut statement = c.prepare(sql)?;
                let columns = statement.column_count();
                statement
                    .query_map([], |r| {
                        let cells = (0..columns).map(|i| r.get_ref(i).map(|v| format!("{v:?}")));
                        cells
                            .collect::<rusqlite::Result<Vec<_>>>()
                            .map(|c| c.join("|"))
                    })?
                    .collect()
            })
            .unwrap()
        };
        let mut all = rows(
            "SELECT path, folder, name, type, title, summary, tags, project, status, seen, updated, mtime, size, hash FROM notes ORDER BY path",
        );
        all.extend(rows("SELECT src, dst FROM links ORDER BY src, dst"));
        all.extend(rows(
            "SELECT count(*) FROM notes_fts WHERE notes_fts MATCH 'the OR note'",
        ));
        all
    }
}

fn connect(file: &Path, source: &str) -> rusqlite::Result<Connection> {
    let connection = Connection::open(file)?;
    connection.busy_timeout(Duration::from_secs(5))?;
    connection.execute_batch(
        "PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA cache_size = -4000;",
    )?;
    let version: i64 = connection.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version == 0 {
        connection.execute_batch(TABLES)?;
        connection.pragma_update(None, "user_version", VERSION)?;
        connection.execute("INSERT INTO about VALUES ('source', ?1)", [source])?;
    } else if version != VERSION {
        return Err(rusqlite::Error::InvalidQuery);
    }
    let from: String =
        connection.query_row("SELECT value FROM about WHERE name = 'source'", [], |r| {
            r.get(0)
        })?;
    if from != source {
        // Another vault.
        connection.execute_batch(
            "DELETE FROM notes; DELETE FROM notes_fts; DELETE FROM links; DELETE FROM written;",
        )?;
        connection.execute(
            "UPDATE about SET value = ?1 WHERE name = 'source'",
            [source],
        )?;
    }
    Ok(connection)
}

fn hit(row: &Row<'_>) -> rusqlite::Result<Hit> {
    Ok(Hit {
        path: row.get(0)?,
        title: row.get(1)?,
        summary: row.get(2)?,
        kind: row.get(3)?,
        score: row.get(4)?,
    })
}

/// The words of a text, in small letters and without anything FTS5 could take for an operator.
pub(crate) fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric() && !is_mark(c))
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// Accents and Urdu vowel signs written as characters of their own belong to the word.
fn is_mark(c: char) -> bool {
    matches!(c, '\u{300}'..='\u{36f}' | '\u{610}'..='\u{61a}' | '\u{64b}'..='\u{65f}' | '\u{670}')
}

fn walk(folder: &Path, inside: &str, depth: usize, found: &mut Vec<Found>) -> Result<()> {
    let unreadable = |e: std::io::Error| {
        CrafterError::app(format!("Could not read {}.", folder.display())).with_source(e)
    };
    if depth > MAX_DEPTH {
        return Ok(());
    }
    for entry in fs::read_dir(folder).map_err(unreadable)? {
        let entry = entry.map_err(unreadable)?;
        let name = entry.file_name().to_string_lossy().into_owned();
        // Links may lead out of the vault or in circles.
        let Ok(meta) = entry.metadata() else { continue };
        if name.starts_with('.') || meta.is_symlink() {
            continue;
        }
        let path = join(inside, &name);
        if meta.is_dir() {
            // Trash is not memory.
            if depth > 0 || name != "99-Trash" {
                walk(&entry.path(), &path, depth + 1, found)?;
            }
        } else if is_note(&name) {
            found.push(self::found(path, &meta));
        }
    }
    Ok(())
}

pub(crate) fn is_note(name: &str) -> bool {
    Path::new(name)
        .extension()
        .is_some_and(|end| end.eq_ignore_ascii_case("md"))
}

fn found(path: String, meta: &fs::Metadata) -> Found {
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok());
    Found {
        path,
        mtime: mtime.map_or(0, |t| i64::try_from(t.as_nanos()).unwrap_or(i64::MAX)),
        size: i64::try_from(meta.len()).unwrap_or(i64::MAX),
    }
}

/// Removes a note, or everything in a folder.
fn forget(t: &Transaction<'_>, path: &str) -> rusqlite::Result<usize> {
    let (from, to) = (format!("{path}/"), format!("{path}0"));
    let below = params![path, from, to];
    let which = "path = ?1 OR (path > ?2 AND path < ?3)";
    t.prepare_cached(&format!(
        "DELETE FROM notes_fts WHERE rowid IN (SELECT id FROM notes WHERE {which})"
    ))?
    .execute(below)?;
    t.prepare_cached("DELETE FROM links WHERE src = ?1 OR (src > ?2 AND src < ?3)")?
        .execute(below)?;
    t.prepare_cached(&format!("DELETE FROM notes WHERE {which}"))?
        .execute(below)
}

fn insert(t: &Transaction<'_>, found: &Found, note: &Note, hash: &str) -> rusqlite::Result<()> {
    forget(t, &found.path)?;
    let (folder, name) = found.path.rsplit_once('/').unwrap_or(("", &found.path));
    let stem = name.get(..name.len() - 3).unwrap_or(name);
    let title = match note.text("title") {
        "" => note
            .body
            .lines()
            .find_map(|line| line.strip_prefix("# "))
            .unwrap_or(stem),
        title => title,
    };
    let tags = note.list("tags").join(" ");
    t.prepare_cached(
        "INSERT INTO notes(path, folder, name, type, title, summary, tags, project, status, seen,
         updated, mtime, size, hash) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
    )?
    .execute(params![
        found.path,
        folder,
        name,
        note.text("type"),
        title.trim(),
        note.text("summary"),
        tags,
        note.text("project"),
        note.text("status"),
        note.text("seen").parse::<i64>().unwrap_or_default(),
        note.text("updated"),
        found.mtime,
        found.size,
        hash,
    ])?;
    let id = t.last_insert_rowid();
    t.prepare_cached(
        "INSERT INTO notes_fts(rowid, title, summary, tags, aliases, body) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    )?
    .execute(params![id, title, note.text("summary"), tags, note.list("aliases").join(" "), note.body])?;
    let mut link = t.prepare_cached("INSERT OR IGNORE INTO links VALUES (?1, ?2)")?;
    let named = note.list("links").iter().flat_map(|text| links(text));
    for dst in named.chain(links(&note.body)) {
        link.execute([found.path.as_str(), target(dst)])?;
    }
    Ok(())
}

/// What the wikilinks in a text name.
fn links(text: &str) -> impl Iterator<Item = &str> {
    text.split("[[").skip(1).filter_map(|rest| {
        let (link, _) = rest.split_once("]]")?;
        (!link.is_empty() && !link.contains('\n')).then_some(link)
    })
}

/// A link without its label, heading and ending.
fn target(link: &str) -> &str {
    let end = link.find(['|', '#']).unwrap_or(link.len());
    let link = link[..end].trim();
    link.strip_suffix(".md").unwrap_or(link)
}
