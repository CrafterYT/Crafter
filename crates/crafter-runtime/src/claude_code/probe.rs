//! Is Claude Code here, is it new enough, and is somebody signed in? Asks Claude Code itself
//! and never looks at its files.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crafter_process::{Launch, Limits, minimal_env};
use tokio::io::AsyncReadExt;

/// What every session is started with. An older version lacks some of it.
const NEEDED: [&str; 11] = [
    "--append-system-prompt",
    "--effort",
    "--include-partial-messages",
    "--input-format",
    "--mcp-config",
    "--output-format",
    "--permission-mode",
    "--restricted",
    "--settings",
    "--strict-mcp-config",
    "--tools",
];
/// The first version that keeps a tool from running when its hook fails.
const OLDEST: [u32; 3] = [2, 1, 295];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
    pub version: Option<String>,
    pub signed_in: bool,
    /// Why Crafter cannot use it.
    pub problem: Option<String>,
}

/// `claude.exe` where its installer puts it, or on the PATH.
pub fn find() -> Option<PathBuf> {
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from);
    let installed = home.map(|home| home.join(r".local\bin"));
    let path = std::env::var_os("PATH").unwrap_or_default();
    installed
        .into_iter()
        .chain(std::env::split_paths(&path))
        .map(|folder| folder.join("claude.exe"))
        .find(|program| program.is_absolute() && program.is_file())
}

pub async fn look(program: &Path) -> Found {
    let ask = |args: &'static [&'static str]| run(program, args);
    let (version, help, auth) = tokio::join!(
        ask(&["--version"]),
        ask(&["--help"]),
        ask(&["auth", "status"])
    );
    let Some(version) = version
        .as_deref()
        .and_then(|text| text.split_whitespace().next())
    else {
        return Found {
            problem: Some("Claude Code does not start.".into()),
            ..Found::default()
        };
    };
    let help = help.unwrap_or_default();
    let missing = NEEDED.iter().find(|flag| !help.contains(**flag));
    let problem = if !is_new_enough(version) {
        Some(format!(
            "Claude Code {version} is too old. Run `claude update`."
        ))
    } else {
        missing.map(|flag| format!("This Claude Code does not know {flag}."))
    };
    let auth = auth.and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
    Found {
        version: Some(version.to_owned()),
        signed_in: auth.is_some_and(|auth| auth["loggedIn"] == true),
        problem,
    }
}

fn is_new_enough(version: &str) -> bool {
    let mut parts = version.split('.').map(|part| part.parse().unwrap_or(0));
    [0; 3].map(|_| parts.next().unwrap_or(0)) >= OLDEST
}

/// What a command of Claude Code writes, such as `plugin list`.
pub async fn run(program: &Path, args: &[&str]) -> Option<String> {
    let launch = Launch {
        program: program.to_owned(),
        args: args.iter().map(OsString::from).collect(),
        cwd: std::env::temp_dir(),
        env: minimal_env(),
        limits: Limits::default(),
        low_priority: false,
    };
    let mut process = launch.start().ok()?;
    let (stdin, stdout, _stderr) = process.pipes();
    drop(stdin);
    let mut text = String::new();
    let read = stdout?;
    // `auth status` exits with 1 when nobody is signed in, so the text counts.
    let read = tokio::time::timeout(Duration::from_secs(120), async {
        read.take(1 << 20).read_to_string(&mut text).await
    });
    let done = matches!(read.await, Ok(Ok(_)));
    process.stop(Duration::from_millis(500)).await;
    done.then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_compared_by_number() {
        assert!(is_new_enough("2.1.295"));
        assert!(is_new_enough("2.10.0"));
        assert!(!is_new_enough("2.1.99"));
        assert!(!is_new_enough("1.9.999"));
        assert!(!is_new_enough("nonsense"));
    }
}
