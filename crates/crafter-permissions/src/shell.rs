//! Looks through a command before it runs (build spec, section 23.6).
//!
//! This is a seatbelt, not a boundary: a shell has endless ways to say the same thing. What it
//! does not understand, it asks about.

use std::sync::LazyLock;

use crafter_core::event::Zone;
use regex::Regex;

use crate::places::Place;

/// How much a role may do with a shell.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ShellPolicy {
    #[default]
    Off,
    Ask,
    AllowInGreen,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Screened {
    Run,
    Ask(String),
    Refuse(String),
}

/// Never for an agent. The user can still type it in a terminal of their own.
const NEVER: &[(&str, &str)] = &[
    (r"\brm\s+(-\S+\s+)*-\w*[rR]", "deletes whole folders"),
    (
        r"\b(remove-item|ri|rd|rmdir|del|erase)\b.*\s(-r\w*|/s)\b",
        "deletes whole folders",
    ),
    (
        r"\b(format(\.com)?\s+[a-z]:|format-volume|diskpart|clear-disk|cipher\s+/w|mkfs)",
        "erases disks",
    ),
    (
        r"\b(reg(\.exe)?\s+(add|delete|import|restore)|regedit|set-itemproperty\s+.*hk(lm|cu)|new-itemproperty\s+.*hk(lm|cu))",
        "changes the registry",
    ),
    (
        r"\bgit\b.*\bclean\b.*\s-\w*x",
        "deletes files that Git does not know",
    ),
    (
        r"\bgit\b.*\bpush\b.*\s(--force\b|--force-with-lease|-f\b|--mirror|--delete)",
        "overwrites work on a server",
    ),
    (
        r"\b(scp|sftp|ftp|nc|ncat|netcat|telnet|rsync|bitsadmin|certutil)(\.exe)?\s",
        "sends files elsewhere",
    ),
    (
        r"\bcurl(\.exe)?\b.*\s(-d|--data\S*|-F|--form\S*|-T|--upload-file)\b",
        "sends files elsewhere",
    ),
    (
        r"\b(shutdown|restart-computer|stop-computer|bcdedit|vssadmin|schtasks|sc(\.exe)?\s+(create|delete|config)|new-service|icacls|takeown|netsh|runas|sudo)\b",
        "changes Windows itself",
    ),
    (
        r"\bset-executionpolicy\b|\badd-mppreference\b|\bset-mppreference\b",
        "weakens the protection of this PC",
    ),
];

/// What makes it impossible to see where a command goes.
const UNCLEAR: &[(&str, &str)] = &[
    (r"-e(nc|ncodedcommand)\b", "it is encoded"),
    (
        r"\b(iex|invoke-expression|eval)\b",
        "it runs text as a command",
    ),
    (r"\$\(|`[^`]|<\(", "it runs a command inside a command"),
    (
        r"\b(powershell|pwsh|cmd|bash|sh|wsl|mshta|wscript|cscript|rundll32)(\.exe)?\s+[-/]",
        "it starts another shell",
    ),
    (
        r"\|\s*(iex|sh|bash|cmd|powershell|pwsh)\b",
        "it runs what it downloads",
    ),
];

