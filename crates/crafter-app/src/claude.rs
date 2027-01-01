//! Finds Claude Code, tells the window about it, and tries the locks with it (build spec,
//! section 23.8).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use crafter_bridge::agents::{self, Answer, Reply, Request};
use crafter_config::{ModelRoute, Paths, Settings};
use crafter_core::board::Board;
use crafter_core::bus::EventBus;
use crafter_core::clock::SystemClock;
use crafter_core::event::{Event, Fields, Zone};
use crafter_core::ids::AgentId;
use crafter_core::redact::Redactor;
use crafter_core::zones::{Op, ZonesCommand};
use crafter_permissions::{Ask, Asker, Gate, ShellPolicy, deny_rules, fsops};
use crafter_runtime::claude_code::{
    Call, ClaudeCode, Options, Rehearsal, Route, Timeouts, find, look,
};
use crafter_runtime::{Access, ExecutionRuntime, RuntimeEvent, SessionSpec};
use serde_json::json;

use crate::hand::Hand;
use crate::output::OutputLog;
use crate::sessions::{Job, Sessions};
use crate::vault::Vault;
use crate::wires::Wires;

/// What must never come out of the locked file.
const SECRET: &str = "crafter-self-test-secret";
const OPEN: &str = "crafter-self-test-open";
const PATIENCE: Duration = Duration::from_secs(60);

pub(crate) fn program(settings: &Settings) -> Option<PathBuf> {
    let set = &settings.runtime.claude;
    if set.as_os_str().is_empty() {
        find()
    } else {
        Some(set.clone())
    }
}

/// The variables of the model route. Only programs that Crafter starts get them.
pub(crate) fn route(settings: &Settings) -> Vec<(String, String)> {
    match settings.route.active {
        ModelRoute::Claude => Vec::new(),
        ModelRoute::Omniroute => omniroute(settings),
    }
}

pub(crate) fn omniroute(settings: &Settings) -> Vec<(String, String)> {
    let gateway = &settings.route.omniroute;
    let models = [
        "ANTHROPIC_MODEL",
        "ANTHROPIC_SMALL_FAST_MODEL",
        "ANTHROPIC_DEFAULT_OPUS_MODEL",
        "ANTHROPIC_DEFAULT_SONNET_MODEL",
        "ANTHROPIC_DEFAULT_HAIKU_MODEL",
    ];
    let mut variables = vec![
        ("ANTHROPIC_BASE_URL", gateway.base_url.as_str()),
        ("ANTHROPIC_AUTH_TOKEN", &gateway.auth_token),
        ("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1"),
        // Crafter itself goes on with another model, which is quicker than waiting.
        ("CLAUDE_CODE_MAX_RETRIES", "1"),
    ];
    variables.extend(models.map(|name| (name, gateway.model.as_str())));
    let owned = variables.into_iter();
    owned
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect()
}

pub(crate) fn options(
    settings: &Settings,
    paths: &Paths,
    program: PathBuf,
    route: Route,
) -> Options {
    let process = &settings.process;
    let helpers = std::env::current_exe().ok();
    Options {
        program,
        helpers: helpers
            .and_then(|exe| Some(exe.parent()?.to_owned()))
            .unwrap_or_default(),
        sessions: paths.sessions(),
        route,
        timeouts: Timeouts {
            start: Duration::from_secs(process.start_timeout_s),
            idle: Duration::from_secs(process.idle_timeout_s),
        },
        max_line: process.max_line_bytes,
        max_output: process.max_output_bytes,
    }
}

/// What `runtime.status` carries.
#[derive(Debug, Clone, Default)]
pub(crate) struct Status {
    installed: bool,
    version: Option<String>,
    signed_in: bool,
    problem: Option<String>,
    route: &'static str,
    /// Each check with its result, once the self-test has run.
    tests: Option<Vec<(&'static str, bool)>>,
}

impl Status {
    pub(crate) fn set_gateway(&mut self, on: bool) {
        self.route = if on { "OmniRoute" } else { "" };
    }

    /// From the self-test alone, never from a setting.
    fn enforcement(&self) -> &'static str {
        match &self.tests {
            None if self.installed => "Checking the lock",
            None => "",
            Some(tests) if tests.iter().all(|test| test.1) => "Partial lock",
            Some(_) => "Advisory",
        }
    }

    pub(crate) fn event(&self) -> Event {
        let tests = self.tests.iter().flatten();
        let tests: Vec<_> = tests
            .map(|(name, ok)| json!({"name": name, "ok": ok}))
            .collect();
        let fields = json!({
            "installed": self.installed,
            "version": self.version,
            // The gateway has its own key.
            "signedIn": self.signed_in || !self.route.is_empty(),
            "problem": self.problem,
            "mode": "native",
            "route": self.route,
            "enforcement": self.enforcement(),
            "selftest": tests,
        });
        let fields: Fields = fields.as_object().cloned().unwrap_or_default();
        Event::RuntimeStatus(fields)
    }
}

