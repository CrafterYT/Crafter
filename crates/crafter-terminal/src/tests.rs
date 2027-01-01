use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use crafter_core::terminal::{Cell, Key, Modifiers, Screen, Select, ShellKind, Terminal};

use super::*;

struct Setup {
    tab: Tab,
    ended: mpsc::Receiver<Option<String>>,
    _dir: tempfile::TempDir,
}

const PLAIN: Modifiers = Modifiers {
    control: false,
    alt: false,
    shift: false,
};

fn open(kind: ShellKind) -> Setup {
    run(&find(kind).expect("this PC has the shell"))
}

fn run(program: &Program) -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let (told, ended) = mpsc::channel();
    let told = Box::new(move |title| drop(told.send(title)));
    let tab = Tab::open(program, dir.path(), &[], 200, told).unwrap();
    Setup {
        tab,
        ended,
        _dir: dir,
    }
}

fn text(screen: &Screen) -> String {
    let row = |row: &Vec<crafter_core::terminal::Run>| {
        let mut line = String::new();
        for run in row {
            line.extend(std::iter::repeat_n(
                ' ',
                run.col.saturating_sub(line.chars().count()),
            ));
            line += &run.text;
        }
        line
    };
    screen.rows.iter().map(row).collect::<Vec<_>>().join("\n")
}

impl Setup {
    fn until(&self, what: &str, done: impl Fn(&str) -> bool) -> String {
        let start = Instant::now();
        loop {
            let seen = text(&self.tab.screen());
            if done(&seen) {
                return seen;
            }
            assert!(
                start.elapsed() < Duration::from_secs(20),
                "no {what}:\n{seen}"
            );
            std::thread::sleep(Duration::from_millis(30));
        }
    }

    fn line(&self, text: &str) {
        self.tab.text(text, PLAIN);
        self.tab.key(Key::Enter, PLAIN);
    }
}

#[test]
fn powershell_runs_commands_and_follows_the_size() {
    let shell = open(ShellKind::Powershell);
    shell.until("prompt", |seen| seen.contains("PS "));
    shell
        .line("Write-Host -ForegroundColor Red ('ro' + 't'); 'gr' + [char]0xF6 + [char]0xDF + 'e'");
    shell.until("answer", |seen| {
        seen.contains("\nrot") && seen.contains("\ngröße")
    });
    let screen = shell.tab.screen();
    let red = screen
        .rows
        .iter()
        .flatten()
        .find(|run| run.text.trim() == "rot")
        .unwrap();
    assert_eq!(red.ink, 0xFF8F75);

    shell.tab.resize(61, 20);
    shell.line("$Host.UI.RawUI.WindowSize.Width");
    shell.until("new width", |seen| seen.contains("\n61"));
    assert_eq!(shell.tab.screen().rows.len(), 20);
}

#[test]
fn a_full_screen_program_works() {
    let shell = open(ShellKind::GitBash);
    shell.until("prompt", |seen| seen.contains("$"));
    shell.line("vim -u NONE -N note.txt");
    shell.until("vim", |seen| {
        seen.contains("note.txt") && seen.contains("\n~\n~")
    });
    assert!(shell.tab.busy());
    shell.tab.text("i", PLAIN);
    shell.tab.text("first", PLAIN);
    shell.tab.key(Key::Enter, PLAIN);
    shell.tab.text("second", PLAIN);
    shell.tab.key(Key::Home, PLAIN);
    shell.tab.text("the ", PLAIN);
    shell.tab.key(Key::Escape, PLAIN);
    std::thread::sleep(Duration::from_millis(300));
    shell.line(":wq");
    shell.until("the shell again", |seen| !seen.contains("\n~\n~"));
    shell.line("cat note.txt");
    shell.until("the file", |seen| seen.contains("\nfirst\nthe second\n"));
}

#[test]
fn a_flood_of_output_is_fast_and_keeps_only_the_history() {
    let shell = open(ShellKind::GitBash);
    shell.until("prompt", |seen| seen.contains("$"));
    let start = Instant::now();
    shell.line("seq 1 100000; echo do''ne");
    let mut slowest = Duration::ZERO;
    let mut pictures = 0;
    loop {
        let before = Instant::now();
        let screen = shell.tab.screen();
        slowest = slowest.max(before.elapsed());
        pictures += 1;
        if text(&screen).contains("\ndone") {
            assert_eq!(screen.history, 200);
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "{}",
            text(&screen)
        );
        std::thread::sleep(Duration::from_millis(16));
    }
    println!(
        "100,000 lines in {:?}, {pictures} pictures, the slowest took {slowest:?}",
        start.elapsed()
    );
    shell.tab.wheel(50, Cell::default());
    assert_eq!(shell.tab.screen().scrolled, 50);
    shell.tab.follow();
    assert_eq!(shell.tab.screen().scrolled, 0);
}

