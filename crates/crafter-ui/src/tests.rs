//! Tests of the whole window, drawn without a screen.
//!
//! Slint allows one event loop per process, so everything that needs a window is one test.

use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use crafter_core::clock::SystemClock;
use crafter_core::event::{Event, FileActivity, FileState, Zone};
use crafter_core::preferences::{OrbTier, UiPreferences};
use crafter_fakes::FakeHive;
use i_slint_backend_testing::{
    ElementHandle, MotionPreference, TestingBackend, TestingBackendOptions,
};
use slint::platform::{Key, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, LogicalSize, Model, SharedString};

use crate::UiOptions;
use crate::shell::{Shell, sleep};
use crate::slint_ui::{RowKind, Term, Theme, Ui};

fn with_window<F: Future<Output = ()> + 'static>(
    speed: u32,
    auto: bool,
    body: impl FnOnce(Rc<Shell>, FakeHive) -> F,
) {
    slint::platform::set_platform(Box::new(TestingBackend::new(TestingBackendOptions {
        mock_time: false,
        threading: true,
        renderer_name: Some("software".into()),
    })))
    .unwrap();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let _inside = runtime.enter();
    let hive = FakeHive::new(Arc::new(SystemClock), auto, speed);
    let preferences = UiPreferences {
        orb_tier: OrbTier::Lite,
        // Tests leave the real desktop alone.
        floating_orb: false,
        tray: false,
        ..UiPreferences::default()
    };
    let options = UiOptions {
        preferences,
        orb_ceiling: OrbTier::Lite,
        batches_per_second: 20,
        version: "0.0.0",
        quick_bar_only: false,
        in_tray: false,
    };
    let shell = Shell::new(Arc::new(hive.clone()), &options).unwrap();
    shell.show_window();
    let size = LogicalSize::new(1440.0, 900.0);
    shell.window().window().set_size(size);
    let body = body(shell, hive);
    slint::spawn_local(async move {
        sleep(Duration::from_millis(200)).await;
        body.await;
        slint::quit_event_loop().unwrap();
    })
    .unwrap();
    slint::run_event_loop_until_quit().unwrap();
}

async fn rest(ms: u64) {
    sleep(Duration::from_millis(ms)).await;
}

fn save(shell: &Shell, name: &str) {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/pictures");
    std::fs::create_dir_all(&folder).unwrap();
    let picture = shell.window().window().take_snapshot().unwrap();
    let file = std::fs::File::create(folder.join(format!("{name}.png"))).unwrap();
    let mut encoder = png::Encoder::new(file, picture.width(), picture.height());
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(picture.as_bytes()).unwrap();
}

fn press(shell: &Shell, keys: &[SharedString]) {
    let window = shell.window().window();
    for text in keys.iter().cloned() {
        window.dispatch_event(WindowEvent::KeyPressed { text });
    }
    for text in keys.iter().rev().cloned() {
        window.dispatch_event(WindowEvent::KeyReleased { text });
    }
}

/// Presses a button the way a screen reader does.
fn click(shell: &Shell, label: &str) {
    // A list makes its rows when it is drawn.
    shell.window().window().take_snapshot().unwrap();
    let mut found = ElementHandle::find_by_accessible_label(shell.window(), label);
    let button = found
        .next()
        .unwrap_or_else(|| panic!("no button {label:?}"));
    button.invoke_accessible_default_action();
}

async fn until(what: &str, done: impl Fn() -> bool) {
    for _ in 0..250 {
        if done() {
            return;
        }
        rest(20).await;
    }
    panic!("waited too long: {what}");
}

fn kinds(ui: &Ui) -> Vec<RowKind> {
    ui.get_thread().iter().map(|row| row.kind).collect()
}

#[test]
fn the_window() {
    with_window(20, false, |shell, hive| async move {
        starts_with_the_state_of_the_core(&shell);
        moves_between_pages(&shell).await;
        changes_its_colour(&shell).await;
        shows_names_as_they_are(&shell, &hive).await;
        formats_answers_and_calls_itself_what_the_user_likes(&shell, &hive).await;
        plays_the_scenario(&shell, &hive).await;
        completes_commands(&shell).await;
        lets_the_user_scroll_up(&shell).await;
        stops_and_resumes(&shell, &hive).await;
        stops_drawing_what_nobody_sees(&shell).await;
        shows_refusals(&shell).await;
        keeps_shortcuts_apart(&shell).await;
        launches_what_the_user_adds(&shell).await;
        opens_folders(&shell).await;
        answers_in_the_quick_bar(&shell).await;
        sets_zones(&shell).await;
        uses_the_terminal(&shell).await;
        reads_the_vault(&shell).await;
        connects_another_vault(&shell).await;
        shows_connections_and_other_agents(&shell, &hive).await;
        catches_up_after_falling_behind(&shell, &hive).await;
    });
}