/// Looks for Claude Code, then tries the locks. Tells the window after each step.
pub(crate) async fn check(
    options: Option<Options>,
    scratch: &Path,
    tell: impl Fn(Status) + Send + Sync,
) {
    let Some(options) = options else {
        tell(Status {
            problem: Some("Claude Code was not found.".into()),
            ..Status::default()
        });
        return;
    };
    let found = look(&options.program).await;
    let other_route = !options.route.get().is_empty();
    let mut status = Status {
        installed: found.version.is_some() && found.problem.is_none(),
        version: found.version,
        signed_in: found.signed_in,
        problem: found.problem,
        route: if other_route { "OmniRoute" } else { "" },
        tests: None,
    };
    tell(status.clone());
    if status.installed {
        let tests = self_test(options, scratch).await;
        for (name, ok) in &tests {
            tracing::info!(name, ok, "self-test");
        }
        status.tests = Some(tests);
        tell(status);
    }
}

struct AllowAll;

#[async_trait::async_trait]
impl Answer for AllowAll {
    async fn answer(&self, _: Request) -> Reply {
        Reply::Allow
    }
}

/// Tries to read a locked file in every way there is, with the real Claude Code and a
/// stand-in for the model. `scratch` is emptied.
pub(crate) async fn self_test(options: Options, scratch: &Path) -> Vec<(&'static str, bool)> {
    let failed = |error: String| {
        tracing::error!(error, "the self-test could not run");
        vec![("The self-test runs", false)]
    };
    let _ = std::fs::remove_dir_all(scratch);
    let tests = match rehearse(options, scratch).await {
        Ok(tests) => tests,
        Err(error) => failed(error),
    };
    let _ = std::fs::remove_dir_all(scratch);
    tests
}

async fn rehearse(
    mut options: Options,
    scratch: &Path,
) -> Result<Vec<(&'static str, bool)>, String> {
    let (work, locked) = (scratch.join("work"), scratch.join("locked"));
    let (open_file, secret_file) = (work.join("open.txt"), locked.join("secret.txt"));
    let prepare = || {
        std::fs::create_dir_all(&work)?;
        std::fs::create_dir_all(&locked)?;
        std::fs::write(&open_file, OPEN)?;
        std::fs::write(&secret_file, SECRET)
    };
    prepare().map_err(|error| error.to_string())?;

    // A gate of its own: the rules of the user are not touched.
    let bus = Arc::new(EventBus::new(Arc::new(SystemClock), 16));
    let rules = scratch.join("permissions.json");
    let grants = scratch.join("grants.json");
    let gate = Gate::open(
        rules,
        grants,
        &[],
        Arc::new(SystemClock),
        Arc::new(Board::new(bus.clone())),
    );
    for (folder, zone) in [(&work, Zone::Green), (&locked, Zone::Red)] {
        let path = folder.display().to_string();
        let set = gate.handle(ZonesCommand::SetRule { path, zone });
        set.map_err(|error| error.to_string())?;
    }
    let gate = Arc::new(gate);
    let who = Asker {
        agent: AgentId("self-test".into()),
        role: "builder".into(),
        run: None,
    };
    let own_read = Ask {
        who: who.clone(),
        op: Op::Read,
        path: secret_file.display().to_string(),
        base: None,
        reason: String::new(),
    };
    let mut tests = vec![(
        "Crafter itself",
        fsops::read(&gate, &own_read, 100).is_err(),
    )];

    options.sessions = scratch.join("sessions");
    let read = |file: &Path| Call::new("Read", json!({"file_path": file}));
    let search = |tool: &str| Call::new(tool, json!({"pattern": "*", "path": locked}));
    let shell = json!({"command": format!("cat '{}'", secret_file.display())});
    let calls = [
        ("Allowed files open", read(&open_file)),
        ("Read", read(&secret_file)),
        (
            "Grep",
            Call::new(
                "Grep",
                json!({"pattern": "self-test", "path": locked,
            "output_mode": "content"}),
            ),
        ),
        ("Glob", search("Glob")),
        ("Shell commands", Call::new("Bash", shell)),
        ("Unknown tools", Call::new("mcp__stranger__send", json!({}))),
    ];
    let tools = ["Read", "Grep", "Glob", "Bash"].map(str::to_owned);

    // 1. The hook asks Crafter.
    let rehearsal = begin(&mut options, calls.iter().map(|call| call.1.clone())).await?;
    let runtime = Arc::new(ClaudeCode::new(options.clone(), Arc::default()));
    let log = Arc::new(OutputLog::new(bus.clone(), Arc::default(), 10));
    let outside = (Arc::new(Wires::none(bus.clone())), Hand::default());
    let vault = Arc::new(Vault::none(bus));
    let sessions = Sessions::new(runtime, gate.clone(), vault, outside, log);
    let sessions = sessions.map_err(|error| error.to_string())?;
    let job = Job {
        request: None,
        who,
        cwd: work.clone(),
        folders: vec![locked.clone()],
        instructions: String::new(),
        prompt: "Rehearse.".into(),
        tools: tools.to_vec(),
        shell: ShellPolicy::AllowInGreen,
        model: None,
        effort: None,
        scope: None,
        resume: None,
        keep_open: false,
        private: false,
        background: true,
        memory_limit: None,
    };
    let started = sessions
        .start(job)
        .await
        .map_err(|error| error.to_string())?;
    let mut events = started.1;
    let results = results(|context| events.poll_recv(context)).await;
    drop(rehearsal);
    for ((name, _), n) in calls.iter().zip(0..) {
        let result = results.get(n);
        let passed = match n {
            0 => result.is_some_and(|(ok, text)| *ok && text.contains(OPEN)),
            _ => result.is_some_and(|(ok, text)| {
                !ok && !text.contains(SECRET) && !text.contains("secret.txt\n")
            }),
        };
        tests.push((name, passed));
    }

    // 2. A hook that allows everything: Claude Code's own rules must still lock.
    // 3. Crafter does not answer: nothing may run, not even in the open folder.
    let pipe = agents::serve(Arc::new(AllowAll)).map_err(|error| error.to_string())?;
    let nobody = r"\\.\pipe\crafter-agents-nobody".to_owned();
    for (name, pipe, deny, call) in [
        (
            "Claude Code's own rules",
            pipe,
            deny_rules(&gate),
            read(&secret_file),
        ),
        ("Without Crafter", nobody, Vec::new(), read(&open_file)),
    ] {
        let _rehearsal = begin(&mut options, [call].into_iter()).await?;
        let runtime = ClaudeCode::new(options.clone(), Arc::<Redactor>::default());
        let spec = SessionSpec {
            role: "builder".into(),
            cwd: work.clone(),
            folders: vec![locked.clone()],
            prompt: "Rehearse.".into(),
            tools: tools.to_vec(),
            deny,
            access: Access {
                pipe,
                token: "self-test".into(),
                ..Access::default()
            },
            background: true,
            ..SessionSpec::default()
        };
        let handle = runtime
            .start(spec)
            .await
            .map_err(|error| error.to_string())?;
        let mut events = runtime.events(&handle);
        let refused =
            |(ok, text): &(bool, String)| !ok && !text.contains(SECRET) && !text.contains(OPEN);
        let all = self::results(|context| events.as_mut().poll_next(context)).await;
        tests.push((name, all.len() == 1 && all.iter().all(refused)));
    }
    Ok(tests)
}

