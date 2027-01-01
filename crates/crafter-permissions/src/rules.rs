//! `permissions.json`: strict to read, written in one step, with the last five versions kept.

use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use crafter_core::zones::{Policy, Remembered, Rule};
use crafter_core::{CrafterError, Result};
use serde::{Deserialize, Serialize};

use crate::engine::{Book, strictness};
use crate::places::Place;

const VERSION: u32 = 1;
const KEPT: u32 = 5;
pub(crate) const MAX_REMEMBERED: usize = 50;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Document {
    version: u32,
    pub(crate) rules: Vec<Rule>,
    #[serde(default)]
    pub(crate) policy: Policy,
    #[serde(default)]
    pub(crate) remembered: Vec<Remembered>,
}

impl Document {
    pub(crate) fn new(rules: Vec<Rule>, policy: Policy, remembered: Vec<Remembered>) -> Self {
        Self {
            version: VERSION,
            rules,
            policy,
            remembered,
        }
    }

    fn parse(text: &[u8]) -> std::result::Result<Self, String> {
        let document: Self = serde_json::from_slice(text).map_err(|e| e.to_string())?;
        if document.version != VERSION {
            return Err(format!("version {} is not known", document.version));
        }
        let mut places = Vec::new();
        for rule in &document.rules {
            let place = Place::read(&rule.path, None).map_err(|e| format!("{}: {e}", rule.path))?;
            if places.contains(&place) {
                return Err(format!("{} has two rules", rule.path));
            }
            places.push(place);
        }
        if document.remembered.len() > MAX_REMEMBERED {
            return Err("too many remembered decisions".into());
        }
        for known in &document.remembered {
            if !known.op.can_be_remembered() {
                return Err(format!("\"{}\" cannot be remembered", known.op.id()));
            }
            Place::read(&known.path, None).map_err(|e| format!("{}: {e}", known.path))?;
        }
        Ok(document)
    }
}

/// The places in which the new rules allow more than the old ones. `None` if one of the two
/// files cannot be read.
pub fn looser(old: &[u8], new: &[u8]) -> Option<Vec<String>> {
    let read = |text: &[u8]| {
        let document = match text.is_empty() {
            true => Document::new(Vec::new(), Policy::default(), Vec::new()),
            false => Document::parse(text).ok()?,
        };
        let mut book = Book::default();
        book.fill(document.clone());
        Some((document, book))
    };
    let ((old, before), (new, after)) = (read(old)?, read(new)?);
    let mut found = Vec::new();
    for rule in old.rules.iter().chain(&new.rules) {
        let place = Place::read(&rule.path, None).ok()?;
        let more = strictness(after.zone(&place).0) < strictness(before.zone(&place).0);
        if more && !found.contains(&rule.path) {
            found.push(rule.path.clone());
        }
    }
    // More freedom in the same zones counts too.
    if new.policy != old.policy {
        found.push("The rules inside yellow and green zones".into());
    }
    if new
        .remembered
        .iter()
        .any(|one| !old.remembered.contains(one))
    {
        found.push("Decisions that were remembered".into());
    }
    Some(found)
}

pub(crate) struct Store {
    path: PathBuf,
}

impl Store {
    pub(crate) fn new(path: PathBuf) -> Self {
        Self { path }
    }

    fn old(&self, n: u32) -> PathBuf {
        self.path.with_extension(format!("{n}.json"))
    }

    /// No file means no rules, so everything is locked.
    pub(crate) fn load(&self) -> std::result::Result<Document, String> {
        match fs::read(&self.path) {
            Ok(text) => Document::parse(&text),
            Err(e) if e.kind() == ErrorKind::NotFound => {
                Ok(Document::new(Vec::new(), Policy::default(), Vec::new()))
            }
            Err(e) => Err(e.to_string()),
        }
    }

    /// `keep` puts the version before this one with the old ones.
    pub(crate) fn save(&self, document: &Document, keep: bool) -> Result<()> {
        let failed = |e: std::io::Error| {
            CrafterError::app("The permission rules were not saved.").with_source(e)
        };
        if let Some(folder) = self.path.parent() {
            fs::create_dir_all(folder).map_err(failed)?;
        }
        if keep && self.path.is_file() && self.load().is_ok() {
            for n in (1..KEPT).rev() {
                let _ = fs::rename(self.old(n), self.old(n + 1));
            }
            fs::copy(&self.path, self.old(1)).map_err(failed)?;
        }
        let text = serde_json::to_vec_pretty(document).map_err(|e| {
            CrafterError::app("The permission rules were not saved.").with_source(e)
        })?;
        replace(&self.path, &text).map_err(failed)
    }

    /// Puts the broken file aside. The newest old version that can be read takes its place.
    pub(crate) fn repair(&self) -> Result<Document> {
        let aside = self.path.with_extension("broken.json");
        if self.path.exists() {
            fs::rename(&self.path, aside).map_err(|e| {
                CrafterError::app("The broken file cannot be moved.").with_source(e)
            })?;
        }
        for n in 1..=KEPT {
            let old = fs::read(self.old(n)).ok();
            if let Some(Ok(document)) = old.map(|text| Document::parse(&text)) {
                self.save(&document, false)?;
                return Ok(document);
            }
        }
        self.load().map_err(CrafterError::app)
    }
}

/// Writes beside the target, flushes, then replaces it in one step.
pub(crate) fn replace(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let temporary = path.with_added_extension("tmp");
    let written = fs::File::create(&temporary).and_then(|mut file| {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, path)
    });
    if written.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    written
}
