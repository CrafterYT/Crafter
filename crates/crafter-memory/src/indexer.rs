//! Keeps the index up to date while Crafter runs, on one thread of its own.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;

use crafter_core::{CrafterError, Result};
use notify::{RecommendedWatcher, RecursiveMode, Watcher};

use crate::index::is_note;
use crate::memory::Memory;

/// Editors write a file in several steps. This waits for the last one.
const SETTLE: Duration = Duration::from_millis(500);
/// Above this many changes at once, comparing the whole folder is cheaper.
const MANY: usize = 200;

enum Message {
    Changed(Vec<PathBuf>),
    /// Something changed, but Windows cannot say what.
    Unknown,
    Rebuild,
}

pub struct Indexer {
    messages: Option<mpsc::Sender<Message>>,
    watcher: Option<RecommendedWatcher>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Indexer {
    /// Compares the folder with the index first, and again every `every`, because no
    /// watcher sees every change on synchronised folders.
    pub fn start(memory: Arc<Memory>, every: Duration) -> Result<Self> {
        let failed = || CrafterError::app("Crafter cannot watch your notes for changes.");
        let (messages, receiver) = mpsc::channel();
        let changes = messages.clone();
        let notice = move |event: notify::Result<notify::Event>| {
            let _ = changes.send(match event {
                Ok(event) if event.need_rescan() => Message::Unknown,
                Ok(event) if event.kind.is_access() => return,
                Ok(event) => Message::Changed(event.paths),
                Err(_) => Message::Unknown,
            });
        };
        let mut watcher =
            notify::recommended_watcher(notice).map_err(|e| failed().with_source(e))?;
        let folder = memory.vault().join(memory.path(""));
        watcher
            .watch(&folder, RecursiveMode::Recursive)
            .map_err(|e| failed().with_source(e))?;
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let thread = std::thread::Builder::new()
            .name("crafter-indexer".into())
            .spawn(move || run(&memory, &receiver, every, &stopped))
            .map_err(|e| failed().with_source(e))?;
        Ok(Self {
            messages: Some(messages),
            watcher: Some(watcher),
            stop,
            thread: Some(thread),
        })
    }

    pub fn rebuild(&self) {
        if let Some(messages) = &self.messages {
            let _ = messages.send(Message::Rebuild);
        }
    }
}

impl Drop for Indexer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.watcher = None;
        self.messages = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn run(memory: &Memory, messages: &mpsc::Receiver<Message>, every: Duration, stop: &AtomicBool) {
    report(memory.reconcile(stop).map(drop));
    while !stop.load(Ordering::Relaxed) {
        let mut next = match messages.recv_timeout(every) {
            Ok(message) => Some(message),
            Err(mpsc::RecvTimeoutError::Timeout) => Some(Message::Unknown),
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        };
        let (mut paths, mut all, mut rebuild) = (BTreeSet::new(), false, false);
        while let Some(message) = next {
            match message {
                Message::Changed(changed) => {
                    paths.extend(changed.iter().filter_map(|path| inside(memory, path)));
                }
                Message::Unknown => all = true,
                Message::Rebuild => rebuild = true,
            }
            next = messages.recv_timeout(SETTLE).ok();
            if stop.load(Ordering::Relaxed) {
                return;
            }
        }
        // A new or renamed folder reports only itself, not the notes in it.
        let folder = |path: &String| memory.vault().join(path).is_dir();
        report(if rebuild {
            memory.rebuild(stop).map(drop)
        } else if all || paths.len() > MANY || paths.iter().any(folder) {
            memory.reconcile(stop).map(drop)
        } else {
            memory.refresh(paths.iter().map(String::as_str))
        });
    }
}

fn report(done: Result<()>) {
    if let Err(error) = done {
        tracing::warn!(%error, source = ?error.source, "notes not indexed");
    }
}

/// The path inside the vault, if it can matter to the index.
fn inside(memory: &Memory, path: &Path) -> Option<String> {
    let inside = path.strip_prefix(memory.vault()).ok()?;
    let parts: Vec<_> = inside.iter().map(|part| part.to_string_lossy()).collect();
    let name = parts.last()?;
    // Crafter's own temporary files, and folders of Obsidian and Git.
    if parts.iter().any(|part| part.starts_with('.')) || parts.get(1)? == "99-Trash" {
        return None;
    }
    // Without a dot it may be a folder, also one that is gone.
    (is_note(name) || !name.contains('.') || path.is_dir()).then(|| parts.join("/"))
}
