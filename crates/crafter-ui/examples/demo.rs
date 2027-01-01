//! The window with a pretend hive behind it: `cargo run -p crafter-ui --example demo`.
//!
//! Options: `play` starts the reference's scenario, `auto` lets it answer its own
//! approvals, `stream` sends 100 events a second, `lean` updates the window less often,
//! `light` starts in the light theme, `sidebar` with the sidebar open, `load` keeps the
//! window's thread busy between the 10th and the 20th second, `floating`, `tray` and `keep`
//! switch these on, `quick` opens only the quick bar, and `auto-orb`, `ultra`,
//! `high`, `balanced`, `lite` or `still` picks the orb.

#![allow(clippy::unwrap_used)] // A failure here should end the demo.

use std::sync::Arc;
use std::time::{Duration, Instant};

use crafter_core::clock::SystemClock;
use crafter_core::event::Event;
use crafter_core::preferences::{OrbTier, ThemeChoice, UiPreferences};
use crafter_fakes::FakeHive;
use crafter_ui::UiOptions;
use serde_json::json;
use slint::TimerMode;

fn main() {
    tracing_subscriber::fmt().init();
    let options: Vec<String> = std::env::args().skip(1).collect();
    let has = |name: &str| options.iter().any(|option| option == name);

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_time()
        .build()
        .unwrap();
    let _inside = runtime.enter();
    let hive = FakeHive::new(Arc::new(SystemClock), has("auto"), 1);
    if has("stream") {
        tokio::spawn(stream(hive.clone()));
    }
    if has("play") {
        hive.play();
    }
    let preferences = UiPreferences {
        theme: if has("light") {
            ThemeChoice::Light
        } else {
            ThemeChoice::Dark
        },
        sidebar_open: has("sidebar"),
        orb_tier: OrbTier::ALL
            .into_iter()
            .find(|tier| {
                has(if *tier == OrbTier::Auto {
                    "auto-orb"
                } else {
                    tier.id()
                })
            })
            .unwrap_or(OrbTier::Lite),
        floating_orb: has("floating"),
        tray: has("tray"),
        keep_running: has("keep"),
        ..UiPreferences::default()
    };
    let options = UiOptions {
        preferences,
        orb_ceiling: OrbTier::High,
        batches_per_second: if has("lean") { 5 } else { 10 },
        version: env!("CARGO_PKG_VERSION"),
        quick_bar_only: has("quick"),
        in_tray: false,
    };
    let _busy = has("load").then(busy_window);
    crafter_ui::run(Arc::new(hive), &options).unwrap();
}

/// Artificial load for the orb's governor.
fn busy_window() -> slint::Timer {
    let started = Instant::now();
    let timer = slint::Timer::default();
    timer.start(TimerMode::Repeated, Duration::from_millis(5), move || {
        if (10..20).contains(&started.elapsed().as_secs()) {
            std::thread::sleep(Duration::from_millis(70));
        }
    });
    timer
}

/// A busy hive: agents report, files change and Herald writes, 100 events a second.
async fn stream(hive: FakeHive) {
    let event = |kind: &str, payload: serde_json::Value| -> Event {
        serde_json::from_value(json!({ "type": kind, "payload": payload })).unwrap()
    };
    hive.publish(event(
        "chat.add",
        json!({"id": "stream", "kind": "text", "agent": "herald", "text": ""}),
    ));
    let mut tick = tokio::time::interval(Duration::from_millis(10));
    let mut i = 0_u64;
    loop {
        i += 1;
        tick.tick().await;
        hive.publish(match i % 4 {
            0 => event(
                "agent.upsert",
                json!({"id": "builder-1", "name": "Builder-1", "kind": "builder", "role": "Builder", "state": "working", "task": format!("Step {i}"), "progress": i % 100, "tokens": i * 10}),
            ),
            1 => event(
                "file.upsert",
                json!({"path": format!(r"D:\Uni\DSA\file-{}.cpp", i % 200), "state": if i % 8 == 1 { "in-use" } else { "done" }, "agent": "builder-1", "op": "edit", "zone": "green"}),
            ),
            2 if i % 2000 == 2 => event(
                "chat.patch",
                json!({"id": "stream", "patch": {"text": ""}}),
            ),
            _ => event("chat.append", json!({"id": "stream", "text": "word "})),
        });
    }
}