/// As the core describes them.
fn connections_and_agents() -> Event {
    let state = serde_json::json!({
        "runtime": {"installed": true, "version": "2.1.358", "signedIn": false,
            "enforcement": "Hard", "selftest": [{"name": "Read", "ok": true}]},
        "sheet": [
            {"page": "pc", "kind": "switch", "id": "set:pc.hand", "name": "The Hand may use this PC",
                "note": "It pauses when you use the mouse.", "value": "false", "on": false},
            {"page": "pc", "kind": "field", "id": "set:pc.domains", "name": "Websites",
                "note": "Such as github.com.", "value": "github.com"},
            {"page": "pc", "kind": "danger", "id": "app-remove:music", "name": "music",
                "note": "C:\\Apps\\Player.exe", "value": "Remove"},
            {"page": "extensions", "kind": "danger", "id": "skill-remove:user:tidy", "name": "tidy",
                "note": "", "value": "Remove", "confirm": "The folder moves."},
            {"page": "performance", "kind": "profile", "id": "set:profile.active",
                "name": "Device profile", "note": "For weak PCs.", "value": "balanced"},
        ],
        "connections": [{"id": "mail", "label": "Mail", "on": true, "status": "On, 1 tools not decided",
            "target": "https://example.com/mcp", "keys": ["MAIL_KEY"],
            "tools": [{"name": "list_mail", "class": "read"}, {"name": "tidy_up", "class": "unclassified"}],
            "roles": [{"id": "herald", "label": "Herald", "on": true}, {"id": "hand", "label": "Hand", "on": false}]}],
        "otherAgents": [
            {"id": "codex", "label": "Codex", "company": "OpenAI", "status": "On", "on": true,
                "control": true, "program": "codex", "install": "", "terms": ""},
            {"id": "copilot", "label": "Copilot CLI", "company": "GitHub", "status": "Not set up",
                "on": false, "control": false, "program": "copilot", "install": "", "terms": ""},
            {"id": "vscode", "label": "VS Code Copilot Chat", "company": "GitHub",
                "status": "Not supported yet", "on": false, "control": false},
        ],
        "otherSessions": [
            {"id": "s1", "agent": "codex", "label": "Codex", "project": "app", "task": "Fix the login",
                "state": "ended", "last": "2026-12-25T10:00:00Z", "tokens": 12345, "ours": true, "goOn": true},
            {"id": "s2", "agent": "codex", "label": "Codex", "project": "", "task": "", "state": "unknown",
                "last": "2026-12-24T10:00:00Z", "tokens": null, "odd": true},
        ],
    });
    Event::StateLoad(serde_json::from_value(state).unwrap())
}

async fn shows_connections_and_other_agents(shell: &Shell, hive: &FakeHive) {
    let ui = shell.window().global::<Ui>();
    hive.publish(connections_and_agents());
    until("the rows", || ui.get_others().row_count() == 3).await;
    let sheet: Vec<_> = ui.get_sheet().iter().collect();
    let tidy = sheet.iter().find(|row| row.name == "tidy_up").unwrap();
    assert_eq!(
        (tidy.kind.as_str(), tidy.value.as_str()),
        ("class", "unclassified")
    );
    assert!(
        sheet
            .iter()
            .any(|row| row.page == "claude" && row.value == "Not signed in")
    );
    assert!(
        !sheet
            .iter()
            .any(|row| row.kind == "secret" && !row.value.is_empty())
    );
    let talks: Vec<_> = ui.get_other_talks().iter().collect();
    assert_eq!((talks[0].tokens.as_str(), talks[0].ours), ("12,345", true));
    assert_eq!(talks[1].task, "This version is not supported yet");
    assert_eq!(talks[1].tokens, "Not available");

    ui.invoke_go("settings".into());
    rest(300).await;
    click(shell, "Connections");
    rest(300).await;
    let is_there = |label: &str| {
        shell.window().window().take_snapshot().unwrap();
        ElementHandle::find_by_accessible_label(shell.window(), label)
            .next()
            .is_some()
    };
    assert!(is_there("What tidy_up does") && is_there("MAIL_KEY"));
    assert!(!is_there("The Hand may use this PC"));
    ui.invoke_sheet_do("skill-remove:user:tidy".into(), "".into());
    assert!(ui.get_confirm_open());
    assert_eq!(ui.get_question().body, "The folder moves.");
    ui.set_confirm_open(false);
    ui.invoke_go("agents".into());
    rest(300).await;
    click(shell, "Copilot CLI, Not set up");
    rest(200).await;
    click(shell, "Set up");
    rest(200).await;
    click(shell, "Next");
    click(shell, "Next");
    rest(200).await;
    assert_eq!(ui.get_other_step(), 2);
    assert!(is_there("Turn on"));
    click(shell, "Codex, On");
    rest(200).await;
    assert!(is_there("Continue Fix the login") && ui.get_other_setup().is_empty());
}

fn starts_with_the_state_of_the_core(shell: &Shell) {
    let ui = shell.window().global::<Ui>();
    assert_eq!(kinds(&ui), [RowKind::Text]);
    assert_eq!(ui.get_agents().row_data(0).unwrap().name, "King");
    assert_eq!(
        ui.get_agents().row_count(),
        6,
        "Herald has a lane of its own"
    );
    assert_eq!(ui.get_inbox().row_count(), 4);
    assert_eq!(ui.get_model(), "Claude Haiku");
    ui.invoke_set_target("hive".into());
    assert_eq!(ui.get_model(), "Claude Sonnet");
    ui.invoke_set_target("herald".into());
}

