//! Extra rules for the browser server (build spec, section 21.2). The names of its tools are
//! the ones that the Playwright MCP server documents.

use std::collections::HashSet;

use crafter_core::money;
use serde_json::Value;

use crate::{Class, Held, Judged};

const READING: [&str; 10] = [
    "browser_snapshot",
    "browser_find",
    "browser_take_screenshot",
    "browser_wait_for",
    "browser_navigate_back",
    "browser_hover",
    "browser_resize",
    "browser_close",
    "browser_tabs",
    "browser_console_messages",
];

/// Anybody may read there without a question.
const KNOWN: &str = "github.com githubusercontent.com gitlab.com bing.com wikipedia.org \
    stackoverflow.com stackexchange.com developer.mozilla.org learn.microsoft.com docs.rs \
    crates.io rust-lang.org python.org pypi.org npmjs.com nodejs.org arxiv.org huggingface.co";
const MAX_ADDRESS: usize = 500;

/// Where the browser may go in one run, and what the user said yes to.
#[derive(Debug, Clone, Default)]
pub struct Visits {
    /// From the user's own words and from the settings.
    pub named: String,
    pub allowed: HashSet<String>,
}

/// `example.com` of `https://user@www.example.com:443/x`.
pub(crate) fn domain(url: &str) -> Option<String> {
    let (scheme, rest) = url.trim().split_once("://")?;
    if !matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https") {
        return None;
    }
    let host = rest.split(['/', '?', '#', '\\']).next()?;
    let host = host.rsplit('@').next()?.split(':').next()?;
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host).to_owned();
    (!host.is_empty()).then_some(host)
}

impl Visits {
    /// Whether `text` names this domain itself, not only a part of another one.
    fn is_named(&self, domain: &str) -> bool {
        let text = self.named.to_lowercase();
        let words = text.split(|c: char| !(c.is_alphanumeric() || matches!(c, '.' | '-')));
        let mut names = words.map(|word| word.trim_matches('.'));
        names.any(|word| {
            let word = word.strip_prefix("www.").unwrap_or(word);
            word.contains('.') && (word == domain || domain.ends_with(&format!(".{word}")))
        })
    }

    pub fn knows(&self, url: &str) -> bool {
        url == "about:blank"
            || domain(url)
                .is_some_and(|domain| self.allowed.contains(&domain) || self.is_named(&domain))
    }

    /// For looking something up, without the user's sign-ins. A long address can carry away
    /// what the agent knows.
    pub fn reading(&self, url: &str) -> Judged {
        let Some(domain) = domain(url) else {
            return Judged::Refuse("Only web pages can be read.".into());
        };
        let known = Self {
            named: KNOWN.into(),
            ..Self::default()
        };
        let is_known = self.knows(url) || known.is_named(&domain);
        if is_known && url.len() <= MAX_ADDRESS {
            return Judged::Run;
        }
        Judged::Hold(Held {
            class: Class::Outbound,
            detail: format!("read a page of {domain}, which you did not name"),
            preview: url.to_owned(),
        })
    }

    /// The user said yes to this page.
    pub fn allow(&mut self, url: &str) {
        self.allowed.extend(domain(url));
    }
}

fn secret(text: &str) -> bool {
    let text = text.to_lowercase();
    [
        "password",
        "passwort",
        "passcode",
        "one-time code",
        "cvv",
        "security code",
    ]
    .iter()
    .any(|word| text.contains(word))
}

