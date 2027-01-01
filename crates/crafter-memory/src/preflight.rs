//! What an agent should know before it starts (build spec, section 13.1).
//! Summaries and paths only. No note is opened for it.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use crafter_core::vault::Hit;
use crafter_core::{Result, injection};
use jiff::Timestamp;
use rusqlite::params;

use crate::index::{Index, WEIGHTS, words};

const CANDIDATES: usize = 60;
/// More words make the question slower and no better.
const MAX_WORDS: usize = 16;
const KINDS: &str = "'lesson','decision','fact','preference','self','playbook','task','report'";

/// Words that say nothing about the subject.
const COMMON: &[&str] = &[
    "a", "about", "after", "all", "also", "an", "and", "any", "are", "as", "at", "be", "but", "by",
    "can", "could", "do", "does", "for", "from", "get", "had", "has", "have", "how", "i", "if",
    "in", "into", "is", "it", "its", "just", "like", "make", "me", "my", "need", "new", "no",
    "not", "now", "of", "on", "or", "our", "please", "should", "so", "some", "that", "the", "them",
    "then", "there", "these", "this", "to", "up", "use", "want", "was", "we", "what", "when",
    "where", "which", "will", "with", "would", "you", "your",
];

pub struct Request<'a> {
    pub text: &'a str,
    pub project: Option<&'a str>,
    pub max_hits: usize,
    /// Estimated.
    pub max_tokens: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Brief {
    pub hits: Vec<Remembered>,
    /// Left out because the text tried to give orders.
    pub flagged: Vec<String>,
    /// Estimated size of the hits.
    pub tokens: usize,
    pub took: Duration,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Remembered {
    pub hit: Hit,
    pub why: String,
}

struct Candidate {
    id: i64,
    hit: Hit,
    tags: String,
    project: String,
    status: String,
    seen: i64,
    updated: String,
    linked: bool,
}

/// Four characters a token is the usual estimate.
fn tokens(text: &str) -> usize {
    text.chars().count().div_ceil(4)
}

pub(crate) fn preflight(index: &Index, request: &Request<'_>, now: Timestamp) -> Result<Brief> {
    let start = Instant::now();
    let mut brief = Brief {
        hits: Vec::new(),
        flagged: Vec::new(),
        tokens: 0,
        took: Duration::ZERO,
    };
    let mut seen = HashSet::new();
    let words: Vec<_> = words(request.text)
        .into_iter()
        .filter(|w| w.chars().count() > 1 && !COMMON.contains(&w.as_str()))
        .filter(|w| seen.insert(w.clone()))
        .take(MAX_WORDS)
        .collect();
    let mut ranked = Vec::new();
    if !words.is_empty() {
        let (candidates, matches) = ask(index, &words, request.project.unwrap_or_default())?;
        for candidate in candidates {
            let found: Vec<_> = matches
                .iter()
                .filter(|m| m.ids.contains(&candidate.id))
                .collect();
            // One ordinary word in common is chance, one rare word is not.
            if found.len() < 2 && words.len() > 1 && !found.iter().any(|m| m.rare) {
                continue;
            }
            let found: Vec<_> = found.iter().map(|m| m.word).collect();
            ranked.push(rank(candidate, &found, words.len(), request.project, now));
        }
    }
    ranked.sort_by(|a, b| b.hit.score.total_cmp(&a.hit.score));
    for remembered in ranked {
        let hit = &remembered.hit;
        if brief.hits.len() >= request.max_hits {
            break;
        }
        if injection::find(&hit.title)
            .or(injection::find(&hit.summary))
            .is_some()
        {
            tracing::warn!(note = %hit.path, "left out of a brief: it reads like an order");
            brief.flagged.push(hit.path.clone());
            continue;
        }
        let size = tokens(&hit.title) + tokens(&hit.summary) + tokens(&hit.path) + 4;
        if brief.tokens + size > request.max_tokens {
            continue;
        }
        brief.tokens += size;
        brief.hits.push(remembered);
    }
    brief.took = start.elapsed();
    Ok(brief)
}

struct Match<'a> {
    word: &'a str,
    rare: bool,
    ids: HashSet<i64>,
}

