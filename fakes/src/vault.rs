//! The demo's notes and zones, in real folders that exist only as long as the hive.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crafter_core::board::Board;
use crafter_core::bus::EventBus;
use crafter_core::clock::Clock;
use crafter_core::event::Zone;
use crafter_core::zones::ZonesCommand;
use crafter_memory::{Note, Options};
use crafter_permissions::Gate;
use tempfile::TempDir;

pub(crate) fn options(vault: PathBuf, folder: &TempDir) -> Options {
    Options {
        vault,
        subtree: "Hive".into(),
        id: String::new(),
        index: folder.path().join("index.db"),
        max_file_bytes: 1 << 20,
    }
}

/// Path inside the vault, and the note.
pub(crate) fn notes() -> Vec<(&'static str, Note)> {
    let note = |kind: &str, title: &str, summary: &str, tags: &[&str], body: &str| {
        Note::new(kind, title, summary)
            .with_list("tags", tags)
            .with("status", "active")
            .with_body(body)
    };
    vec![
        (
            "Hive/01-Memory/Self/style.md",
            note(
                "self",
                "Style",
                "How the user likes writing, code and explanations.",
                &["style", "writing"],
                "# Style\n\n## Facts\n\n- Short sentences, **no buzzwords** (added by you in Crafter)\n- Simple C++ over clever C++ (accepted from [[Hive/02-Projects/lost-and-found/Brief|Lost and Found]])\n- Explain the idea first, then the code\n\n## Notes\n\nCrafter changes this note only through proposals you accept. See also [[Self/profile]].\n",
            ),
        ),
        (
            "Hive/01-Memory/Self/profile.md",
            note(
                "self",
                "Profile",
                "A student who builds small tools.",
                &["self"],
                "# Profile\n\nStudies computer science.\n",
            ),
        ),
        (
            "Hive/01-Memory/Lessons/cpp/build/std17.md",
            note(
                "lesson",
                "Structured bindings need C++17",
                "g++ used an older standard. Add -std=c++17 to the build command.",
                &["cpp", "build"],
                "## Symptom\n\nThe build failed: *structured bindings only available with C++17*.\n\n## Resolution\n\n```sh\ng++ -std=c++17 main.cpp -o app\n```\n\n1. Change `scripts/test.ps1`\n2. Run the tests\n   - [x] unit\n   - [ ] manual\n\n## Verification\n\n| Test | Result |\n|---|---|\n| parser | **passed** |\n| search | passed |\n\n> Checked by reviewer-1.\n\nMore at [cppreference](https://en.cppreference.com/w/cpp/language/structured_binding). <b>HTML stays text.</b>\n",
            ),
        ),
        (
            "Hive/01-Memory/Decisions/lost-and-found/linear-search.md",
            note(
                "decision",
                "Search stays linear",
                "At most 200 items, so an index is not worth it.",
                &["search"],
                "## Decision\n\nA simple loop.\n",
            ),
        ),
        (
            "Hive/02-Projects/lost-and-found/Brief.md",
            note(
                "system",
                "Lost and Found",
                "A console program that matches lost items with found ones.",
                &["cpp"],
                "# Lost and Found\n\nDue in January. Lessons: [[std17]].\n",
            ),
        ),
        (
            "Hive/07-Conversations/2026/12/2026-12-21.md",
            note(
                "conversation",
                "21 December 2026",
                "Talked about the milestone and calculus practice.",
                &[],
                "## 18:31\n\n**You** hey herald, what's on today?\n\n**Herald** The milestone is due at 17:00.\n",
            ),
        ),
        (
            "Hive/08-Playbooks/university/assignment-report.md",
            note(
                "playbook",
                "Assignment report",
                "Turns a finished project into a report.",
                &["university"],
                "## When to use\n\nAfter the code works.\n",
            ),
        ),
    ]
}

/// Folders like those of the visual reference, with their zones.
#[allow(clippy::expect_used)] // Tests and demos only.
pub(crate) fn gate(folder: &Path, clock: Arc<dyn Clock>, bus: Arc<EventBus>) -> Gate {
    let (rules, grants) = (folder.join("permissions.json"), folder.join("grants.json"));
    let gate = Gate::open(
        rules,
        grants,
        &[folder.join("Crafter")],
        clock,
        Arc::new(Board::new(bus)),
    );
    for (path, zone) in [
        ("Notes", Zone::Green),
        ("Notes/Private", Zone::Red),
        ("Uni", Zone::Green),
        ("Uni/DSA/lost-and-found/docs", Zone::Yellow),
        ("Uni/DSA/old-submissions", Zone::Red),
        ("Downloads", Zone::Yellow),
    ] {
        let path = folder.join("PC").join(path);
        std::fs::create_dir_all(&path).expect("the demo's folders");
        let path = path.display().to_string();
        gate.handle(ZonesCommand::SetRule { path, zone })
            .expect("the demo's zones");
    }
    gate
}
