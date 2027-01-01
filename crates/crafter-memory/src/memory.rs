//! The vault as the rest of Crafter sees it.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use crafter_core::bus::EventBus;
use crafter_core::event::Event;
use crafter_core::redact::Redactor;
use crafter_core::vault::{Answer, NoteView, VaultStatus};
use crafter_core::{CrafterError, Result};
use jiff::{Timestamp, ZonedDateTime};

use crate::index::{Changes, Index};
use crate::notes::Note;
use crate::preflight::{self, Brief, Request};
use crate::vault::{self, LAYOUT, RULES, join};
use crate::writer::{self, Listed, Saved};

const MAX_RESULTS: usize = 50;

pub struct Options {
    pub vault: PathBuf,
    /// The one folder inside the vault that Crafter owns.
    pub subtree: String,
    /// Which vault this is. Empty: none yet.
    pub id: String,
    /// `index.db`.
    pub index: PathBuf,
    pub max_file_bytes: u64,
}

pub struct Memory {
    options: Options,
    index: Index,
    bus: Arc<EventBus>,
    redactor: Redactor,
    /// Notes are written one after the other.
    writing: Mutex<()>,
    indexing: AtomicBool,
}

/// The local time with its offset, as notes have it.
pub(crate) fn now() -> String {
    ZonedDateTime::now()
        .strftime("%Y-%m-%dT%H:%M:%S%:z")
        .to_string()
}

impl Memory {
    /// Creates what is missing in Crafter's folder and returns the id of the vault with it.
    pub fn connect(options: Options, adopt: bool, bus: Arc<EventBus>) -> Result<(Self, String)> {
        let id = vault::claim(&options.vault, &options.subtree, &options.id, adopt)?;
        let memory = Self::open(
            Options {
                id: id.clone(),
                ..options
            },
            bus,
        )?;
        // First, so that the lists in the folders name what is already there.
        memory.index.reconcile(&AtomicBool::new(false))?;
        memory.scaffold()?;
        Ok((memory, id))
    }

    /// Fails if the folder is missing or not marked as Crafter's own.
    pub fn open(options: Options, bus: Arc<EventBus>) -> Result<Self> {
        vault::open(&options.vault, &options.subtree, &options.id)?;
        if let Some(folder) = options.index.parent() {
            std::fs::create_dir_all(folder).map_err(|e| {
                CrafterError::app(format!("Could not create {}.", folder.display())).with_source(e)
            })?;
        }
        let index = Index::open(
            &options.index,
            &options.vault,
            &options.subtree,
            options.max_file_bytes,
        )?;
        Ok(Self {
            options,
            index,
            bus,
            redactor: Redactor::default(),
            writing: Mutex::new(()),
            indexing: AtomicBool::new(false),
        })
    }

    pub fn vault(&self) -> &Path {
        &self.options.vault
    }

    /// A path inside Crafter's own folder.
    pub fn path(&self, inside: &str) -> String {
        join(&self.options.subtree, inside)
    }

    pub fn status(&self) -> VaultStatus {
        VaultStatus {
            path: self.options.vault.display().to_string(),
            subtree: self.options.subtree.clone(),
            notes: self.index.count().unwrap_or_default(),
            indexing: self.indexing.load(Ordering::Relaxed),
            problem: None,
        }
    }

    fn publish_status(&self) {
        self.bus.publish(None, Event::VaultStatus(self.status()));
    }

    /// Brings the index up to date with the folder.
    pub fn reconcile(&self, stop: &AtomicBool) -> Result<Changes> {
        self.indexing.store(true, Ordering::Relaxed);
        self.publish_status();
        let start = Instant::now();
        let changes = self.index.reconcile(stop);
        self.indexing.store(false, Ordering::Relaxed);
        self.publish_status();
        if let Ok(changes) = &changes {
            tracing::info!(?changes, took = ?start.elapsed(), "notes compared with the index");
        }
        changes
    }

    pub fn rebuild(&self, stop: &AtomicBool) -> Result<Changes> {
        self.index.clear()?;
        self.reconcile(stop)
    }