fn compiled(list: &[(&str, &'static str)]) -> Vec<(Regex, &'static str)> {
    list.iter()
        .filter_map(|(pattern, why)| {
            let pattern = Regex::new(&format!("(?i){pattern}"));
            debug_assert!(pattern.is_ok(), "{pattern:?}");
            Some((pattern.ok()?, *why))
        })
        .collect()
}

static NEVER_RUN: LazyLock<Vec<(Regex, &str)>> = LazyLock::new(|| compiled(NEVER));
static UNCLEAR_RUN: LazyLock<Vec<(Regex, &str)>> = LazyLock::new(|| compiled(UNCLEAR));

/// `zone` tells the zone of a place, and that it is red for a place that cannot be read.
pub fn screen(command: &str, cwd: &Place, zone: impl Fn(&Place) -> Zone) -> Screened {
    if let Some((_, why)) = NEVER_RUN
        .iter()
        .find(|(pattern, _)| pattern.is_match(command))
    {
        return Screened::Refuse(format!("This command {why}. Agents may not do that."));
    }
    let mut unclear = UNCLEAR_RUN
        .iter()
        .find(|(pattern, _)| pattern.is_match(command))
        .map(|(_, why)| format!("Crafter cannot tell what this command does: {why}."));
    // `cd` moves the start of every path after it.
    let mut here = cwd.clone();
    let mut moves = false;
    for word in words(command) {
        let changes = matches!(
            word.to_ascii_lowercase().as_str(),
            "cd" | "chdir" | "pushd" | "set-location" | "sl"
        );
        if changes {
            moves = true;
            continue;
        }
        if !(looks_like_a_path(&word) || moves) {
            continue;
        }
        // Options like `--out=D:\x` and `-I..\x` carry their path inside.
        let path = word
            .rsplit_once('=')
            .map_or(word.as_str(), |(_, path)| path);
        let path = unix_drive(path);
        if path.contains(['*', '?']) {
            // Everything it can match is in the folder before the first wildcard.
            let fixed = path.split(['*', '?']).next().unwrap_or_default();
            let folder = fixed.rfind(['/', '\\']).map_or(".", |end| &fixed[..=end]);
            match Place::resolve(folder, Some(&here)).map(|place| zone(&place)) {
                Ok(Zone::Green) => continue,
                Ok(Zone::Red) | Err(_) => return refused(&word),
                Ok(Zone::Yellow) => {}
            }
            unclear.get_or_insert_with(|| asks(&word));
            continue;
        }
        if path.contains(['$', '%']) && crate::places::expand(&path).contains(['$', '%']) {
            unclear
                .get_or_insert_with(|| format!("Crafter cannot tell which place `{word}` means."));
            continue;
        }
        match Place::resolve(&path, Some(&here)) {
            Ok(place) => {
                match zone(&place) {
                    Zone::Green => {}
                    Zone::Yellow => _ = unclear.get_or_insert_with(|| asks(&word)),
                    Zone::Red => return refused(&word),
                }
                if moves {
                    here = place;
                }
            }
            Err(_) => {
                unclear.get_or_insert_with(|| {
                    format!("Crafter cannot tell which place `{word}` means.")
                });
            }
        }
        moves = false;
    }
    unclear.map_or(Screened::Run, Screened::Ask)
}

fn refused(word: &str) -> Screened {
    Screened::Refuse(format!("`{word}` is in a locked place."))
}

fn asks(word: &str) -> String {
    format!("`{word}` is in a place where agents ask first.")
}

/// Git Bash writes `C:\x` as `/c/x`.
fn unix_drive(path: &str) -> String {
    let bytes = path.as_bytes();
    let drive = bytes.first() == Some(&b'/')
        && bytes.get(1).is_some_and(u8::is_ascii_alphabetic)
        && bytes.get(2).is_none_or(|b| *b == b'/');
    if drive {
        format!("{}:/{}", &path[1..2], path.get(3..).unwrap_or_default())
    } else {
        path.to_owned()
    }
}

fn looks_like_a_path(word: &str) -> bool {
    let word = word.rsplit_once('=').map_or(word, |(_, path)| path);
    // `/c` and `/std:c++17` are options of Windows programs, but `/c/x` is a path.
    let option = word.starts_with('/') && !word[1..].contains('/');
    let address = word.contains("://");
    let absolute = word.as_bytes().get(1) == Some(&b':') && word.len() > 1;
    !address
        && !option
        && (absolute
            || word.contains(['/', '\\', '%', '$'])
            || word.starts_with('~')
            || word == "..")
}

/// Splits like a shell does, roughly: quotes hold together, operators separate.
fn words(command: &str) -> Vec<String> {
    let mut words = vec![String::new()];
    let mut quote = None;
    for letter in command.chars() {
        let last = words.len() - 1;
        match (quote, letter) {
            (Some(open), _) if letter == open => quote = None,
            (Some(_), _) => words[last].push(letter),
            (None, '"' | '\'') => quote = Some(letter),
            (None, ';' | '|' | '&' | '<' | '>' | '(' | ')' | '{' | '}' | ',') => {
                words.push(String::new());
            }
            (None, _) if letter.is_whitespace() => words.push(String::new()),
            (None, _) => words[last].push(letter),
        }
    }
    words.retain(|word| !word.is_empty());
    words
}