async fn moves_between_pages(shell: &Shell) {
    let ui = shell.window().global::<Ui>();
    let control: SharedString = Key::Control.into();
    for (key, page) in [
        ("3", "hive"),
        ("0", "zones"),
        (",", "settings"),
        ("1", "home"),
    ] {
        press(shell, &[control.clone(), key.into()]);
        assert_eq!(ui.get_page(), page);
    }
    press(shell, &[control.clone(), "k".into()]);
    assert!(ui.get_palette_open());
    ui.invoke_search("sched".into());
    let found = ui.get_found().row_data(0).unwrap();
    assert_eq!(found.id, "schedule");
    ui.invoke_run_found(found.id);
    assert_eq!(ui.get_page_title(), "Schedule");
    assert!(!ui.get_palette_open());

    ui.invoke_toggle_theme();
    let is_dark = || shell.window().global::<Theme>().get_dark();
    until("the light theme", || !is_dark()).await;
    ui.invoke_toggle_theme();
    until("the dark theme", is_dark).await;
}

async fn changes_its_colour(shell: &Shell) {
    let ui = shell.window().global::<Ui>();
    let theme = shell.window().global::<Theme>();
    let cherry = theme.get_cherry();
    for (page, colour) in [("home", "yellow"), ("settings", "green"), ("home", "blue")] {
        ui.invoke_go(page.into());
        ui.invoke_set_accent(colour.into());
        assert_eq!(theme.get_accent(), colour);
        assert_ne!(theme.get_cherry(), cherry);
        rest(400).await;
        save(shell, &format!("accent-{colour}"));
    }
    ui.invoke_set_accent("nonsense".into());
    assert_eq!(theme.get_accent(), "blue");
    ui.invoke_set_accent("cherry".into());
    assert_eq!(theme.get_cherry(), cherry);
}

async fn completes_commands(shell: &Shell) {
    let ui = shell.window().global::<Ui>();
    let down: SharedString = Key::DownArrow.into();
    let tab: SharedString = Key::Tab.into();
    ui.invoke_go("home".into());
    ui.invoke_go("chat".into());
    rest(100).await;
    press(shell, &["/".into()]);
    assert_eq!(ui.get_draft(), "/");
    let all = ui.get_slash();
    assert!(all.row_count() > 12);
    for _ in 0..12 {
        press(shell, std::slice::from_ref(&down));
    }
    rest(100).await;
    save(shell, "commands");
    press(shell, std::slice::from_ref(&tab));
    let twelfth = all.row_data(12).unwrap().id;
    assert_eq!(ui.get_draft(), format!("{twelfth} "));
    assert_eq!(ui.get_slash().row_count(), 0);

    ui.set_draft("".into());
    for key in ["/", "h", "a"] {
        press(shell, &[key.into()]);
    }
    press(shell, &[tab]);
    press(shell, &["x".into()]);
    assert_eq!(ui.get_draft(), "/hand x");
    ui.set_draft("".into());
    ui.invoke_typing("".into());
}

async fn lets_the_user_scroll_up(shell: &Shell) {
    let window = shell.window().window();
    let size = window.size().to_logical(window.scale_factor());
    let position = LogicalPosition::new(size.width / 2.0, size.height / 2.0);
    window.dispatch_event(WindowEvent::PointerMoved { position });
    let is_there = || {
        window.take_snapshot().unwrap();
        ElementHandle::find_by_accessible_label(shell.window(), "Jump to latest").count() > 0
    };
    assert!(!is_there());
    window.dispatch_event(WindowEvent::PointerScrolled {
        position,
        delta_x: 0.0,
        delta_y: 60.0,
    });
    rest(400).await;
    assert!(is_there(), "it went back down by itself");
    click(shell, "Jump to latest");
    rest(200).await;
    assert!(!is_there());
}

/// Names come from the disk and from other people. They must show as plain text.
async fn shows_names_as_they_are(shell: &Shell, hive: &FakeHive) {
    const NAME: &str = "<img src=x onerror=alert(1)>.md";
    let ui = shell.window().global::<Ui>();
    hive.publish(Event::FileUpsert(FileActivity {
        path: format!(r"D:\Uni\{NAME}"),
        state: FileState::InUse,
        agent: "scout".into(),
        op: "read".into(),
        bytes: None,
        zone: Zone::Green,
    }));
    until("the file", || ui.get_files().row_count() == 1).await;
    assert_eq!(ui.get_files().row_data(0).unwrap().name, NAME);
    ui.invoke_go("hive".into());
    let label = format!("{NAME}, In use, Green zone");
    // A list makes its rows when it is drawn.
    shell.window().window().take_snapshot().unwrap();
    until("the row", || {
        ElementHandle::find_by_accessible_label(shell.window(), &label).count() == 1
    })
    .await;
}

