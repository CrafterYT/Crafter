//! Names that people know, for the names of programs.

const KNOWN: [(&str, &str); 26] = [
    ("applicationframehost", "Windows app"),
    ("chrome", "Google Chrome"),
    ("cmd", "Command Prompt"),
    ("code", "VS Code"),
    ("devenv", "Visual Studio"),
    ("discord", "Discord"),
    ("excel", "Excel"),
    ("explorer", "File Explorer"),
    ("firefox", "Firefox"),
    ("idea64", "IntelliJ IDEA"),
    ("msedge", "Microsoft Edge"),
    ("ms-teams", "Teams"),
    ("mspaint", "Paint"),
    ("notepad", "Notepad"),
    ("notepad++", "Notepad++"),
    ("obsidian", "Obsidian"),
    ("olk", "Outlook"),
    ("outlook", "Outlook"),
    ("powerpnt", "PowerPoint"),
    ("powershell", "PowerShell"),
    ("pwsh", "PowerShell"),
    ("pycharm64", "PyCharm"),
    ("spotify", "Spotify"),
    ("windowsterminal", "Windows Terminal"),
    ("winword", "Word"),
    ("zoom", "Zoom"),
];

/// Password managers and the like. The user can add more.
const PRIVATE: [&str; 9] = [
    "1password",
    "bitwarden",
    "dashlane",
    "enpass",
    "keepass",
    "keepassxc",
    "keeper",
    "lastpass",
    "nordpass",
];

/// `Code.exe` as "VS Code". `private` are more apps that are not named.
pub fn app_name(program: &str, private: &[String]) -> String {
    let stem = program.rsplit(['\\', '/']).next().unwrap_or(program);
    let stem = stem
        .strip_suffix(".exe")
        .or(stem.strip_suffix(".EXE"))
        .unwrap_or(stem);
    let lower = stem.to_lowercase();
    let is_it = |name: &str| lower == name.to_lowercase().trim_end_matches(".exe");
    if PRIVATE.iter().any(|name| lower.starts_with(name)) || private.iter().any(|name| is_it(name))
    {
        return "Private app".into();
    }
    if let Some((_, name)) = KNOWN.iter().find(|(known, _)| *known == lower) {
        return (*name).into();
    }
    let mut letters = stem.chars();
    let first = letters.next().into_iter().flat_map(char::to_uppercase);
    first.chain(letters).collect()
}
