//! JSON-lines logs that rotate by day and size, with secrets removed on the way to disk.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use crafter_config::{LogLevel, Logs};
use crafter_core::redact::Redactor;
use crafter_core::{CrafterError, Result};
use jiff::ZonedDateTime;
use jiff::civil::Date;
use tracing::level_filters::LevelFilter;
use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::Layer;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

/// Starts logging for the whole process. Keep the guard: dropping it writes what is left.
pub fn init(folder: &Path, logs: &Logs) -> Result<WorkerGuard> {
    let writer = RotatingLog::open(folder, logs.max_file_mb * 1024 * 1024, logs.max_files)
        .map_err(|e| {
            CrafterError::app(format!("Could not write logs in {}.", folder.display()))
                .with_source(e)
        })?;
    let (writer, guard) = tracing_appender::non_blocking(writer);
    let level = level_filter(logs.level);
    let file = tracing_subscriber::fmt::layer()
        .json()
        .with_writer(writer)
        .with_filter(level);
    // Readable output for developers. A release build has no console.
    let console = cfg!(debug_assertions).then(|| {
        tracing_subscriber::fmt::layer()
            .compact()
            .with_writer(io::stderr)
            .with_filter(level)
    });
    tracing_subscriber::registry()
        .with(file)
        .with(console)
        .try_init()
        .map_err(|e| CrafterError::app("Logging was already started.").with_source(e))?;
    Ok(guard)
}

fn level_filter(level: LogLevel) -> LevelFilter {
    match level {
        LogLevel::Error => LevelFilter::ERROR,
        LogLevel::Warn => LevelFilter::WARN,
        LogLevel::Info => LevelFilter::INFO,
        LogLevel::Debug => LevelFilter::DEBUG,
        LogLevel::Trace => LevelFilter::TRACE,
    }
}

/// `crafter-2026-12-25.0.jsonl`, then `.1`, `.2` … on the same day.
struct RotatingLog {
    folder: PathBuf,
    max_bytes: u64,
    max_files: usize,
    redactor: Redactor,
    day: Date,
    part: u32,
    file: File,
    written: u64,
}

impl RotatingLog {
    fn open(folder: &Path, max_bytes: u64, max_files: usize) -> io::Result<Self> {
        fs::create_dir_all(folder)?;
        let day = ZonedDateTime::now().date();
        let part = log_files(folder)?
            .iter()
            .filter(|(d, _, _)| *d == day)
            .map(|(_, part, _)| *part)
            .max()
            .unwrap_or(0);
        let file = append(folder, day, part)?;
        let written = file.metadata()?.len();
        let log = Self {
            folder: folder.to_owned(),
            max_bytes,
            max_files,
            redactor: Redactor::default(),
            day,
            part,
            file,
            written,
        };
        log.delete_old()?;
        Ok(log)
    }

    fn rotate_if_needed(&mut self, incoming: u64, today: Date) -> io::Result<()> {
        if today != self.day {
            (self.day, self.part) = (today, 0);
        } else if self.written > 0 && self.written + incoming > self.max_bytes {
            self.part += 1;
        } else {
            return Ok(());
        }
        self.file = append(&self.folder, self.day, self.part)?;
        self.written = self.file.metadata()?.len();
        self.delete_old()
    }

    fn delete_old(&self) -> io::Result<()> {
        let mut files = log_files(&self.folder)?;
        files.sort();
        let excess = files.len().saturating_sub(self.max_files);
        for (_, _, path) in &files[..excess] {
            fs::remove_file(path)?;
        }
        Ok(())
    }
}

/// `tracing` hands over one whole event per call, so a secret is never split.
impl Write for RotatingLog {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let text = String::from_utf8_lossy(buf);
        let clean = self.redactor.redact(&text);
        self.rotate_if_needed(clean.len() as u64, ZonedDateTime::now().date())?;
        self.file.write_all(clean.as_bytes())?;
        self.written += clean.len() as u64;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

fn append(folder: &Path, day: Date, part: u32) -> io::Result<File> {
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(folder.join(format!("crafter-{day}.{part}.jsonl")))
}

/// Crafter's own log files. Anything else in the folder is left alone.
fn log_files(folder: &Path) -> io::Result<Vec<(Date, u32, PathBuf)>> {
    let mut found = Vec::new();
    for entry in fs::read_dir(folder)? {
        let path = entry?.path();
        let parsed = path.file_name().and_then(|n| n.to_str()).and_then(|name| {
            let (day, part) = name
                .strip_prefix("crafter-")?
                .strip_suffix(".jsonl")?
                .split_once('.')?;
            Some((day.parse().ok()?, part.parse().ok()?))
        });
        if let Some((day, part)) = parsed {
            found.push((day, part, path));
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(folder: &Path) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(folder)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn rotates_by_size_and_keeps_only_the_newest_files() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("notes.txt"), "mine").unwrap();
        let mut log = RotatingLog::open(dir.path(), 100, 3).unwrap();
        for _ in 0..10 {
            log.write_all(&[b'a'; 60]).unwrap();
        }
        let day = log.day;
        assert_eq!(
            names(dir.path()),
            [
                format!("crafter-{day}.7.jsonl"),
                format!("crafter-{day}.8.jsonl"),
                format!("crafter-{day}.9.jsonl"),
                "notes.txt".to_owned()
            ]
        );
    }

    #[test]
    fn a_new_day_starts_a_new_file_and_a_restart_continues_the_last_one() {
        let dir = tempfile::tempdir().unwrap();
        let mut log = RotatingLog::open(dir.path(), 100, 5).unwrap();
        log.write_all(&[b'a'; 60]).unwrap();
        log.write_all(&[b'a'; 60]).unwrap();
        drop(log);
        let mut log = RotatingLog::open(dir.path(), 100, 5).unwrap();
        assert_eq!((log.part, log.written), (1, 60));
        let tomorrow = log.day.tomorrow().unwrap();
        log.rotate_if_needed(1, tomorrow).unwrap();
        assert_eq!((log.day, log.part, log.written), (tomorrow, 0, 0));
    }

    #[test]
    fn secrets_never_reach_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let mut log = RotatingLog::open(dir.path(), 1000, 5).unwrap();
        log.write_all(br#"{"message":"using password=hunter22 now"}"#)
            .unwrap();
        let text = fs::read_to_string(dir.path().join(&names(dir.path())[0])).unwrap();
        assert_eq!(text, r#"{"message":"using password=[redacted] now"}"#);
    }
}