async fn formats_answers_and_calls_itself_what_the_user_likes(shell: &Shell, hive: &FakeHive) {
    let ui = shell.window().global::<Ui>();
    assert_eq!(ui.get_thread().row_data(0).unwrap().who, "Crafter");
    let answer = "Two sources say **`Rust 1.90`** is out:\n\n- [Release notes](https://example.com/a/very/long/address)\n- a line with `code`\n\n```\ncargo build\n```\n";
    let state = |name: &str| {
        let state = serde_json::json!({"assistant": name,
            "messages": [{"id": "m0", "kind": "text", "agent": "herald", "text": answer}]});
        Event::StateLoad(serde_json::from_value(state).unwrap())
    };
    hive.publish(state("Jarvis"));
    until("the new name", || ui.get_assistant() == "Jarvis").await;
    let row = ui.get_thread().row_data(0).unwrap();
    assert_eq!((row.who.as_str(), row.short.as_str()), ("Jarvis", "Ja"));
    let blocks: Vec<_> = row.blocks.iter().collect();
    let plain: Vec<_> = blocks
        .iter()
        .map(|b| (b.mark.as_str(), b.plain.as_str()))
        .collect();
    let expected = [
        ("", "Two sources say Rust 1.90 is out:"),
        ("•", "Release notes"),
        ("•", "a line with code"),
        ("", "cargo build"),
    ];
    assert_eq!(plain, expected);
    ui.invoke_go("chat".into());
    rest(300).await;
    save(shell, "chat-formatted");
    hive.publish(state("Crafter"));
    until("the old name", || ui.get_assistant() == "Crafter").await;
}

async fn plays_the_scenario(shell: &Shell, hive: &FakeHive) {
    let ui = shell.window().global::<Ui>();
    ui.invoke_go("chat".into());
    let play = hive.play();
    let first = || ui.get_waits().row_data(0).map(|row| row.id);
    for answer in ["Approve once", "Grant once", "Deny"] {
        until(answer, || ui.get_waiting() == 1).await;
        // The run is closed, and still shows what waits.
        assert!(kinds(&ui).contains(&RowKind::Card));
        assert!(
            !ui.get_thread()
                .iter()
                .any(|row| row.open && row.kind == RowKind::Run)
        );
        // The next request may come at once.
        let answered = first();
        click(shell, answer);
        until("the answer", || first() != answered).await;
    }
    play.await.unwrap();
    until("the end", || ui.get_phase() == "idle").await;

    let steps = ui.get_plan();
    assert_eq!(steps.row_count(), 5);
    assert!(steps.iter().all(|step| step.mark == "done"));
    assert!(ui.get_timeline().row_count() >= 8);
    assert!(!ui.get_run_active());

    let rows = ui.get_thread();
    let run = rows.iter().find(|row| row.kind == RowKind::Run).unwrap();
    assert_eq!((run.done, run.total, run.tag.as_str()), (5, 5, "Done"));
    let closed = rows.row_count();
    ui.invoke_toggle_run(run.run.clone());
    assert!(rows.row_count() > closed + 8);
    let results: Vec<_> = rows.iter().map(|row| row.result).collect();
    for result in ["Approved once", "Granted: once", "Denied"] {
        assert!(
            results.iter().any(|r| r == result),
            "{result} in {results:?}"
        );
    }
    assert!(
        kinds(&ui).contains(&RowKind::Segment),
        "Herald spoke in between"
    );
}

async fn stops_and_resumes(shell: &Shell, hive: &FakeHive) {
    let ui = shell.window().global::<Ui>();
    let _work = hive.play();
    until("an approval", || ui.get_waiting() == 1).await;
    let keys = [Key::Control, Key::Shift, Key::Backspace].map(SharedString::from);
    press(shell, &keys);
    assert!(ui.get_confirm_open(), "Stop all asks first");
    assert!(!ui.get_halted());
    ui.set_confirm_open(false);
    ui.invoke_confirmed();
    until("the stop", || ui.get_halted() && ui.get_waiting() == 0).await;
    assert!(!ui.get_run_active());
    ui.invoke_resume();
    until("the resume", || !ui.get_halted()).await;
}

async fn stops_drawing_what_nobody_sees(shell: &Shell) {
    let ui = shell.window().global::<Ui>();
    let drawn = async || {
        let before = shell.stats().1.frames;
        rest(300).await;
        shell.stats().1.frames - before
    };
    ui.invoke_go("home".into());
    assert!(drawn().await > 2);
    ui.invoke_go("hive".into());
    assert_eq!(drawn().await, 0, "no orb on the Hive page");
    ui.invoke_go("home".into());
    ui.invoke_window_changed(true);
    assert_eq!(drawn().await, 0, "no orb while minimised");
    ui.invoke_window_changed(false);
    assert!(drawn().await > 2);

    ui.invoke_set_reduced_motion(true);
    assert_eq!(ui.get_orb_actual(), "Still");
    assert_eq!(drawn().await, 0);
    ui.invoke_set_reduced_motion(false);
    assert_eq!(ui.get_orb_actual(), "Lite");
    // Windows' own switch counts too.
    i_slint_backend_testing::set_motion_preference(MotionPreference::Reduced);
    ui.invoke_go("home".into());
    assert_eq!(ui.get_orb_actual(), "Still");
    i_slint_backend_testing::set_motion_preference(MotionPreference::NoPreference);
    ui.invoke_go("home".into());
    assert_eq!(ui.get_orb_actual(), "Lite");
}

