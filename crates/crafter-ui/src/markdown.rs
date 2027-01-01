//! Turns the Markdown of a note into blocks the window can draw. Notes may hold text from
//! anywhere, so nothing in them can do more than look like text: HTML is shown as it is
//! written, pictures are not loaded, and links do nothing until they are clicked and checked.

use pulldown_cmark::{CodeBlockKind, Event, LinkType, Options, Parser, Tag, TagEnd};
use slint::{SharedString, StyledText};

/// Longer notes are cut, so that the window stays quick.
const MAX_BLOCKS: usize = 1500;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Heading(u8),
    Text,
    Code,
    Rule,
    /// One row of a table, and whether it is the first.
    Row(bool),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Link {
    Note(String),
    Web(String),
}

#[derive(Debug, Clone)]
pub struct Block {
    pub kind: Kind,
    /// How deep it is in lists and quotes.
    pub depth: u8,
    pub quoted: bool,
    /// `•`, `3.`, `☐` or `☑` before the text.
    pub mark: String,
    /// One text, or one for each cell of a table row.
    pub texts: Vec<Text>,
}

#[derive(Debug, Clone, Default)]
pub struct Text {
    pub plain: String,
    /// The same in the few Markdown forms Slint knows. Links hold their number.
    marked: String,
}

impl Text {
    pub fn styled(&self) -> StyledText {
        StyledText::from_markdown(&self.marked)
            .unwrap_or_else(|_| StyledText::from_plain_text(&self.plain))
    }

    pub fn plain(&self) -> SharedString {
        self.plain.as_str().into()
    }

    fn push(&mut self, text: &str) {
        for c in text.chars() {
            match c {
                '\n' => {
                    // Without this, spaces after a line break could start a code block.
                    let end = self.marked.trim_end_matches(' ').len();
                    self.marked.truncate(end);
                    self.marked.push_str("\\\n");
                }
                // Slint marks places for values with characters nobody types.
                c if c.is_control()
                    || matches!(c, '\u{e000}'..='\u{f8ff}' | '\u{fff9}'..='\u{fffd}') =>
                {
                    self.marked.push(' ');
                }
                c => {
                    if c.is_ascii_punctuation() {
                        self.marked.push('\\');
                    }
                    self.marked.push(c);
                }
            }
        }
        self.plain.push_str(text);
    }

    fn push_code(&mut self, text: &str) {
        self.plain.push_str(text);
        let longest = text
            .split(|c| c != '`')
            .map(str::len)
            .max()
            .unwrap_or_default();
        let fence = "`".repeat(longest + 1);
        self.marked
            .push_str(&format!("{fence} {} {fence}", text.replace('\n', " ")));
    }
}

#[derive(Default)]
struct Builder {
    blocks: Vec<Block>,
    links: Vec<Link>,
    /// The next number of each open list, or nothing for bullets.
    lists: Vec<Option<u64>>,
    quotes: u8,
    mark: String,
    text: Text,
    cells: Vec<Text>,
    /// Whether each open link does anything.
    open_links: Vec<bool>,
}

impl Builder {
    fn finish(&mut self, kind: Kind) {
        let text = std::mem::take(&mut self.text);
        if text.plain.is_empty() && self.mark.is_empty() && kind != Kind::Rule {
            return;
        }
        self.push(kind, vec![text]);
    }

    fn push(&mut self, kind: Kind, texts: Vec<Text>) {
        let depth = self.lists.len().saturating_sub(1).min(8) as u8 + self.quotes.min(8);
        self.blocks.push(Block {
            kind,
            depth,
            quoted: self.quotes > 0,
            mark: std::mem::take(&mut self.mark),
            texts,
        });
    }
}

/// For places without formatting.
pub fn plain(markdown: &str) -> String {
    let lines = blocks(markdown).0.into_iter().map(|block| {
        let texts: Vec<_> = block.texts.into_iter().map(|text| text.plain).collect();
        format!("{} {}", block.mark, texts.join("  "))
            .trim()
            .to_owned()
    });
    lines.collect::<Vec<_>>().join("\n")
}

