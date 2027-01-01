//! A note: a small, strict part of YAML at the top, then Markdown.

use std::fmt::Write;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Field {
    Text(String),
    List(Vec<String>),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Note {
    /// In the order they are written.
    pub fields: Vec<(String, Field)>,
    pub body: String,
}

impl Note {
    pub fn new(kind: &str, title: &str, summary: &str) -> Self {
        Self::default()
            .with("type", kind)
            .with("title", title)
            .with("summary", summary)
    }

    #[must_use]
    pub fn with(mut self, name: &str, value: &str) -> Self {
        self.set(name, Field::Text(value.to_owned()));
        self
    }

    #[must_use]
    pub fn with_list(mut self, name: &str, values: &[&str]) -> Self {
        let values = values.iter().map(|&v| v.to_owned()).collect();
        self.set(name, Field::List(values));
        self
    }

    #[must_use]
    pub fn with_body(mut self, body: impl Into<String>) -> Self {
        self.body = body.into();
        self
    }

    pub fn set(&mut self, name: &str, value: Field) {
        match self.fields.iter_mut().find(|(n, _)| n == name) {
            Some((_, old)) => *old = value,
            None => self.fields.push((name.to_owned(), value)),
        }
    }

    pub fn text(&self, name: &str) -> &str {
        match self.field(name) {
            Some(Field::Text(text)) => text,
            _ => "",
        }
    }

    /// A single value counts as a list of one.
    pub fn list(&self, name: &str) -> &[String] {
        match self.field(name) {
            Some(Field::List(list)) => list,
            Some(Field::Text(text)) if !text.is_empty() => std::slice::from_ref(text),
            _ => &[],
        }
    }

    fn field(&self, name: &str) -> Option<&Field> {
        self.fields.iter().find(|(n, _)| n == name).map(|(_, v)| v)
    }

    /// Never fails: what is not understood is left out, and a file without a top is all body.
    pub fn parse(text: &str) -> Self {
        let text = text.trim_start_matches('\u{feff}').replace("\r\n", "\n");
        let Some((top, body)) = text.strip_prefix("---\n").and_then(split_top) else {
            return Self {
                fields: Vec::new(),
                body: text,
            };
        };
        let mut note = Self {
            fields: Vec::new(),
            body: body.to_owned(),
        };
        for line in top.lines() {
            // Obsidian writes lists as `- item` lines below the name.
            if let Some(item) = line.trim_start().strip_prefix("- ") {
                if let Some((_, field)) = note.fields.last_mut() {
                    match field {
                        Field::List(list) => list.push(scalar(item)),
                        Field::Text(text) if text.is_empty() => {
                            *field = Field::List(vec![scalar(item)]);
                        }
                        Field::Text(_) => {}
                    }
                }
                continue;
            }
            let Some((name, value)) = line.split_once(':') else {
                continue;
            };
            if name.is_empty() || name.starts_with([' ', '#']) {
                continue;
            }
            let value = value.trim();
            let inside = value
                .strip_prefix('[')
                .and_then(|v| v.rsplit_once(']'))
                .map(|(inside, _)| inside);
            let field = match inside {
                Some(items) => Field::List(split_items(items)),
                None => Field::Text(scalar(value)),
            };
            note.set(name.trim_end(), field);
        }
        note
    }

    pub fn render(&self) -> String {
        let mut out = String::from("---\n");
        for (name, value) in &self.fields {
            let _ = match value {
                Field::Text(text) => writeln!(out, "{name}: {}", quoted(text, false)),
                Field::List(list) => {
                    let items: Vec<_> = list.iter().map(|item| quoted(item, true)).collect();
                    writeln!(out, "{name}: [{}]", items.join(", "))
                }
            };
        }
        out.push_str("---\n");
        out.push_str(&self.body.replace("\r\n", "\n"));
        if !out.ends_with('\n') {
            out.push('\n');
        }
        out
    }

    /// The text below `## name`, up to the next heading of the same or a higher level.
    pub fn section(&self, name: &str) -> Option<&str> {
        let mut start = None;
        let mut at = 0;
        let mut code = false;
        for line in self.body.split_inclusive('\n') {
            code ^= line.trim_start().starts_with("```");
            let heading = !code && (line.starts_with("# ") || line.starts_with("## "));
            if heading && let Some(start) = start {
                return Some(self.body[start..at].trim());
            }
            at += line.len();
            if heading
                && line
                    .trim_start_matches('#')
                    .trim()
                    .eq_ignore_ascii_case(name)
            {
                start = Some(at);
            }
        }
        start.map(|start| self.body[start..].trim())
    }
}

fn split_top(text: &str) -> Option<(&str, &str)> {
    if let Some(body) = text.strip_prefix("---\n") {
        return Some(("", body));
    }
    text.split_once("\n---\n")
        .or_else(|| text.strip_suffix("\n---").map(|top| (top, "")))
}

fn split_items(text: &str) -> Vec<String> {
    let mut items = Vec::new();
    let (mut start, mut quote, mut escaped) = (0, None, false);
    for (at, c) in text.char_indices() {
        match (quote, c) {
            _ if escaped => escaped = false,
            (Some('"'), '\\') => escaped = true,
            (Some(open), c) if open == c => quote = None,
            (None, '"' | '\'') if text[start..at].trim().is_empty() => quote = Some(c),
            (None, ',') => {
                items.push(scalar(&text[start..at]));
                start = at + 1;
            }
            _ => {}
        }
    }
    items.push(scalar(&text[start..]));
    items.retain(|item| !item.is_empty());
    items
}

fn scalar(text: &str) -> String {
    let text = text.trim();
    if let Some(rest) = text.strip_prefix('"') {
        let mut out = String::new();
        let mut chars = rest.chars();
        while let Some(c) = chars.next() {
            match c {
                '"' => break,
                '\\' => match chars.next() {
                    Some('n') => out.push('\n'),
                    Some(c) => out.push(c),
                    None => {}
                },
                c => out.push(c),
            }
        }
        return out;
    }
    if let Some(rest) = text.strip_prefix('\'') {
        return rest.strip_suffix('\'').unwrap_or(rest).replace("''", "'");
    }
    if text.starts_with('#') {
        return String::new();
    }
    let value = text.split_once(" #").map_or(text, |(value, _)| value);
    value.trim_end().to_owned()
}

fn quoted(text: &str, in_list: bool) -> String {
    let plain = !text.is_empty()
        && text.trim() == text
        && !text.starts_with([
            '[', ']', '{', '}', '"', '\'', '#', '&', '*', '!', '|', '>', '%', '@', '`', ',', '?',
            ':', '-',
        ])
        && !text.contains(": ")
        && !text.ends_with(':')
        && !text.contains(" #")
        && !text.contains(char::is_control)
        && !(in_list && text.contains([',', '[', ']', '{', '}']));
    if plain {
        return text.to_owned();
    }
    let mut out = String::from('"');
    for c in text.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            '\n' => out.push_str("\\n"),
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A name for a file: `Assignment 2 (final)` as `assignment-2-final`.
pub fn slug(text: &str) -> String {
    let text = text.to_lowercase();
    let words = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty());
    let slug = words.take(6).collect::<Vec<_>>().join("-");
    if slug.is_empty() {
        "untitled".into()
    } else {
        slug
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_survives_being_written_and_read() {
        let mut note = Note::new(
            "lesson",
            "Use C:\\x: \"UTF-8\" # always",
            "یہ ایک نوٹ ہے, é",
        )
        .with("created", "2026-12-11T21:26:04+05:00")
        .with("confidence", "0.8")
        .with("odd", "- not a list")
        .with("empty", "")
        .with("two", "lines\nhere")
        .with_list("tags", &["windows", "a, b", "[x]", "it's"])
        .with_list("links", &["[[Hive/02-Projects/x/task]]"])
        .with_list("none", &[]);
        note.body = "# Title\n\n---\ntext: not a field\n".into();
        assert_eq!(Note::parse(&note.render()), note);
        assert_eq!(
            Note::parse(&note.render().replace('\n', "\r\n")),
            note,
            "Windows line endings"
        );
    }

    #[test]
    fn notes_edited_in_obsidian_are_understood() {
        let note = Note::parse(
            "\u{feff}---\n# mine\ntype: fact # really\ntags:\n  - one\n  - \"two: 2\"\naliases: ['it''s', b]\nnested:\n  a: 1\ntitle: 'x'\n---\nBody",
        );
        assert_eq!(note.text("type"), "fact");
        assert_eq!(note.list("tags"), ["one", "two: 2"]);
        assert_eq!(note.list("aliases"), ["it's", "b"]);
        assert_eq!(note.text("title"), "x");
        assert_eq!(note.body, "Body");
    }

    #[test]
    fn anything_else_is_body() {
        for text in ["", "just text", "---\nnever closed: yes\n", "--- \n---\n"] {
            assert_eq!(Note::parse(text).body, text);
        }
        assert_eq!(Note::parse("---\n---\nx").body, "x");
        assert_eq!(Note::parse("---\ntype: a\n---").text("type"), "a");
    }

    #[test]
    fn one_section_can_be_read_alone() {
        let note =
            Note::parse("# T\n## Goal\nShip.\n### Detail\nx\n```\n## no\n```\n## Next\nRest");
        assert_eq!(
            note.section("goal"),
            Some("Ship.\n### Detail\nx\n```\n## no\n```")
        );
        assert_eq!(note.section("Next"), Some("Rest"));
        assert_eq!(note.section("Missing"), None);
    }
}