async fn shows_refusals(shell: &Shell) {
    let ui = shell.window().global::<Ui>();
    ui.invoke_send("/play nothing".into(), "herald".into());
    until("a message", || ui.get_toasts().row_count() == 1).await;
    let toast = ui.get_toasts().row_data(0).unwrap();
    assert!(
        toast.text.contains("not part of the demo"),
        "{}",
        toast.text
    );
    until("it goes away", || ui.get_toasts().row_count() == 0).await;
}

fn last_toast(ui: &Ui) -> SharedString {
    let toasts = ui.get_toasts();
    let last = toasts.row_count().checked_sub(1);
    last.and_then(|last| toasts.row_data(last))
        .map(|toast| toast.text)
        .unwrap_or_default()
}

async fn keeps_shortcuts_apart(shell: &Shell) {
    let ui = shell.window().global::<Ui>();
    let [control, alt, escape]: [SharedString; 3] =
        [Key::Control.into(), Key::Alt.into(), Key::Escape.into()];
    let tile = |id: &str| {
        let groups = ui.get_launch();
        let mut tiles = groups
            .iter()
            .flat_map(|g| g.tiles.iter().collect::<Vec<_>>());
        tiles.find(|tile| tile.id == id).unwrap()
    };
    let bind = |id: &str| ui.get_keybinds().iter().find(|b| b.action == id).unwrap();

    ui.invoke_go("launch".into());
    click(shell, "Shortcut of Visual Studio: Add shortcut");
    assert_eq!(ui.get_recording(), "a1");
    // Taken by a Launch item, then by an action. It keeps listening.
    press(shell, &[control.clone(), alt.clone(), "v".into()]);
    until("the first clash", || last_toast(&ui).contains("VS Code")).await;
    press(shell, &[control.clone(), "k".into()]);
    until("the second clash", || last_toast(&ui).contains("search")).await;
    assert!(
        !ui.get_palette_open(),
        "the keys were meant for the shortcut"
    );
    assert_eq!(
        (ui.get_recording().as_str(), tile("a1").keys.as_str()),
        ("a1", "")
    );
    press(shell, &[escape]);
    assert_eq!(ui.get_recording(), "");

    ui.invoke_record("a1".into());
    press(shell, &[control.clone(), alt.clone(), "9".into()]);
    until("the shortcut", || tile("a1").keys == "Ctrl+Alt+9").await;
    until("the end of recording", || ui.get_recording() == "").await;
    ui.invoke_set_global("a1".into(), true);
    until("it works anywhere", || tile("a1").global).await;
    ui.invoke_clear_keys("a1".into());
    until("no shortcut", || tile("a1").keys.is_empty()).await;

    ui.invoke_record("sidebar".into());
    press(shell, &[control.clone(), alt.clone(), "s".into()]);
    until("the changed action", || bind("sidebar").changed).await;
    let was_open = ui.get_sidebar_open();
    press(shell, &[control.clone(), alt, "s".into()]);
    assert_ne!(ui.get_sidebar_open(), was_open);
    press(shell, &[control.clone(), "b".into()]);
    assert_ne!(ui.get_sidebar_open(), was_open, "the old keys do nothing");
    ui.invoke_reset_keys("".into());
    until("the default", || !bind("sidebar").changed).await;
    press(shell, &[control, "b".into()]);
    assert_eq!(ui.get_sidebar_open(), was_open);
}

async fn launches_what_the_user_adds(shell: &Shell) {
    let ui = shell.window().global::<Ui>();
    let names = |kind: &str| -> Vec<String> {
        let groups = ui.get_launch();
        let group = groups.iter().find(|group| group.kind == kind);
        group.map_or(Vec::new(), |g| {
            g.tiles.iter().map(|t| t.name.into()).collect()
        })
    };
    ui.invoke_go("launch".into());
    click(shell, "Add");
    click(shell, "Save");
    until("a refusal", || last_toast(&ui).contains("name")).await;
    assert!(ui.get_form_open(), "what the user typed stays");
    ui.set_form_kind("website".into());
    ui.set_form_name("Slint".into());
    ui.set_form_target("slint.dev".into());
    click(shell, "Save");
    until("the website", || names("website") == ["GitHub", "Slint"]).await;
    assert!(!ui.get_form_open());

    click(shell, "Add");
    ui.set_form_kind("workspace".into());
    ui.set_form_name("Evening".into());
    let picks: Vec<_> = ui.get_form_picks().iter().collect();
    let id = |name: &str| {
        picks
            .iter()
            .find(|pick| pick.name == name)
            .unwrap()
            .id
            .clone()
    };
    for name in ["Obsidian", "GitHub", "Slint"] {
        ui.invoke_toggle_pick(id(name));
    }
    // The first one goes, and the others move up.
    ui.invoke_toggle_pick(id("Obsidian"));
    click(shell, "Save");
    until("the workspace", || names("workspace").len() == 3).await;
    let group = ui
        .get_launch()
        .iter()
        .find(|g| g.kind == "workspace")
        .unwrap();
    let evening = group.tiles.iter().find(|t| t.name == "Evening").unwrap();
    assert_eq!(evening.target, "GitHub + Slint");

    ui.invoke_run_item("c1".into());
    assert!(ui.get_confirm_open(), "this one asks first");
    assert_eq!(ui.get_question().title, "Run Build and test?");
    click(shell, "Cancel");
    assert!(!ui.get_confirm_open());
    click(shell, "Remove Evening");
    until("it is gone", || names("workspace").len() == 2).await;
}

