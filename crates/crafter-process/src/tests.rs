use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Duration;

use tokio::io::AsyncReadExt;

use super::*;

fn cmd(args: &[&str]) -> Launch {
    let root = std::env::var_os("SYSTEMROOT").unwrap();
    Launch {
        program: PathBuf::from(root).join(r"System32\cmd.exe"),
        args: args.iter().map(OsString::from).collect(),
        cwd: std::env::temp_dir(),
        env: minimal_env(),
        limits: Limits::default(),
        low_priority: false,
    }
}

#[tokio::test]
async fn stopping_ends_the_programs_a_program_started() {
    // cmd starts a second cmd, which starts ping.
    let mut process = cmd(&["/c", "cmd", "/c", "ping -n 60 127.0.0.1"])
        .start()
        .unwrap();
    let mut most = 0;
    for _ in 0..50 {
        most = most.max(process.usage().unwrap().processes);
        if most >= 3 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(most >= 3, "only {most} programs were in the job");
    let job = process.job();
    let outcome = process.stop(Duration::from_millis(100)).await;
    assert_eq!(outcome, Stopped::Terminated);
    for _ in 0..50 {
        if job.usage().unwrap().processes == 0 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("programs were left behind");
}

#[tokio::test]
async fn a_program_sees_only_the_environment_it_was_given() {
    let mut launch = cmd(&["/d", "/c", "set"]);
    launch.env.push(("CRAFTER_TEST".into(), "yes & no".into()));
    let mut process = launch.start().unwrap();
    let mut out = String::new();
    let (_, stdout, _) = process.pipes();
    stdout.unwrap().read_to_string(&mut out).await.unwrap();
    assert!(process.wait().await.unwrap().success());
    assert!(out.contains("CRAFTER_TEST=yes & no"));
    // Cargo sets this for its tests, and it is not on the list.
    assert!(std::env::var_os("CARGO_MANIFEST_DIR").is_some());
    assert!(!out.contains("CARGO_MANIFEST_DIR"));
    assert_eq!(process.stop(Duration::ZERO).await, Stopped::AlreadyExited);
}

#[tokio::test]
async fn a_program_that_ends_with_its_input_stops_gracefully() {
    let mut process = cmd(&["/d", "/q"]).start().unwrap();
    let outcome = process.stop(Duration::from_secs(10)).await;
    assert_eq!(outcome, Stopped::Graceful);
}

#[tokio::test]
async fn a_job_allows_only_so_many_programs() {
    let mut launch = cmd(&["/d", "/c", "ping -n 1 127.0.0.1 && echo started"]);
    launch.limits.processes = Some(1);
    let mut process = launch.start().unwrap();
    let mut out = String::new();
    let (_, stdout, _) = process.pipes();
    stdout.unwrap().read_to_string(&mut out).await.unwrap();
    assert!(!out.contains("started"), "{out}");
}

#[test]
fn windows_tells_the_free_memory() {
    assert!(crate::free_memory().is_some_and(|free| free > 16 << 20));
}

#[test]
fn a_program_needs_its_full_path() {
    let mut launch = cmd(&[]);
    launch.program = "cmd.exe".into();
    assert!(launch.start().is_err());
}
