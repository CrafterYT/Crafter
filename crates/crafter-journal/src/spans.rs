//! Turns looks at the screen into spans of time, and keeps them in one file for each day.

use std::fs;
use std::io::{self, Write};
use std::path::PathBuf;

use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp, ZonedDateTime};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Span {
    pub app: String,
    pub start: Timestamp,
    pub end: Timestamp,
}

pub struct Journal {
    folder: PathBuf,
    now: Option<Span>,
    /// A longer silence than this ends a span, such as when the PC slept.
    gap: SignedDuration,
}

impl Journal {
    pub fn new(folder: PathBuf, sample_seconds: u64) -> Self {
        let gap = i64::try_from(sample_seconds).unwrap_or(5) * 3;
        Self {
            folder,
            now: None,
            gap: SignedDuration::from_secs(gap),
        }
    }

    /// One look. `None` while the user is away. Writes only when something ends.
    pub fn look(&mut self, at: &ZonedDateTime, app: Option<String>) -> io::Result<()> {
        let time = at.timestamp();
        if let Some(span) = &mut self.now {
            let day = |time: Timestamp| time.to_zoned_datetime(at.time_zone().clone()).date();
            let goes_on = app.as_ref() == Some(&span.app)
                && time.duration_since(span.end) <= self.gap
                && day(span.start) == at.date();
            if goes_on {
                span.end = time;
                return Ok(());
            }
            if app.is_some()
                && time.duration_since(span.end) <= self.gap
                && day(span.start) == at.date()
            {
                span.end = time;
            }
            self.close(at.time_zone())?;
        }
        self.now = app.map(|app| Span {
            app,
            start: time,
            end: time,
        });
        Ok(())
    }

    /// Writes down what is still open.
    pub fn close(&mut self, zone: &TimeZone) -> io::Result<()> {
        let Some(span) = self.now.take().filter(|span| span.end > span.start) else {
            return Ok(());
        };
        fs::create_dir_all(&self.folder)?;
        let file = self.file(span.start.to_zoned_datetime(zone.clone()).date());
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(file)?;
        file.write_all(format!("{}\n", serde_json::to_string(&span)?).as_bytes())
    }

    fn file(&self, day: Date) -> PathBuf {
        self.folder.join(format!("{day}.jsonl"))
    }

    /// The spans of a day, with the one that goes on.
    pub fn day(&self, day: Date, zone: &TimeZone) -> Vec<Span> {
        let text = fs::read_to_string(self.file(day)).unwrap_or_default();
        let spans = text
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok());
        let open = self
            .now
            .iter()
            .filter(|span| span.start.to_zoned_datetime(zone.clone()).date() == day);
        spans.chain(open.cloned()).collect()
    }

    /// Deletes what is older than `days`.
    pub fn purge(&self, today: Date, days: u32) {
        for file in fs::read_dir(&self.folder).into_iter().flatten().flatten() {
            let name = file.file_name().to_string_lossy().into_owned();
            let day: Option<Date> = name.strip_suffix(".jsonl").and_then(|day| day.parse().ok());
            let is_old = |day: Date| {
                today
                    .since(day)
                    .is_ok_and(|age| i64::from(age.get_days()) > i64::from(days))
            };
            if day.is_some_and(is_old) {
                let _ = fs::remove_file(file.path());
            }
        }
    }
}

/// How long each app was in front, the longest first.
pub fn by_app(spans: &[Span]) -> Vec<(String, SignedDuration)> {
    let mut apps: Vec<(String, SignedDuration)> = Vec::new();
    for span in spans {
        let took = span.end.duration_since(span.start);
        match apps.iter_mut().find(|(app, _)| *app == span.app) {
            Some((_, all)) => *all += took,
            None => apps.push((span.app.clone(), took)),
        }
    }
    apps.sort_by_key(|(_, took)| std::cmp::Reverse(*took));
    apps
}

/// "1 h 05 m" or "12 m".
pub fn length(took: SignedDuration) -> String {
    let minutes = took.as_mins();
    match minutes / 60 {
        0 => format!("{minutes} m"),
        hours => format!("{hours} h {:02} m", minutes % 60),
    }
}

#[cfg(test)]
mod tests {
    use jiff::ToSpan;

    use super::*;
    use crate::app_name;

    #[test]
    fn looks_become_spans_and_nothing_else_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let mut journal = Journal::new(dir.path().join("activity"), 5);
        let start: ZonedDateTime = "2026-12-24T23:50:00[Asia/Karachi]".parse().unwrap();
        let zone = start.time_zone().clone();
        let looks = |second: i64| match second {
            0..120 => Some("devenv.exe"),
            120..180 => None,
            180..300 => Some("KeePassXC.exe"),
            // The PC sleeps from 300 to 540, then it is midnight at 600.
            540..900 => Some("devenv.exe"),
            _ => None,
        };
        for second in (0..1000)
            .step_by(5)
            .filter(|second| !(300..540).contains(second))
        {
            let at = start.checked_add(second.seconds()).unwrap();
            let app = looks(second).map(|program| app_name(program, &[]));
            journal.look(&at, app).unwrap();
        }
        let day = start.date();
        let first = by_app(&journal.day(day, &zone));
        let told: Vec<_> = first
            .iter()
            .map(|(app, took)| (app.as_str(), took.as_secs()))
            .collect();
        assert_eq!(told, [("Visual Studio", 170), ("Private app", 115)]);
        let next = by_app(&journal.day(day.tomorrow().unwrap(), &zone));
        assert_eq!(next[0].1.as_secs(), 295);
        let text = fs::read_to_string(dir.path().join("activity/2026-12-24.jsonl")).unwrap();
        assert!(!text.to_lowercase().contains("keepass"));
        assert!(text.lines().count() <= 4);
        journal.purge(day.checked_add(40.days()).unwrap(), 30);
        assert!(journal.day(day, &zone).is_empty());
    }

    #[test]
    fn names_are_known_or_tidied() {
        let own = ["MyBank.exe".to_owned()];
        assert_eq!(app_name(r"C:\x\Code.exe", &own), "VS Code");
        assert_eq!(app_name("mybank.exe", &own), "Private app");
        assert_eq!(app_name("blender.exe", &own), "Blender");
        assert_eq!(length(SignedDuration::from_mins(65)), "1 h 05 m");
    }
}