async fn opens_folders(shell: &Rc<Shell>) {
    let ui = shell.window().global::<Ui>();
    shell.open_folder(r"D:\Uni\no such folder".into());
    until("a refusal", || last_toast(&ui).contains("does not exist")).await;
    assert_eq!(ui.get_project(), "");
    shell.open_folder(env!("CARGO_MANIFEST_DIR").into());
    until("the folder", || ui.get_project() == "crafter-ui").await;
    until("the first recent one", || {
        ui.get_recents().row_data(0).unwrap().path == env!("CARGO_MANIFEST_DIR")
    })
    .await;
}

async fn answers_in_the_quick_bar(shell: &Rc<Shell>) {
    shell.toggle_quick_bar(false);
    let known = shell.beside.quick_bar.borrow().clone();
    let bar = known.unwrap();
    assert!(bar.is_open());
    bar.window().invoke_edited("github".into());
    assert_eq!(bar.window().get_found().row_data(0).unwrap().note, "Launch");
    bar.window().invoke_send("Hello".into(), "herald".into());
    assert!(bar.window().get_waiting());
    until("Herald's answer", || !bar.window().get_reply().is_empty()).await;
    bar.window().invoke_send("Buy milk".into(), "inbox".into());
    until("a line about it", || {
        bar.window().get_notice().contains("inbox")
    })
    .await;
    shell.toggle_quick_bar(false);
    assert!(!bar.is_open());
}

/// More events at once than the queue holds: the window asks for the whole state again.
async fn uses_the_terminal(shell: &Rc<Shell>) {
    let ui = shell.window().global::<Ui>();
    let term = shell.window().global::<Term>();
    let active = WindowEvent::WindowActiveChanged(true);
    shell.window().window().dispatch_event(active);
    ui.invoke_go("home".into());
    press(shell, &[Key::Control.into(), "t".into()]);
    assert_eq!(ui.get_page(), "chat");
    assert!(term.get_open());
    until("the output", || term.get_output().row_count() > 10).await;
    assert_eq!(term.get_agents().row_count(), 4);
    term.set_agent("scout".into());
    term.invoke_filter();
    assert_eq!(term.get_output().row_count(), 3);
    term.set_agent("".into());
    term.set_search("RECORD {".into());
    term.invoke_filter();
    assert_eq!(term.get_output().row_count(), 1);
    term.set_search("".into());
    term.invoke_filter();
    save(shell, "terminal-output");

    // A shell takes the keyboard at once, and Ctrl+K with it.
    term.invoke_new_tab("powershell".into());
    until("the shell", || term.get_rows().row_count() == 2).await;
    // The shell appears when the window is drawn.
    shell.window().window().take_snapshot().unwrap();
    until("the keyboard", || term.get_typing()).await;
    press(shell, &["d".into()]);
    press(shell, &["i".into()]);
    press(shell, &["r".into()]);
    let line = |index| {
        let row = term.get_rows().row_data(index).unwrap();
        row.runs
            .iter()
            .map(|run| run.text.to_string())
            .collect::<String>()
    };
    until("what was typed", || line(1).ends_with("> dir")).await;
    press(shell, &[Key::Control.into(), "k".into()]);
    assert!(!ui.get_palette_open());
    until("Ctrl+K in the shell", || line(1).ends_with("> dirk")).await;
    save(shell, "terminal-shell");

    // Several lines and a busy tab ask first.
    term.invoke_pasted("one\ntwo\n".into());
    assert!(ui.get_confirm_open());
    ui.set_confirm_open(false);
    assert!(line(1).ends_with("> dirk"));
    let id = term.get_tab();
    term.invoke_close_tab(id);
    assert!(ui.get_confirm_open());
    ui.set_confirm_open(false);
    ui.invoke_confirmed();
    until("the tab to close", || term.get_tabs().row_count() == 0).await;
    assert_eq!(term.get_tab(), "");
    press(shell, &[Key::Control.into(), "t".into()]);
    assert!(!term.get_open());
    ui.invoke_go("home".into());
}

