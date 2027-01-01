//! The files that a session gets. The user's own settings are never touched.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::SessionSpec;

/// An approval waits as long as the user does. A day later nobody waits any more.
const HOOK_SECONDS: u32 = 24 * 60 * 60;

/// Settings with Crafter's hook on every tool. When the hook fails, the tool does not run.
pub fn settings(hook: &Path, deny: &[String]) -> Value {
    let run = |timeout: u32, on_failure: &str| {
        json!([{
            "matcher": "*",
            "hooks": [{
                "type": "command",
                "command": hook,
                "args": [],
                "timeout": timeout,
                "onFailure": on_failure,
            }],
        }])
    };
    json!({
        "hooks": {
            "PreToolUse": run(HOOK_SECONDS, "block"),
            "PostToolUse": run(10, "continue"),
            "PostToolUseFailure": run(10, "continue"),
        },
        "permissions": {"deny": deny},
        // Crafter keeps the memory, in the vault.
        "autoMemoryEnabled": false,
    })
}

/// Crafter's own server and the ones of this session. Tokens and keys stay in the
/// environment: the file only names them.
fn servers(mcp: &Path, others: &BTreeMap<String, Value>) -> Value {
    let mut all = others.clone();
    let own = json!({
        "command": mcp,
        "args": [],
        "env": {
            "CRAFTER_PIPE": "${CRAFTER_PIPE}",
            "CRAFTER_SESSION_TOKEN": "${CRAFTER_SESSION_TOKEN}",
        },
    });
    all.insert("crafter".into(), own);
    json!({"mcpServers": all})
}

pub(super) struct Files {
    pub settings: PathBuf,
    pub servers: PathBuf,
    pub instructions: PathBuf,
    pub log: PathBuf,
}

pub(super) fn write(
    folder: &Path,
    hook: &Path,
    mcp: &Path,
    spec: &SessionSpec,
) -> io::Result<Files> {
    std::fs::create_dir_all(folder)?;
    let files = Files {
        settings: folder.join("settings.json"),
        servers: folder.join("mcp.json"),
        instructions: folder.join("instructions.md"),
        log: folder.join("stream.jsonl"),
    };
    std::fs::write(&files.settings, settings(hook, &spec.deny).to_string())?;
    std::fs::write(&files.servers, servers(mcp, &spec.servers).to_string())?;
    std::fs::write(&files.instructions, &spec.instructions)?;
    if !spec.private {
        std::fs::write(folder.join("prompt.md"), &spec.prompt)?;
    }
    Ok(files)
}
