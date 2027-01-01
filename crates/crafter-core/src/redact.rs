//! Removes secrets from text before it reaches a log, a note or the screen.

use std::borrow::Cow;
use std::sync::LazyLock;

use regex::{Captures, Regex};

const MARK: &str = "[redacted]";

/// Patterns whose whole match is secret.
static SECRETS: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"(?s)-----BEGIN [A-Z ]*PRIVATE KEY-----.*?(?:-----END [A-Z ]*PRIVATE KEY-----|\z)|\b(?:sk|pk|rk)-[A-Za-z0-9_-]{16,}|\bgh[pousr]_[A-Za-z0-9]{20,}|\bgithub_pat_[A-Za-z0-9_]{20,}|\bxox[abprs]-[A-Za-z0-9-]{10,}|\bAKIA[0-9A-Z]{16}\b|\bAIza[0-9A-Za-z_-]{30,}|\bya29\.[0-9A-Za-z_-]{20,}|\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]+",
    )
});

/// `Authorization: Bearer …`, `password = …`, `"api_key":"…"`: keep the name, hide the value.
static NAMED: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r#"(?i)(authorization\\?["']?\s*[:=]\s*\\?["']?(?:(?:bearer|basic|token)\s+)?|\b(?:bearer|basic)\s+|(?:password|passwd|passphrase|pwd|secret|token|api[_-]?key|access[_-]?key)\\?["']?\s*[:=]\s*\\?["']?)([^\s"',;\\]{4,})"#,
    )
});

/// `code: 123456`, `OTP is 123 456`.
static ONE_TIME_CODE: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"(?i)(\b(?:otp|passcode|pin|(?:verification|security|login|one[- ]time|2fa)\s+code)\b[^\d\n]{0,20})(\d{3}[ -]?\d{3,5}|\d{4})\b",
    )
});

static CARD: LazyLock<Regex> = LazyLock::new(|| pattern(r"\b\d(?:[ -]?\d){12,18}\b"));

#[allow(clippy::expect_used)] // Constant patterns, compiled by the tests below.
fn pattern(source: &str) -> Regex {
    Regex::new(source).expect("constant pattern")
}

#[derive(Debug, Default, Clone)]
pub struct Redactor {
    /// Exact values Crafter handed to a process, longest first.
    values: Vec<String>,
}

impl Redactor {
    /// `values` are secrets Crafter injected itself. Very short ones are ignored,
    /// because hiding them would blank out ordinary text.
    pub fn new(values: impl IntoIterator<Item = String>) -> Self {
        let mut all = Vec::new();
        for value in values.into_iter().filter(|v| v.len() >= 6) {
            // The same secret as it looks inside a JSON string.
            let escaped = value.replace('\\', "\\\\").replace('"', "\\\"");
            if escaped != value {
                all.push(escaped);
            }
            all.push(value);
        }
        all.sort_by_key(|v| std::cmp::Reverse(v.len()));
        Self { values: all }
    }

    /// Borrows the input when nothing had to be hidden.
    pub fn redact<'a>(&self, text: &'a str) -> Cow<'a, str> {
        let mut out = Cow::Borrowed(text);
        for value in &self.values {
            if out.contains(value.as_str()) {
                out = Cow::Owned(out.replace(value.as_str(), MARK));
            }
        }
        let named = |c: &Captures<'_>| format!("{}{MARK}", &c[1]);
        apply(&mut out, |t| SECRETS.replace_all(t, MARK));
        apply(&mut out, |t| NAMED.replace_all(t, named));
        apply(&mut out, |t| ONE_TIME_CODE.replace_all(t, named));
        apply(&mut out, |t| {
            CARD.replace_all(t, |c: &Captures<'_>| {
                if passes_luhn(&c[0]) {
                    MARK.to_owned()
                } else {
                    c[0].to_owned()
                }
            })
        });
        out
    }
}

fn apply(text: &mut Cow<'_, str>, replace: impl Fn(&str) -> Cow<'_, str>) {
    if let Cow::Owned(changed) = replace(text)
        && changed != **text
    {
        *text = Cow::Owned(changed);
    }
}

/// The check digit used by payment cards, so ordinary long numbers stay readable.
fn passes_luhn(number: &str) -> bool {
    let sum: u32 = number
        .chars()
        .rev()
        .filter_map(|c| c.to_digit(10))
        .enumerate()
        .map(|(i, d)| match (i % 2, d * 2) {
            (0, _) => d,
            (_, doubled) if doubled > 9 => doubled - 9,
            (_, doubled) => doubled,
        })
        .sum();
    sum.is_multiple_of(10)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hides_common_secrets() {
        for (text, secret) in [
            ("key sk-ant-api03-abcdefghijklmnop", "abcdefghijklmnop"),
            ("ghp_abcdefghijklmnopqrstuvwxyz012345", "abcdefghij"),
            ("Authorization: Bearer abc.def-123", "abc.def"),
            (r#"{"authorization":"Basic dXNlcjpw"}"#, "dXNlcjpw"),
            ("password: hunter22", "hunter22"),
            (r#"{"api_key":"zzzz-9999"}"#, "zzzz-9999"),
            (r#"{"message":"{\"token\":\"tok12345\"}"}"#, "tok12345"),
            ("ANTHROPIC_AUTH_TOKEN=omniroute", "omniroute"),
            ("Your verification code is 482913", "482913"),
            ("card 4111 1111 1111 1111 ok", "1111"),
            (
                "-----BEGIN RSA PRIVATE KEY-----\nMIIabc\n-----END RSA PRIVATE KEY-----",
                "MIIabc",
            ),
            ("-----BEGIN PRIVATE KEY-----\ncut off", "cut off"),
        ] {
            let out = Redactor::default().redact(text);
            assert!(!out.contains(secret), "leaked: {out}");
            assert!(out.contains(MARK), "not marked: {out}");
        }
    }

    #[test]
    fn keeps_ordinary_text() {
        for text in [
            "2026-12-25T10:00:00.123456789Z wrote 1500 tokens: 42 files",
            "run-0142 task T-0142.03 took 12345678901234567 ns",
            "D:\\Crafter\\crates\\crafter-core\\src\\redact.rs",
            "session 01JFZK3V9Q8M7N6P5R4S3T2W1X",
            "error code: 1234567",
        ] {
            assert!(
                matches!(Redactor::default().redact(text), Cow::Borrowed(_)),
                "changed: {text}"
            );
        }
    }

    #[test]
    fn hides_exact_values_even_when_json_escaped() {
        let redactor = Redactor::new([r#"pa"ss\word"#.to_owned(), "abc".to_owned()]);
        assert_eq!(redactor.redact(r#"x pa"ss\word y"#), "x [redacted] y");
        assert_eq!(
            redactor.redact(r#"{"m":"pa\"ss\\word"}"#),
            r#"{"m":"[redacted]"}"#
        );
        assert_eq!(redactor.redact("abc stays"), "abc stays");
    }
}