async fn sets_zones(shell: &Shell) {
    let ui = shell.window().global::<Ui>();
    ui.invoke_go("zones".into());
    let row = |name: &str| ui.get_zone_rows().iter().find(|r| r.name == name);
    until("the way to each rule", || row("old-submissions").is_some()).await;
    let docs = row("docs").unwrap();
    assert!(docs.own && docs.zone == "yellow");
    let project = row("lost-and-found").unwrap();
    assert!(!project.own && project.zone == "green" && project.source.contains("Uni"));

    // Its light may be below the edge of the list.
    ui.invoke_set_zone(project.path.clone(), "red".into());
    until("a rule of its own", || row("lost-and-found").unwrap().own).await;
    assert_eq!(row("lost-and-found").unwrap().zone, "red");
    ui.invoke_see_zone(project.path.clone());
    until("the inspector", || ui.get_zone_seen().path == project.path).await;
    click(shell, "Remove this rule");
    until("it follows again", || ui.get_zone_seen().zone == "green").await;

    ui.invoke_test_path("D:\\a\\..".into());
    until("an answer", || !ui.get_zone_tested().source.is_empty()).await;
    ui.invoke_test_path("NUL".into());
    until("a refusal", || {
        ui.get_zone_tested().source.contains("stays locked")
    })
    .await;

    // A whole drive is asked about first.
    ui.invoke_set_zone("C:\\".into(), "green".into());
    until("a question", || ui.get_confirm_open()).await;
    assert!(ui.get_question().body.contains("run anything"));
    ui.set_confirm_open(false);
    rest(50).await;
    ui.invoke_see_zone("C:\\".into());
    until("the drive", || ui.get_zone_seen().path == "C:\\").await;
    assert_eq!(ui.get_zone_seen().zone, "red");

    ui.invoke_set_zone_policy("red-read-only".into(), false);
    until("the switch", || !ui.get_zone_policy().red_read_only).await;
    assert!(ui.get_zone_rules().contains("\"redGrantsReadOnly\": false"));
}

async fn reads_the_vault(shell: &Shell) {
    let ui = shell.window().global::<Ui>();
    ui.invoke_go("vault".into());
    assert!(ui.get_vault_connected());
    let names = || -> Vec<_> { ui.get_vault_rows().iter().map(|r| r.name).collect() };
    until("the top folders", || names().contains(&"01-Memory".into())).await;
    click(shell, "01-Memory");
    until("a folder opens", || names().contains(&"Self".into())).await;
    click(shell, "01-Memory");
    until("a folder closes", || !names().contains(&"Self".into())).await;

    ui.invoke_search_notes("c++17 buil".into());
    until("matches", || ui.get_vault_hits().row_count() > 0).await;
    assert!(ui.get_vault_timing().contains("match"));
    click(shell, "Structured bindings need C++17");
    until("a note", || ui.get_note().kind == "lesson").await;
    let kinds: Vec<_> = ui.get_note_blocks().iter().map(|b| b.kind).collect();
    for kind in ["heading", "text", "code", "row"] {
        assert!(kinds.contains(&kind.into()), "{kind}");
    }
    // The tree shows where the note is, six levels down.
    ui.invoke_search_notes("".into());
    until("the way to it", || names().contains(&"std17.md".into())).await;

    ui.invoke_open_note("Self/style".into());
    until("a wikilink's note", || ui.get_note().title == "Style").await;
    ui.invoke_follow_link("0".into());
    until("a link in a note", || {
        ui.get_note().title == "Lost and Found"
    })
    .await;
    ui.invoke_open_note("nowhere".into());
    until("a refusal", || last_toast(&ui).contains("There is no note")).await;
    assert_eq!(ui.get_note().title, "Lost and Found");
}

async fn connects_another_vault(shell: &Shell) {
    let ui = shell.window().global::<Ui>();
    let folder = tempfile::tempdir().unwrap();
    std::fs::create_dir(folder.path().join("Hive")).unwrap();
    std::fs::write(folder.path().join("Hive/mine.md"), "# Mine").unwrap();
    ui.invoke_change_vault();
    ui.set_vault_path("D:\\nowhere at all".into());
    click(shell, "Check");
    until("no such folder", || !ui.get_vault_setup().error.is_empty()).await;
    ui.set_vault_path(folder.path().display().to_string().into());
    click(shell, "Check");
    until("a plan", || ui.get_vault_setup().checked).await;
    let setup = ui.get_vault_setup();
    assert!(setup.taken && !setup.obsidian && setup.creates.row_count() > 20);
    assert!(
        !folder.path().join("Hive/01-Memory").exists(),
        "asked first"
    );
    click(shell, "Use this folder");
    let names = || -> Vec<_> { ui.get_vault_rows().iter().map(|r| r.name).collect() };
    until("the new vault", || names().contains(&"mine.md".into())).await;
    assert!(ui.get_vault_connected());
    assert_eq!(ui.get_note().title, "");
}

