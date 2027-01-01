//! One question and its answer, as the conversation note keeps it (build spec, section 7.5).

use std::fmt::Write;

use jiff::Timestamp;
use jiff::tz::TimeZone;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exchange {
    pub at: Timestamp,
    pub user: String,
    pub reply: String,
    /// What Herald suggested, in a few words each.
    pub proposals: Vec<String>,
}

impl Exchange {
    /// Inside Crafter's own folder, one note a day.
    pub fn path(at: Timestamp, zone: &TimeZone) -> String {
        let at = at.to_zoned_datetime(zone.clone());
        format!("07-Conversations/{}", at.strftime("%Y/%m/%Y-%m-%d.md"))
    }

    pub fn render(&self, zone: &TimeZone) -> String {
        let at = self.at.to_zoned_datetime(zone.clone());
        let mut text = format!("\n## {}\n\n**You:**\n\n", at.strftime("%H:%M:%S"));
        quote(&mut text, &self.user);
        text.push_str("\n**Answer:**\n\n");
        quote(&mut text, &self.reply);
        if !self.proposals.is_empty() {
            let _ = writeln!(text, "\nSuggested: {}", self.proposals.join("; "));
        }
        text
    }
}

/// As a quotation, so that a heading in it is not one of the note.
fn quote(text: &mut String, said: &str) {
    for line in said.lines() {
        let _ = writeln!(text, "> {line}");
    }
}