#[test]
fn text_can_be_selected() {
    let shell = open(ShellKind::Cmd);
    shell.until("prompt", |seen| seen.contains('>'));
    shell.line("cls & echo one two-three four");
    shell.until("text", |seen| seen.starts_with("one two-three four"));
    let at = |col, right| Cell { col, row: 0, right };
    shell.tab.select(at(4, false), Select::Letters);
    shell.tab.select_to(at(12, true));
    assert_eq!(shell.tab.selected().as_deref(), Some("two-three"));
    assert_eq!(shell.tab.selected(), None);
    shell.tab.select(at(1, false), Select::Words);
    assert_eq!(shell.tab.selected().as_deref(), Some("one"));
}

#[test]
fn closing_a_tab_ends_what_runs_in_it() {
    let shell = open(ShellKind::Cmd);
    shell.until("prompt", |seen| seen.contains('>'));
    assert!(!shell.tab.busy());
    shell.line("ping -n 60 127.0.0.1");
    shell.until("ping", |seen| seen.contains("127.0.0.1:"));
    assert!(shell.tab.busy());
    let Setup { tab, ended, _dir } = shell;
    let start = Instant::now();
    drop(tab);
    // The channel closes when the reading thread has let go of the shell.
    while ended.recv_timeout(Duration::from_secs(10)).is_ok() {}
    assert!(start.elapsed() < Duration::from_secs(9));
}

#[test]
fn the_end_of_a_shell_is_told() {
    let shell = open(ShellKind::Cmd);
    shell.until("prompt", |seen| seen.contains('>'));
    shell.line("exit");
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end {
        if let Ok(None) = shell.ended.recv_timeout(Duration::from_secs(1)) {
            return;
        }
    }
    panic!("the end was not told");
}

#[test]
fn a_program_cannot_touch_the_clipboard_or_send_a_long_title() {
    let shell = open(ShellKind::GitBash);
    shell.until("prompt", |seen| seen.contains("$"));
    // OSC 52 would set and read the clipboard, OSC 2 sets the title.
    shell.line(r"printf '\e]52;c;aGk=\a\e]52;c;?\a\e]2;%0200d\a' 7; echo sa''fe");
    shell.until("the end", |seen| seen.contains("\nsafe"));
    let titles: Vec<_> = shell.ended.try_iter().flatten().collect();
    assert!(titles.iter().all(|title| title.chars().count() <= 80));
}

#[test]
fn keys_and_pasted_text_are_sent_like_xterm() {
    use alacritty_terminal::term::TermMode;
    let held = |control, alt, shift| Modifiers {
        control,
        alt,
        shift,
    };
    let none = TermMode::NONE;
    assert_eq!(keys::key(Key::Up, PLAIN, none), b"\x1b[A");
    assert_eq!(keys::key(Key::Up, PLAIN, TermMode::APP_CURSOR), b"\x1bOA");
    assert_eq!(
        keys::key(Key::Left, held(true, false, false), none),
        b"\x1b[1;5D"
    );
    assert_eq!(keys::key(Key::Function(1), PLAIN, none), b"\x1bOP");
    assert_eq!(keys::key(Key::Function(5), PLAIN, none), b"\x1b[15~");
    assert_eq!(keys::key(Key::Function(6), PLAIN, none), b"\x1b[17~");
    assert_eq!(keys::key(Key::Function(12), PLAIN, none), b"\x1b[24~");
    assert_eq!(keys::text("c", held(true, false, false)), [3]);
    assert_eq!(keys::text("@", held(true, true, false)), b"@");
    assert_eq!(keys::text("b", held(false, true, false)), b"\x1bb");
    assert_eq!(keys::paste("a\r\nb\x1b[201~c\x03", none), b"a\rb[201~c");
    assert_eq!(
        keys::paste("a", TermMode::BRACKETED_PASTE),
        b"\x1b[200~a\x1b[201~"
    );
}

/// Claude Code draws its own interface. Run by hand, because it needs Claude Code.
#[test]
#[ignore = "needs Claude Code"]
fn claude_code_draws_in_a_tab() {
    let home = PathBuf::from(std::env::var_os("USERPROFILE").unwrap());
    let claude = Program {
        path: home.join(r".local\bin\claude.exe"),
        args: Vec::new(),
    };
    let shell = run(&claude);
    // In a folder it does not know it asks first. The test does not answer.
    let drawn = |seen: &str| seen.contains("Claude") || seen.contains("Trust this folder?");
    println!("{}", shell.until("Claude Code", drawn));
}