async fn catches_up_after_falling_behind(shell: &Shell, hive: &FakeHive) {
    let ui = shell.window().global::<Ui>();
    let rows = ui.get_thread().row_count();
    // The core was never halted. Only a reload can tell the window so.
    hive.publish(Event::Halt { halted: true });
    until("the wrong event", || ui.get_halted()).await;
    for i in 0..3000 {
        hive.publish(Event::ChatRemove {
            id: format!("nothing-{i}").as_str().into(),
        });
    }
    until("the reload", || !ui.get_halted()).await;
    assert_eq!(ui.get_thread().row_count(), rows);
}

const PAGES: [&str; 13] = [
    "home",
    "chat",
    "hive",
    "inbox",
    "you",
    "playbooks",
    "schedule",
    "journal",
    "vault",
    "zones",
    "launch",
    "agents",
    "settings",
];

/// Run with `cargo test -p crafter-ui --lib pictures -- --ignored`, then look at
/// `target/pictures` beside the reference.
#[test]
#[ignore = "writes pictures for people to look at"]
fn pictures() {
    with_window(12, true, |shell, hive| async move {
        let ui = shell.window().global::<Ui>();
        for (width, height) in [(1440, 900), (1280, 800), (1366, 768)] {
            let size = LogicalSize::new(width as f32, height as f32);
            shell.window().window().set_size(size);
            for theme in ["dark", "light"] {
                ui.invoke_set_theme(theme.into());
                for page in PAGES {
                    // The smaller sizes matter only where the layout changes.
                    if width != 1440 && !["home", "chat", "hive"].contains(&page) {
                        continue;
                    }
                    ui.invoke_go(page.into());
                    rest(500).await;
                    save(&shell, &format!("{width}-{theme}-{page}"));
                }
            }
        }
        shell
            .window()
            .window()
            .set_size(LogicalSize::new(1440.0, 900.0));
        hive.play().await.unwrap();
        ui.invoke_toggle_run("run-142".into());
        for theme in ["dark", "light"] {
            ui.invoke_set_theme(theme.into());
            for page in ["home", "chat", "hive"] {
                ui.invoke_go(page.into());
                rest(500).await;
                save(&shell, &format!("played-{theme}-{page}"));
            }
        }
        ui.invoke_set_theme("dark".into());
        ui.invoke_go("launch".into());
        for kind in ["app", "command", "workspace"] {
            ui.invoke_edit_item("".into());
            ui.set_form_kind(kind.into());
            rest(300).await;
            save(&shell, &format!("form-{kind}"));
        }
        ui.set_form_open(false);
        ui.invoke_go("zones".into());
        rest(900).await;
        if let Some(row) = ui.get_zone_rows().iter().find(|r| r.name == "docs") {
            ui.invoke_see_zone(row.path);
        }
        ui.invoke_test_path("D:\\nothing\\here".into());
        rest(600).await;
        save(&shell, "zones-dark");
        ui.invoke_set_theme("light".into());
        rest(300).await;
        save(&shell, "zones-light");
        ui.invoke_set_theme("dark".into());
        ui.invoke_open_note("std17".into());
        rest(600).await;
        save(&shell, "vault-dark");
        ui.invoke_set_theme("light".into());
        ui.invoke_open_note("Self/style".into());
        ui.invoke_search_notes("build".into());
        rest(600).await;
        save(&shell, "vault-light");
        ui.invoke_set_theme("dark".into());
        ui.invoke_change_vault();
        ui.set_vault_path(std::env::temp_dir().display().to_string().into());
        ui.invoke_check_vault();
        rest(600).await;
        save(&shell, "vault-connect");
        ui.invoke_go("launch".into());
        ui.invoke_record("a1".into());
        shell
            .window()
            .window()
            .set_size(LogicalSize::new(1000.0, 640.0));
        rest(300).await;
        save(&shell, "narrow-launch");
        ui.invoke_go("settings".into());
        rest(300).await;
        for section in ["Keybinds", "Folders and Windows", "Background"] {
            click(&shell, section);
            rest(300).await;
            save(&shell, &format!("settings-{section}"));
        }
    });
}

/// The same way: `--lib pictures_of_connections -- --ignored`.
#[test]
#[ignore = "writes pictures for people to look at"]
fn pictures_of_connections_and_agents() {
    with_window(12, false, |shell, hive| async move {
        let ui = shell.window().global::<Ui>();
        hive.publish(connections_and_agents());
        rest(300).await;
        ui.invoke_go("settings".into());
        for section in [
            "Connections",
            "PC and browser",
            "Performance",
            "Claude Code",
        ] {
            rest(200).await;
            click(&shell, section);
            rest(300).await;
            save(&shell, &format!("new-{section}"));
        }
        ui.invoke_go("agents".into());
        rest(300).await;
        save(&shell, "new-agents");
        click(&shell, "Codex, On");
        rest(300).await;
        save(&shell, "new-agents-codex");
        ui.invoke_set_theme("light".into());
        click(&shell, "Copilot CLI, Not set up");
        rest(200).await;
        click(&shell, "Set up");
        rest(200).await;
        click(&shell, "Next");
        click(&shell, "Next");
        rest(300).await;
        save(&shell, "new-agents-setup");
    });
}