pub(crate) fn judge(tool: &str, input: &Value, visits: &Visits, risky: &[String]) -> Judged {
    let text = |name: &str| input[name].as_str().unwrap_or_default();
    let hold = |detail: String| {
        Judged::Hold(Held {
            class: Class::Outbound,
            detail,
            preview: crate::registry::preview(input),
        })
    };
    let is_risky = |label: &str| {
        let label = label.to_lowercase();
        risky
            .iter()
            .any(|word| label.contains(&word.to_lowercase()))
    };
    if tool.starts_with("browser_")
        && (money::pays(text("element")) || money::has_card_number(&input.to_string()))
    {
        return Judged::Refuse(money::NO.into());
    }
    match tool {
        "browser_navigate" if visits.knows(text("url")) => Judged::Run,
        "browser_navigate" => match domain(text("url")) {
            Some(domain) => hold(format!("open {domain}, which you did not name")),
            None => Judged::Refuse("Only web pages can be opened.".into()),
        },
        // A new tab can take a page along.
        "browser_tabs" if !text("url").is_empty() && !visits.knows(text("url")) => {
            hold(format!("open {}", text("url")))
        }
        // Without a description nobody can tell what it is.
        "browser_click" | "browser_select_option" if text("element").trim().is_empty() => {
            Judged::Refuse("Say in `element` what it is.".into())
        }
        "browser_click" | "browser_select_option" if is_risky(text("element")) => {
            hold(format!("click \"{}\" on a web page", text("element")))
        }
        "browser_click" | "browser_select_option" => Judged::Run,
        "browser_type" if secret(text("element")) => refuse_secret(),
        "browser_type" if input["submit"] == true => hold("submit text on a web page".into()),
        "browser_type" => Judged::Run,
        "browser_fill_form" if secret(&input.to_string()) => refuse_secret(),
        "browser_fill_form" => Judged::Run,
        "browser_press_key" => match text("key") {
            "Tab" | "Escape" | "PageDown" | "PageUp" | "Home" | "End" | "ArrowDown" | "ArrowUp"
            | "ArrowLeft" | "ArrowRight" | "Backspace" => Judged::Run,
            key => hold(format!("press {key} on a web page")),
        },
        "browser_file_upload" => hold("upload files to a web page".into()),
        "browser_handle_dialog" | "browser_drag" | "browser_drop" => {
            hold("answer or move something on a web page".into())
        }
        tool if READING.contains(&tool) => Judged::Run,
        // Above all the ones that run a program inside the page.
        _ => Judged::Refuse("Crafter does not allow this browser tool.".into()),
    }
}

fn refuse_secret() -> Judged {
    Judged::Refuse(
        "Passwords and codes are typed by the user, never by an agent. Ask the user to sign in."
            .into(),
    )
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn reading_asks_for_unknown_websites_and_long_addresses() {
        let visits = Visits {
            named: "What is new on slint.dev?".into(),
            ..Visits::default()
        };
        for known in [
            "https://api.github.com/search/repositories?q=slint",
            "https://en.wikipedia.org/wiki/Rust",
            "https://slint.dev/blog",
        ] {
            assert_eq!(visits.reading(known), Judged::Run, "{known}");
        }
        let long = format!("https://github.com/search?q={}", "x".repeat(600));
        for unknown in [
            "https://github.com.evil.example/",
            &long,
            "http://192.168.0.1/",
        ] {
            assert!(
                matches!(visits.reading(unknown), Judged::Hold(_)),
                "{unknown}"
            );
        }
        assert!(matches!(visits.reading("file:///C:/x"), Judged::Refuse(_)));
    }

    #[test]
    fn the_browser_stays_where_the_user_sent_it() {
        let mut visits = Visits {
            named: "Look on github.com and https://www.bbc.co.uk/news what is new".into(),
            ..Visits::default()
        };
        let risky = ["delete".to_owned()];
        let judge = |visits: &Visits, tool: &str, input: Value| judge(tool, &input, visits, &risky);
        let go =
            |visits: &Visits, url: &str| judge(visits, "browser_navigate", json!({"url": url}));
        for url in [
            "https://github.com/a",
            "https://docs.github.com",
            "https://bbc.co.uk",
        ] {
            assert_eq!(go(&visits, url), Judged::Run, "{url}");
        }
        for url in [
            "https://evilgithub.com",
            "https://github.com.evil.io",
            "https://github.com@evil.io/x",
            "https://co.uk",
        ] {
            assert!(matches!(go(&visits, url), Judged::Hold(_)), "{url}");
        }
        for url in ["file:///C:/x", "javascript:alert(1)", ""] {
            assert!(matches!(go(&visits, url), Judged::Refuse(_)), "{url}");
        }
        visits.allow("https://evil.io/x");
        assert_eq!(go(&visits, "https://evil.io/y"), Judged::Run);

        let click = |label: &str| judge(&visits, "browser_click", json!({"element": label}));
        assert_eq!(click("Next page"), Judged::Run);
        assert!(matches!(click("Delete all"), Judged::Hold(_)));
        assert!(matches!(click("Buy now button"), Judged::Refuse(_)));
        assert!(matches!(click(""), Judged::Refuse(_)));
        let typed = |field: &str, submit: bool| {
            let input = json!({"element": field, "text": "x", "submit": submit});
            judge(&visits, "browser_type", input)
        };
        assert_eq!(typed("Search", false), Judged::Run);
        assert!(matches!(typed("Search", true), Judged::Hold(_)));
        assert!(matches!(typed("Password field", false), Judged::Refuse(_)));
        for tool in ["browser_evaluate", "browser_run_code_unsafe", "browser_new"] {
            assert!(matches!(judge(&visits, tool, json!({})), Judged::Refuse(_)));
        }
    }
}