pub fn blocks(markdown: &str) -> (Vec<Block>, Vec<Link>) {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_WIKILINKS;
    let mut b = Builder::default();
    let mut code = None;
    for event in Parser::new_ext(markdown, options) {
        if b.blocks.len() >= MAX_BLOCKS {
            b.text.push("The rest of this note is not shown.");
            b.finish(Kind::Text);
            break;
        }
        match event {
            Event::Start(Tag::CodeBlock(kind)) => {
                b.finish(Kind::Text);
                code = Some(matches!(kind, CodeBlockKind::Fenced(_)));
            }
            Event::End(TagEnd::CodeBlock) => {
                code = None;
                let end = b.text.plain.trim_end().len();
                b.text.plain.truncate(end);
                b.finish(Kind::Code);
            }
            Event::Text(text) if code.is_some() => b.text.plain.push_str(&text),
            Event::Text(text) | Event::Html(text) | Event::InlineHtml(text) => b.text.push(&text),
            Event::Code(text) => b.text.push_code(&text),
            Event::SoftBreak | Event::HardBreak => b.text.push("\n"),
            Event::Rule => b.finish(Kind::Rule),
            Event::TaskListMarker(done) => b.mark = if done { "☑" } else { "☐" }.into(),
            Event::Start(tag) => start(&mut b, tag),
            Event::End(tag) => end(&mut b, tag),
            _ => {}
        }
    }
    (b.blocks, b.links)
}

fn start(b: &mut Builder, tag: Tag<'_>) {
    match tag {
        Tag::List(first) => {
            // The text of the item around it.
            b.finish(Kind::Text);
            b.lists.push(first);
        }
        Tag::Item => {
            b.mark = match b.lists.last_mut() {
                Some(Some(number)) => {
                    *number += 1;
                    format!("{}.", *number - 1)
                }
                _ => "•".into(),
            };
        }
        Tag::BlockQuote(_) => {
            b.finish(Kind::Text);
            b.quotes = b.quotes.saturating_add(1);
        }
        Tag::Emphasis => b.text.marked.push('*'),
        Tag::Strong => b.text.marked.push_str("**"),
        Tag::Strikethrough => b.text.marked.push_str("~~"),
        Tag::Link {
            link_type,
            dest_url,
            ..
        } => {
            let web = ["http://", "https://"].iter().any(|start| {
                let head = dest_url.get(..start.len());
                head.is_some_and(|head| head.eq_ignore_ascii_case(start))
            });
            let link = match link_type {
                LinkType::WikiLink { .. } => Some(Link::Note(dest_url.into_string())),
                _ if web => Some(Link::Web(dest_url.into_string())),
                _ if dest_url.ends_with(".md") && !dest_url.contains(':') => {
                    Some(Link::Note(dest_url.replace("%20", " ")))
                }
                _ => None,
            };
            b.open_links.push(link.is_some());
            if let Some(link) = link {
                b.links.push(link);
                b.text.marked.push('[');
            }
        }
        Tag::Image { .. } => b.text.push("[image: "),
        _ => {}
    }
}