fn ask<'a>(
    index: &Index,
    words: &'a [String],
    project: &str,
) -> Result<(Vec<Candidate>, Vec<Match<'a>>)> {
    let any: Vec<_> = words.iter().map(|word| format!("\"{word}\"")).collect();
    let sql = format!(
        "SELECT id, path, notes.title, notes.summary, type, -{WEIGHTS}, notes.tags, project, status, seen, updated,
            EXISTS(SELECT 1 FROM links WHERE dst = substr(path, 1, length(path) - 3)
                AND src LIKE '%/02-Projects/' || ?2 || '/_index.md' AND ?2 <> '')
         FROM notes_fts JOIN notes ON notes.id = notes_fts.rowid
         WHERE notes_fts MATCH ?1 AND type IN ({KINDS})
            AND status NOT IN ('superseded', 'rejected', 'proposed', 'draft')
         ORDER BY {WEIGHTS} LIMIT {CANDIDATES}"
    );
    index.read(|c| {
        let candidates: Vec<_> = c
            .prepare_cached(&sql)?
            .query_map(params![any.join(" OR "), project], |r| {
                Ok(Candidate {
                    id: r.get(0)?,
                    hit: Hit {
                        path: r.get(1)?,
                        title: r.get(2)?,
                        summary: r.get(3)?,
                        kind: r.get(4)?,
                        score: r.get(5)?,
                    },
                    tags: r.get(6)?,
                    project: r.get(7)?,
                    status: r.get(8)?,
                    seen: r.get(9)?,
                    updated: r.get(10)?,
                    linked: r.get(11)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        let notes: u32 = c.query_row("SELECT count(*) FROM notes", [], |r| r.get(0))?;
        let mut with_word =
            c.prepare_cached("SELECT rowid FROM notes_fts WHERE notes_fts MATCH ?1")?;
        let mut matches = Vec::new();
        for (word, quoted) in words.iter().zip(&any) {
            let ids: HashSet<i64> = with_word
                .query_map([quoted], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            let rare = ids.len() <= 3.max(notes as usize / 100);
            matches.push(Match { word, rare, ids });
        }
        Ok((candidates, matches))
    })
}

fn rank(
    candidate: Candidate,
    found: &[&str],
    asked: usize,
    project: Option<&str>,
    now: Timestamp,
) -> Remembered {
    let mut why = vec![format!("mentions {}", found.join(", "))];
    let mut boost = 0.5 + found.len() as f64 / asked as f64;
    let mut add = |factor: f64, reason: String| {
        boost *= factor;
        why.push(reason);
    };
    if let Some(project) = project.filter(|p| *p == candidate.project) {
        add(1.6, format!("same project ({project})"));
    }
    let tags = words(&candidate.tags);
    if found.iter().any(|word| tags.iter().any(|tag| tag == word)) {
        add(1.3, "matching tag".into());
    }
    if candidate.linked {
        add(1.3, "linked from the project".into());
    }
    if candidate.seen > 1 {
        let times = candidate.seen;
        add(
            1.0 + 0.1 * times.min(5) as f64,
            format!("seen {times} times"),
        );
    }
    if candidate.status == "unverified" {
        add(0.5, "not verified".into());
    }
    let changed: Option<Timestamp> = candidate.updated.parse().ok();
    let days = changed.map(|t| (now.as_second() - t.as_second()) / 86_400);
    if days.is_some_and(|days| days <= 30) {
        add(1.15, "recent".into());
    }
    let mut hit = candidate.hit;
    hit.score *= boost;
    Remembered {
        hit,
        why: why.join("; "),
    }
}