    /// Looks again at files that may have changed.
    pub(crate) fn refresh<'a>(&self, notes: impl Iterator<Item = &'a str>) -> Result<()> {
        let mut changed = false;
        for note in notes {
            changed |= self.index.refresh(note)?;
        }
        if changed {
            self.publish_status();
        }
        Ok(())
    }

    /// Writes a new note, or changes one that nobody else has changed since.
    pub fn save(&self, path: &str, note: &Note) -> Result<Saved> {
        let _turn = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
        let mut note = note.clone();
        for (_, value) in &mut note.fields {
            let texts = match value {
                crate::Field::Text(text) => std::slice::from_mut(text),
                crate::Field::List(list) => list,
            };
            for text in texts {
                *text = self.redactor.redact(text).into_owned();
            }
        }
        note.body = self.redactor.redact(&note.body).into_owned();
        let text = note.render();
        for n in 0.. {
            let target = match n {
                0 => path.to_owned(),
                n => writer::proposal(path, n),
            };
            let old = writer::read(&self.locate(&target)?)?;
            if old.as_deref() == Some(text.as_bytes()) {
                return Ok(match n {
                    0 => Saved::Unchanged,
                    _ => Saved::Proposed(target),
                });
            }
            let ours = match &old {
                Some(old) => self.index.written(&target)? == Some(writer::hash(old)),
                None => true,
            };
            if ours {
                self.put(&target, &text)?;
                self.list_in_folders(&target)?;
                return Ok(match n {
                    0 => Saved::Written,
                    _ => Saved::Proposed(target),
                });
            }
        }
        Ok(Saved::Unchanged)
    }

    /// Adds text to the end of a log. `new` makes the note when it does not exist yet.
    pub fn append(&self, path: &str, new: impl FnOnce() -> Note, text: &str) -> Result<()> {
        if !self.locate(path)?.exists() {
            self.save(path, &new())?;
        }
        let _turn = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
        let file = self.locate(path)?;
        let old = writer::read(&file)?.unwrap_or_default();
        let ours = self.index.written(path)? == Some(writer::hash(&old));
        writer::append(&file, &self.redactor.redact(text)).map_err(|e| unsaved(path, e))?;
        // A line of Crafter's own does not make it a note of the user.
        if ours && let Some(new) = writer::read(&file)? {
            self.index.set_written(path, &new)?;
        }
        self.wrote(path)
    }

    fn locate(&self, note: &str) -> Result<PathBuf> {
        writer::locate(&self.options.vault, &self.options.subtree, note)
    }

    fn put(&self, path: &str, text: &str) -> Result<()> {
        // The marker may be gone since the start, for example with another drive.
        vault::open(&self.options.vault, &self.options.subtree, &self.options.id)?;
        let file = self.locate(path)?;
        if let Some(folder) = file.parent() {
            std::fs::create_dir_all(folder).map_err(|e| unsaved(path, e))?;
        }
        // Before the note: if Crafter ends in between, the hash fits nothing and the note
        // counts as edited, which is safe.
        self.index.set_written(path, text.as_bytes())?;
        writer::replace(&file, text).map_err(|e| unsaved(path, e))?;
        self.wrote(path)
    }

    fn wrote(&self, path: &str) -> Result<()> {
        self.index.refresh(path)?;
        self.bus.publish(
            None,
            Event::VaultWrite {
                path: path.to_owned(),
                note: None,
            },
        );
        Ok(())
    }

    /// Brings the lists in `_index.md` up to date, from the folder of `note` upwards.
    fn list_in_folders(&self, note: &str) -> Result<()> {
        let mut folder = parent(note);
        if note.ends_with("/_index.md") {
            folder = folder.and_then(parent);
        }
        while let Some(current) = folder {
            let created = self.list_folder(current)?;
            if !created {
                break;
            }
            folder = parent(current);
        }
        Ok(())
    }

    /// Returns whether the `_index.md` is new, so that the folder above must name it.
    fn list_folder(&self, folder: &str) -> Result<bool> {
        let path = join(folder, "_index.md");
        let mut items = Vec::new();
        for entry in self.index.folder(folder)? {
            if entry.kind.is_empty() && !entry.name.ends_with(".md") {
                let title = self.title(&format!("{}/_index.md", entry.path), &entry.name)?;
                items.push(Listed {
                    name: entry.name,
                    title: title.0,
                    summary: title.1,
                    is_folder: true,
                });
            }
        }
        let notes = self.index.listed(folder)?.into_iter();
        items.extend(notes.map(|(name, title, summary)| Listed {
            name,
            title,
            summary,
            is_folder: false,
        }));
        let list = writer::list(folder, &items);
        let file = self.locate(&path)?;
        let old = writer::read(&file)?.map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
        let created = old.is_none();
        let base = match &old {
            Some(old) => old.clone(),
            None => self.new_index(folder).render(),
        };
        let text = writer::with_list(&base, &list);
        if old.as_ref() != Some(&text) {
            self.put(&path, &text)?;
        }
        Ok(created)
    }

    fn title(&self, path: &str, name: &str) -> Result<(String, String)> {
        let found = self.index.read(|c| {
            c.prepare_cached("SELECT title, summary FROM notes WHERE path = ?1")?
                .query_map([path], |r| Ok((r.get(0)?, r.get(1)?)))?
                .next()
                .transpose()
        })?;
        Ok(found.unwrap_or_else(|| (name.to_owned(), String::new())))
    }

    fn new_index(&self, folder: &str) -> Note {
        let known = LAYOUT.iter().find(|(path, ..)| self.path(path) == folder);
        let name = folder.rsplit('/').next().unwrap_or(folder);
        let (title, summary) = known.map_or((name, ""), |&(_, title, summary)| (title, summary));
        let time = now();
        Note::new("index", title, summary)
            .with("created", &time)
            .with("updated", &time)
            .with_body(format!("# {title}\n\n{summary}\n\n"))
    }

    fn scaffold(&self) -> Result<()> {
        // From the inside out, so that each list finds the folders below it.
        for (path, ..) in LAYOUT.iter().rev() {
            let folder = self.path(path);
            // Trash is not in the index, so its note is only made once.
            let _turn = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
            if *path != "99-Trash" || !self.locate(&join(&folder, "_index.md"))?.exists() {
                self.list_folder(&folder)?;
            }
        }
        for (name, title, summary, body) in RULES {
            let path = self.path(&format!("00-System/Rules/{name}.md"));
            if self.locate(&path)?.exists() {
                continue;
            }
            let time = now();
            let note = Note::new("system", title, summary)
                .with("created", &time)
                .with("updated", &time)
                .with("status", "active")
                .with_body(format!("# {title}\n\n{body}"));
            self.save(&path, &note)?;
        }
        Ok(())
    }

    pub fn folder(&self, folder: &str) -> Result<Answer> {
        self.index.folder(folder).map(Answer::Folder)
    }

    pub fn search(&self, text: &str) -> Result<Answer> {
        let start = Instant::now();
        let hits = self.index.search(text, MAX_RESULTS)?;
        Ok(Answer::Search {
            hits,
            took: start.elapsed(),
        })
    }

    pub fn preflight(&self, request: &Request<'_>) -> Result<Brief> {
        preflight::preflight(&self.index, request, Timestamp::now())
    }

    pub fn read(&self, path: &str) -> Result<Note> {
        let file = self.locate(path)?;
        let missing = || CrafterError::app(format!("There is no note {path}."));
        let size = std::fs::metadata(&file).map_err(|_| missing())?.len();
        if size > self.options.max_file_bytes {
            return Err(CrafterError::app(format!("{path} is too large to show.")));
        }
        let bytes = writer::read(&file)?.ok_or_else(missing)?;
        Ok(Note::parse(&String::from_utf8_lossy(&bytes)))
    }

    /// Opens a note by its path or by the name in a wikilink.
    pub fn view(&self, name: &str) -> Result<NoteView> {
        let path = match name {
            path if path.ends_with(".md") && self.locate(path).is_ok_and(|p| p.is_file()) => {
                path.to_owned()
            }
            link => self
                .index
                .resolve(link)?
                .ok_or_else(|| CrafterError::app(format!("There is no note \"{link}\".")))?,
        };
        let note = self.read(&path)?;
        let stem = path.rsplit('/').next().unwrap_or(&path);
        let proposal = writer::proposal(&path, 1);
        let waiting = !writer::is_proposal(&path) && self.locate(&proposal)?.is_file();
        Ok(NoteView {
            title: match note.text("title") {
                "" => stem.trim_end_matches(".md").to_owned(),
                title => title.to_owned(),
            },
            kind: note.text("type").to_owned(),
            status: note.text("status").to_owned(),
            summary: note.text("summary").to_owned(),
            tags: note.list("tags").to_vec(),
            proposal: waiting.then_some(proposal),
            body: note.body,
            path,
        })
    }

    #[cfg(test)]
    pub(crate) fn index(&self) -> &Index {
        &self.index
    }
}

fn parent(path: &str) -> Option<&str> {
    path.rsplit_once('/').map(|(folder, _)| folder)
}

fn unsaved(path: &str, e: std::io::Error) -> CrafterError {
    CrafterError::app(format!("{path} was not saved.")).with_source(e)
}