fn end(b: &mut Builder, tag: TagEnd) {
    match tag {
        TagEnd::Paragraph | TagEnd::Item | TagEnd::HtmlBlock => {
            let end = b.text.plain.trim_end().len();
            b.text.plain.truncate(end);
            while b.text.marked.ends_with("\\\n") {
                b.text.marked.truncate(b.text.marked.len() - 2);
            }
            b.finish(Kind::Text);
        }
        TagEnd::Heading(level) => b.finish(Kind::Heading(level as u8)),
        TagEnd::List(_) => {
            b.lists.pop();
        }
        TagEnd::BlockQuote(_) => {
            b.finish(Kind::Text);
            b.quotes = b.quotes.saturating_sub(1);
        }
        TagEnd::Emphasis => b.text.marked.push('*'),
        TagEnd::Strong => b.text.marked.push_str("**"),
        TagEnd::Strikethrough => b.text.marked.push_str("~~"),
        TagEnd::Link => {
            if b.open_links.pop() == Some(true) {
                let number = b.links.len() - 1;
                b.text.marked.push_str(&format!("]({number})"));
            }
        }
        TagEnd::Image => b.text.push("]"),
        TagEnd::TableCell => {
            let cell = std::mem::take(&mut b.text);
            b.cells.push(cell);
        }
        TagEnd::TableHead | TagEnd::TableRow => {
            let cells = std::mem::take(&mut b.cells);
            b.push(Kind::Row(tag == TagEnd::TableHead), cells);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(markdown: &str) -> Vec<(Kind, u8, String, String)> {
        let (blocks, _) = blocks(markdown);
        let texts = |b: &Block| b.texts.iter().map(|t| t.plain.clone()).collect::<Vec<_>>();
        blocks
            .iter()
            .map(|b| (b.kind, b.depth, b.mark.clone(), texts(b).join("|")))
            .collect()
    }

    #[test]
    fn a_note_becomes_blocks() {
        let row = |kind, depth, mark: &str, text: &str| (kind, depth, mark.into(), text.into());
        assert_eq!(
            seen(
                "# One\ntwo\nlines\n\n- a\n  1. b\n  2. c\n- [x] d\n\n> q\n\n```rs\nlet a;\n```\n---\n| h | i |\n|--|--|\n| **j** | k |"
            ),
            [
                row(Kind::Heading(1), 0, "", "One"),
                row(Kind::Text, 0, "", "two\nlines"),
                row(Kind::Text, 0, "•", "a"),
                row(Kind::Text, 1, "1.", "b"),
                row(Kind::Text, 1, "2.", "c"),
                row(Kind::Text, 0, "☑", "d"),
                row(Kind::Text, 1, "", "q"),
                row(Kind::Code, 0, "", "let a;"),
                row(Kind::Rule, 0, "", ""),
                row(Kind::Row(true), 0, "", "h|i"),
                row(Kind::Row(false), 0, "", "j|k"),
            ]
        );
    }

    #[test]
    fn only_notes_and_web_pages_can_be_opened() {
        let (blocks, links) = blocks(
            "[[Hive/a|label]] [w](https://x.org/a_b) [n](b%20c.md) [bad](javascript:alert) [f](file:///C:/x.exe) <HTTPS://y.org>",
        );
        let web = |url: &str| Link::Web(url.into());
        let note = |path: &str| Link::Note(path.into());
        let expected = [
            note("Hive/a"),
            web("https://x.org/a_b"),
            note("b c.md"),
            web("HTTPS://y.org"),
        ];
        assert_eq!(links, expected);
        assert_eq!(blocks[0].texts[0].plain, "label w n bad f HTTPS://y.org");
        assert!(
            blocks[0].texts[0]
                .marked
                .starts_with("[label](0) [w](1) [n](2) bad f ")
        );
    }

    #[test]
    fn hostile_text_stays_text() {
        for text in [
            "<script>alert(1)</script>",
            "a <font color=\"red\">b</font> <u>c",
            "<div>\n  <b>x</b>\n</div>",
            "![p](file:///c:/secret.png)",
            "\\# not a heading\n    - x",
            "a\u{0}b\u{fffc}c\u{e541}d {} {0}",
            "*a**b*c** ***d*",
            "`` ` ``",
            "&lt;b&gt; &amp;",
        ] {
            let (blocks, _) = blocks(text);
            assert!(!blocks.is_empty(), "{text}");
            for text in blocks.iter().flat_map(|b| &b.texts) {
                let styled = StyledText::from_markdown(&text.marked);
                assert!(styled.is_ok(), "{:?} {:?}", text.marked, styled.err());
            }
        }
        let html = &blocks("a <b>x</b>").0[0].texts[0];
        assert_eq!(html.plain, "a <b>x</b>");
        assert_eq!(html.marked, r"a \<b\>x\<\/b\>");
        let long = "a\n\n".repeat(5000);
        assert_eq!(blocks(&long).0.len(), MAX_BLOCKS + 1);
        blocks(&format!("{}x", "> ".repeat(3000)));
        blocks(&"[".repeat(20_000));
    }
}
