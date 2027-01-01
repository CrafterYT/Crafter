//! Rules for the whole code (build spec, section 34).

use std::path::{Path, PathBuf};

/// The code without examples, by its path in the repository.
fn sources() -> Vec<(String, String)> {
    fn walk(folder: &Path, found: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(folder).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() && entry.file_name() != "examples" {
                walk(&path, found);
            } else if path.extension().is_some_and(|kind| kind == "rs") {
                found.push(path);
            }
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut files = Vec::new();
    walk(&root.join("crates"), &mut files);
    walk(&root.join("bins"), &mut files);
    let read = |path: PathBuf| {
        let name = path.strip_prefix(root).unwrap().display().to_string();
        let text = std::fs::read_to_string(&path).unwrap();
        (name.replace('\\', "/"), text)
    };
    files.into_iter().map(read).collect()
}

/// Each of these talks to Windows. Nothing else may contain unsafe code.
const UNSAFE: [&str; 10] = [
    "crates/crafter-process/",
    "crates/crafter-bridge/",
    "crates/crafter-pc/",
    "crates/crafter-journal/",
    "crates/crafter-launch/",
    "crates/crafter-ui/src/orb/gl.rs",
    "crates/crafter-ui/src/windows/desktop.rs",
    "crates/crafter-app/src/hotkeys.rs",
    "crates/crafter-connect/src/secrets.rs",
    "crates/crafter-terminal/src/shells.rs",
];

#[test]
fn unsafe_code_stays_in_its_places_and_gives_its_reason() {
    let mut wrong = Vec::new();
    for (name, text) in sources() {
        let lines: Vec<_> = text.lines().collect();
        for (n, line) in lines.iter().enumerate() {
            let code = line.split("//").next().unwrap_or_default();
            if !code.contains("unsafe {") && !code.contains("unsafe impl") {
                continue;
            }
            if !UNSAFE.iter().any(|place| name.starts_with(place)) {
                wrong.push(format!("{name}:{} is no place for it", n + 1));
            }
            let before = &lines[n.saturating_sub(8)..=n];
            if !before.iter().any(|line| line.contains("SAFETY:")) {
                wrong.push(format!("{name}:{} gives no reason", n + 1));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn nothing_talks_to_the_network() {
    let words = [
        "TcpListener",
        "TcpStream",
        "UdpSocket",
        "WinHttp",
        "WinInet",
    ];
    let found: Vec<_> = sources()
        .into_iter()
        // The pretend model of the tests, on this PC only.
        .filter(|(name, _)| !name.ends_with("claude_code/rehearsal.rs"))
        .filter(|(_, text)| words.iter().any(|word| text.contains(word)))
        .map(|(name, _)| name)
        .collect();
    assert!(found.is_empty(), "{found:?}");
}
