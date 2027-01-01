//! Reads and writes the small TOML files here without losing the user's comments.

use std::path::{Path, PathBuf};

use crafter_config::{read_document, write_document};
use crafter_core::{CrafterError, Result};
use toml_edit::DocumentMut;

/// One file. If it was unreadable at the start it is never written, so that a typing
/// mistake cannot cost the user the rest of it.
pub(crate) struct File {
    path: PathBuf,
    pub(crate) document: DocumentMut,
    broken: bool,
}

impl File {
    /// Reads the file and lets `parse` take what it needs. Returns what was wrong, if anything.
    pub(crate) fn open<T: Default>(
        path: PathBuf,
        parse: impl FnOnce(&DocumentMut) -> Result<T>,
    ) -> (Self, T, Option<CrafterError>) {
        let parsed = read_document(&path).and_then(|document| {
            let value = parse(&document).map_err(|e| describe(&path, &e))?;
            Ok((document, value))
        });
        let (document, value, problem) = match parsed {
            Ok((document, value)) => (document, value, None),
            Err(error) => (DocumentMut::new(), T::default(), Some(error)),
        };
        let broken = problem.is_some();
        let file = Self {
            path,
            document,
            broken,
        };
        (file, value, problem)
    }

    /// Changes the file, or leaves both the file and the document as they were.
    pub(crate) fn change(&mut self, change: impl FnOnce(&mut DocumentMut)) -> Result<()> {
        if self.broken {
            return Err(CrafterError::app(format!(
                "Repair {} first, then start Crafter again.",
                self.path.display()
            )));
        }
        let mut document = self.document.clone();
        change(&mut document);
        write_document(&self.path, &document)?;
        self.document = document;
        Ok(())
    }
}

fn describe(path: &Path, error: &CrafterError) -> CrafterError {
    CrafterError::app(format!("{} is not valid: {error}", path.display()))
}