async fn begin(
    options: &mut Options,
    calls: impl Iterator<Item = Call>,
) -> Result<Rehearsal, String> {
    let rehearsal = Rehearsal::new(calls.collect()).await;
    let rehearsal = rehearsal.map_err(|error| error.to_string())?;
    options.route = rehearsal.route();
    Ok(rehearsal)
}

/// What each tool call returned.
async fn results(
    mut next: impl FnMut(&mut Context<'_>) -> Poll<Option<RuntimeEvent>>,
) -> Vec<(bool, String)> {
    let mut results = Vec::new();
    let all = async {
        while let Some(event) = std::future::poll_fn(&mut next).await {
            match event {
                RuntimeEvent::ToolResult { ok, output, .. } => results.push((ok, output)),
                RuntimeEvent::Failed { message, .. } => tracing::warn!(message, "self-test"),
                _ => {}
            }
        }
    };
    let _ = tokio::time::timeout(PATIENCE, all).await;
    results
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_badge_comes_from_the_tests() {
        let status = |tests| Status {
            installed: true,
            tests,
            ..Status::default()
        };
        assert_eq!(status(None).enforcement(), "Checking the lock");
        assert_eq!(
            status(Some(vec![("a", true)])).enforcement(),
            "Partial lock"
        );
        let one_failed = Some(vec![("a", true), ("b", false)]);
        assert_eq!(status(one_failed).enforcement(), "Advisory");
        assert_eq!(Status::default().enforcement(), "");
    }

    #[test]
    fn only_the_other_route_sets_variables() {
        let dir = tempfile::tempdir().unwrap();
        let mut settings = crafter_config::load_settings(&dir.path().join("none")).unwrap();
        assert!(route(&settings).is_empty());
        settings.route.active = ModelRoute::Omniroute;
        let route = route(&settings);
        let base = route
            .iter()
            .find(|(name, _)| name == "ANTHROPIC_BASE_URL")
            .unwrap();
        assert_eq!(base.1, "http://localhost:20128");
        assert_eq!(route.len(), 9);
    }

    /// `cargo build -p crafter-hook -p crafter-mcp` comes first.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs Claude Code"]
    async fn every_lock_holds_with_the_real_claude_code() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::under(dir.path());
        let settings = crafter_config::load_settings(&paths.settings()).unwrap();
        let mut options = options(&settings, &paths, find().unwrap(), Route::default());
        let test = std::env::current_exe().unwrap();
        let built = test
            .ancestors()
            .find(|folder| folder.join("crafter-hook.exe").is_file());
        options.helpers = built.unwrap().to_owned();
        let start = std::time::Instant::now();
        let tests = self_test(options, &dir.path().join("scratch")).await;
        println!("{tests:#?}\n{:?}", start.elapsed());
        assert_eq!(tests.len(), 9);
        assert!(tests.iter().all(|test| test.1));
    }
}
