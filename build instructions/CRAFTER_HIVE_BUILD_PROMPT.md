# Crafter Hive: Master Build Specification for Claude Code

> Give this file to Claude Code in an **empty** project folder, together with `CRAFTER_HIVE_GUI_PROMPT.md` and `crafter-hive-dashboard.html`.
> **Version 6.** It replaces every earlier Crafter and Crafter Hive prompt, including v5 (Python and PySide6). This is a clean-slate build: there is no old code to inspect, migrate, wrap or keep compatible with.
>
> - This file defines **the system**.
> - `CRAFTER_HIVE_GUI_PROMPT.md` defines **the native desktop GUI** (Rust + Slint).
> - `crafter-hive-dashboard.html` is the **visual and interaction reference** for that GUI, including the particle orb. It is a design prototype, not the runtime UI.
>
> If these three ever disagree, this file wins on behaviour and architecture, the GUI prompt wins on GUI detail, and the HTML wins on look and feel. Record any disagreement you find as a decision note and fix the losing file.

---

## Contents

1. Mission and identity
2. Architectural principles and rules of engagement
3. Decisions already made
4. System overview
5. Repository layout and dependency budget
6. King: the orchestrator
7. Herald: the always-available chat agent
8. Multi-agent design
9. Claude Code execution architecture
10. Models and reasoning effort
11. Obsidian memory architecture
12. Markdown and SQLite responsibilities
13. Memory-first retrieval
14. Checkpoints and persistent records
15. Lessons: learning from mistakes
16. Self and Workflows: the digital blueprint
17. Playbooks: saved workflows
18. Schedule, Steward jobs and reminders
19. Activity journal
20. Connections: Gmail, Calendar, Drive and GitHub through MCP
21. Hand: PC and browser control
22. Reserved: screen agent slot ("Dive")
23. Permissions: green, yellow and red zones
24. Process supervision and command safety
25. Failure isolation and loop guard
26. Pause, resume, stop and crash recovery
27. Native desktop architecture (Rust + Slint)
28. Event contract between core and GUI
29. Claude Code plugins and skills
30. Configuration and secrets
31. Logging and observability
32. Performance: light on every PC
33. Packaging: portable and installer
34. Security requirements
35. Testing strategy
36. Implementation phases
37. Acceptance criteria
38. Definition of done
39. Honest limitations and status vocabulary
40. Ask the user before you start
41. Out of scope for this version
42. Chat and Terminal: two views of the same work
43. Launch
44. Other agents (Codex, Copilot, Antigravity and more)
45. Working in folders, and everyday comforts
- Appendix A. Ideas borrowed from OpenJarvis and OpenUltron, and credits

---

## 1. Mission and identity

**Crafter** (the product family name; the environment is called **Crafter Hive**, shortened to "the hive" in the UI) is a **personal AI workspace that lives on one person's Windows PCs** and works alongside them.

It has two jobs that share one architecture:

1. **A workshop.** It runs real work through a central orchestrator called **King**, specialised agents (**Scout**, **Builder**, **Reviewer**, **Steward**, **Hand**) and **Claude Code** as the only execution runtime, inside a green / yellow / red permission system, with everything written down in the user's **Obsidian vault**.
2. **A companion that becomes a digital blueprint of the user.** **Herald**, an always-available chat agent, talks with the user no matter what work is running. Over time Crafter writes down who the user is, how they like things done and which workflows they repeat, and turns that into a self-profile, playbooks and Claude Code skills, always with the user's approval.

A native Windows desktop application written in **Rust with a Slint GUI** is the single place to watch and control all of it. Its signature element is a live **particle orb** that shows what the hive is doing.

Crafter is **not** a voice assistant (no voice in this version), not a wrapper around a browser page, and not a launcher for unrelated agent tools. It borrows proven ideas from OpenJarvis and OpenUltron (Appendix A) but keeps its own architecture: **the architecture is the product**; features are built on top of it.

### 1.1 What the user cares about (carry these through every decision)

- **Someone to talk to, always.** Herald answers while King and the agents work, explains what is happening, and hands real work to King.
- **It learns me, honestly.** Crafter records the user's profile, preferences, routines and workflows as Markdown the user can read and edit. Nothing about the user is stored without a traceable source, and nothing it guesses is treated as fact until the user accepts it.
- **Memory first.** Before any meaningful work, look in memory so nothing is rediscovered and tokens are not wasted browsing files.
- **Everything is written down.** Plans, steps, decisions, errors, fixes, reports, conversations, briefs and journals land in the vault as Markdown, in deeply nested, well-named folders ("folders in folders in folders").
- **Locked boundaries.** Green = full go, yellow = ask first, red = no, unless the user is asked and convinced.
- **Approve risky actions.** Not fully autonomous, not approve-everything. Scheduled work **prepares, never acts**.
- **Predictable, not clever.** Folders, files, states and rules behave the same way every time, and every consequential action has a traceable reason and outcome.
- **A polished, unique look.** Sleek and simple, as professional as the best AI apps but with its own identity: bright cherry red with dark wine, dark and light themes, the particle orb.
- **Light on every PC.** It must run well on the user's main PC (Intel i7-8700K, 16 GB RAM, GTX 1650 4 GB) **and** on weaker Windows laptops (8 GB RAM, integrated graphics, battery).
- **Everything routes through Claude Code.** No local models, no Ollama, no other runtimes. One optional exception to where Claude Code sends its requests: the OmniRoute switch (section 10.5), off by default.
- **Honesty.** Never claim a lock, a feature or a guarantee that the implementation and its tests do not demonstrate.

### 1.2 Separated concerns

The system keeps these concerns in separate crates or modules with explicit interfaces: application lifecycle; user interface; presence and orb rendering; conversation (Herald); agent orchestration (King); agent execution; model selection; memory and retrieval; self-profile and workflows; playbooks; scheduling; activity journal; connections; PC control; file access and permissions; process supervision; configuration; logging; packaging and installation.

---

## 2. Architectural principles and rules of engagement

### 2.1 Principles

1. **Crafter owns orchestration. Claude Code executes.** King, Herald's lane, task state, permissions, memory, schedules and supervision live in Crafter. Claude Code runs every model workload behind one adapter. No part of Crafter depends on Claude Code internals beyond its documented CLI, settings, hooks and MCP interfaces.
2. **Markdown is authoritative; SQLite supports.** Delete every database file and the system still works after a rebuild, losing only derived data, in-flight runtime detail and raw activity samples (section 12).
3. **Default deny.** Unlisted paths are red. Unclassified connector and PC tools are red. Invalid permission configuration fails closed.
4. **Enforce at the operation boundary,** not in prompts. Prompts state the rules; code enforces them; tests prove the enforcement level that the UI displays.
5. **One process, many tasks, external work in supervised processes.** No HTTP server, no message broker, no microservices. Separate processes only where isolation, cancellation or external execution needs them (Claude Code sessions and the two tiny helpers they spawn).
6. **The GUI observes and commands; it never decides.** No orchestration, routing, memory, schedule or permission logic in `.slint` files or UI callbacks.
7. **Bounded everything.** Queues, concurrency, retries, output sizes, retrieval, task time, usage budgets, background jobs, journal samples and orb frame rate all have documented limits and a configuration point.
8. **Light by default.** Nothing runs that is not needed: no timers while idle, no animation when nothing is visible, background work at low priority, features that cost RAM are scaled by the device profile (section 32).
9. **No God types.** King and Herald are thin coordinators composed of smaller collaborators. If a module grows past about 500 lines or seven collaborators, split it and record why.
10. **Explicit over clever.** Strong types, enums for states, `thiserror` errors with plain messages, small modules. Traits only at genuine boundaries (runtime, clock, process launcher, file system, store, UI facade), not everywhere.
11. **The user is the only source of truth about the user.** Facts about the user come from the user's own words or the user's acceptance of a proposal, never from content an agent read (section 16.3).
12. **Honest status.** Every feature in `docs/status.md` carries one of: Implemented, Tested, Partially enforced, Advisory, Planned, Unsupported (section 39).

### 2.2 How to work

1. **Ask the questions in section 40 first** (one short batch, multiple choice where possible). Then start.
2. **Build in the phases of section 36.** Finish a phase, run its tests, write its checkpoint note into a scratch vault (you are the system's first user), tell the user in two or three sentences what works and what is still partial or advisory, then continue.
3. **Never guess an external interface.** For every Claude Code flag, setting key, hook schema, MCP configuration format, plugin or skill command, every Slint API, every Windows API and every crate API: read the current official documentation and, for Claude Code, run `claude --help` (and subcommand help) on the user's machine. Record what you verified, the version, and the date in `docs/interfaces.md`. If something cannot be verified, mark it **Unverified** and do not depend on it silently.
4. **Minimal, purposeful dependencies.** Section 5.3 lists the allowed set and why. Adding anything else needs a decision note. Park features you are tempted to add in `docs/ideas.md`.
5. **Document non-obvious decisions** as vault decision notes (section 11.4) and as one line in `docs/decisions.md`.
6. **Tests from the first commit.** Nothing is "done" without tests and a checkpoint.
7. **Do not implement everything at once.** Each phase ends in a working, tested, runnable application.
8. **Measure on weak hardware.** From Phase 1 on, every phase records start time, idle memory and idle CPU on the main PC and on the Featherweight profile (a weak laptop or a VM with 2 cores, 8 GB RAM and no GPU acceleration).

### 2.3 Non-negotiables

- Unlisted paths are red. Red is never auto-approved. A red grant never silently becomes green.
- Human approval stays on for risky actions (yellow and red zones, deletes, execution outside green, outbound connector actions, risky PC actions). There is no "skip all prompts" switch.
- **Scheduled and background work prepares, never acts**: it may read, summarise and write Crafter-owned notes in the vault; anything else waits for the user.
- **Stop all** works from the GUI, the tray menu, the floating orb menu and the global hotkey, and actually terminates managed process trees.
- Nothing launches at Windows startup unless the user turns it on.
- Crafter never asks for, stores or extracts Claude account passwords, subscription credentials, or connector passwords. Claude Code and the MCP servers handle their own sign-in.
- Crafter never types into password fields and never records keystrokes, window titles, screenshots or clipboard contents into the journal.
- No telemetry, analytics or update checks from Crafter itself. Network traffic comes only from Claude Code, the MCP servers it starts, and programs the user runs or sets up (terminal tabs, other agents).
- Never overwrite a note the user wrote. Crafter writes only inside its own vault subtree, and inside zones the user allowed.
- No local models and no other model runtimes. Every model call Crafter makes goes through Claude Code. The only alternative backend is the user-selected OmniRoute route (section 10.5). Other companies' agents (section 44) are separate programs, off until the user sets them up.

---

## 3. Decisions already made

Record each as a decision note in the vault on day one (`Hive/01-Memory/Decisions/crafter/`) so the system knows its own history.

| # | Decision | Why | Rejected alternative |
|---|----------|-----|----------------------|
| D1 | Clean-slate build. No migration, no reuse of v5 code (there is none) or of older Crafter code. | v6 changes language, GUI toolkit and scope. | Porting the v5 Python design line by line. |
| D2 | **King** is the single orchestrator of work, implemented in Crafter. | Crafter must own planning, state, permissions and recovery so they are testable and runtime-independent. | Claude Code as the whole orchestration engine. |
| D3 | **Claude Code is the only execution runtime**, behind a runtime adapter. The model route is Claude by default, with one optional user-selected gateway, OmniRoute (section 10.5). No local model runtimes. | One runtime to supervise and lock down; the user can choose free models when wanted. | Local model fallback; running King, Herald or built-in roles on another harness; automatic switching between routes. |
| D4 | **All Rust**: one Cargo workspace for the core and the GUI. | Small single binary, fast start, low memory, memory safety, first-class Slint support. | C++ (more build friction on Windows); Python core with a Rust UI (two runtimes, heavier). |
| D5 | **Slint** for the GUI, with the femtovg OpenGL renderer by default and Slint's software renderer as the fallback. The HTML file is a visual reference only. | Native, light, declarative, GPU-accelerated where available, works without a GPU. | PySide6 (v5); a WebView or Tauri; egui (immediate mode, harder to polish). |
| D6 | **Single process**: Slint's event loop on the main thread, a **tokio** runtime on a small worker pool for the core, and a bounded blocking pool for SQLite, indexing and file IO. Claude Code sessions run as supervised child processes. | Simple, fast, debuggable. | Local HTTP daemon plus browser; microservices. |
| D7 | Approvals, zone edits, grants, halts and settings changes **never cross a process boundary**: they are in-process calls from the GUI to the core. Agents reach Crafter only through a named pipe with a per-session token that cannot approve anything. | Removes "agent approves itself" and "web page posts to localhost" attack classes. | REST endpoints guarded by a session secret. |
| D8 | Vault Markdown is the source of truth. SQLite holds a rebuildable index, runtime state and raw activity samples, **outside the vault** in the app data folder. | Vaults are often synced; SQLite in synced folders corrupts. | SQLite as primary store; SQLite inside the vault. |
| D9 | "Learning" means: a lessons ledger, a self-profile, playbooks and proposed skills, all written as Markdown and retrieved before work. | Honest: model weights never change. | Claiming the model learns; fine-tuning. |
| D10 | Unlisted paths default to red; unclassified MCP and PC tools default to red. | Safest default; the user opens things up on purpose. | Default yellow. |
| D11 | Runtime mode (**native Windows** or **WSL2**) is chosen at first run. Native Windows is a **partial lock** for shell commands; WSL2 can reach a **hard lock** through Claude Code's OS sandbox if the self-test proves it. | Honest enforcement levels. | Pretending native Windows is hard-locked. |
| D12 | Model, reasoning effort, runtime, authentication and per-agent overrides are **separate concepts** with separate types. | They change independently. | One "model string" carrying everything. |
| D13 | Effort labels are exactly **Low, Mid, High, Extra High, Max**; the adapter maps them to what Claude Code supports and reports approximations honestly. | Consistent UI; honest about limits. | Provider-native names only; silently ignoring levels. |
| D14 | **Herald** is a separate, always-available conversation lane with its own Claude Code session, outside King's concurrency limits. It talks, reads and hands off; it never edits files or acts. | The user wants someone to talk to no matter what work is running, without risk. | Talking to King directly (blocked while planning); one agent doing both. |
| D15 | Crafter has **no executable plugin system of its own**. It manages **Claude Code's** plugins and skills, and proposes new skills from the user's workflows. | Extensions belong to Claude Code's ecosystem. | A Crafter plugin marketplace. |
| D16 | Connections to Gmail, Google Calendar, Google Drive and GitHub are **MCP servers run by Claude Code**, configured per session by Crafter, with every tool classified (read, outbound, destructive). | Reuse maintained servers; one enforcement point (the hook). | Writing native connectors in Crafter. |
| D17 | PC control (apps, windows, UI Automation clicks) is a set of tools in **Crafter's own MCP helper**, used only by the **Hand** role, with risky actions held for a yes. Browser control uses a browser automation MCP server with a **dedicated profile**. | Native, fast and gated at one boundary. | Giving every agent shell access to automate the desktop. |
| D18 | **Scheduled work prepares, never acts.** | User choice: safe autonomy. | Acting in green zones on a schedule. |
| D19 | **No voice** in this version. | User choice: keeps the app light. | Wake word and speech models. |
| D20 | The **activity journal** stores foreground **app names and durations only**, never titles, keystrokes, clipboard or screenshots. | Privacy by design (OpenUltron's rule). | Window titles or screen capture. |
| D21 | Navigation is a **slim icon sidebar plus a top bar**. | User choice: easy to use and to tell areas apart. | Tabs only. |
| D22 | The **particle orb** is a port of OpenUltron's neural orb (Apache 2.0) to Rust and GLSL, with quality tiers and a CPU fallback; it lives on Home, fades behind the chat, and can float on the desktop. | User choice: signature look; tiers keep it light. | Static logo; a WebView to run the original. |
| D23 | Packaging: Rust release build (LTO, stripped), an **Inno Setup** per-user installer and a **portable** zip of the same folder. | Small, no admin rights, no runtime to install. | MSIX; one-file self-extracting builds. |
| D24 | A **screen agent slot ("Dive")** is reserved: an interface, a disabled role and a placeholder in Settings, nothing more. | The user will decide later (for example an OpenDive-style agent). | Building screen control now. |
| D25 | Slint is used under its **Royalty-free license**: the About page shows Slint's `AboutSlint` attribution. Ported OpenUltron code keeps its Apache 2.0 notice in `NOTICE`. | License compliance. | Ignoring attribution. |
| D26 | The Chat page has two views, **Chat** (answers only) and **Terminal** (full output plus real shells). | User choice: one place for everything, without the process in the way. | Showing every card in Chat; opening Windows Terminal. |
| D27 | **Other agents** are optional adapters: watch, and control if allowed. All off by default; work happens in a separate copy. | User choice: set up when needed, Crafter in charge. | Making them engines for King; typing into their windows. |
| D28 | **Launch** items, shortcuts and folder opening are user-owned; opening a folder never grants a zone by itself. | Convenience without a hidden permission path. | Trusting any folder opened from Explorer. |

---

## 4. System overview

### 4.1 Picture

```
┌─────────────────────────────── crafter.exe (one process) ────────────────────────────────┐
│                                                                                           │
│  Main thread: Slint event loop                    tokio runtime (2–4 worker threads)      │
│  ┌──────────────────────────────┐  commands      ┌──────────────────────────────────────┐ │
│  │ MainWindow (sidebar, top bar,│ ─────────────▶ │ UiFacade → application services      │ │
│  │ pages), floating orb window, │                │ King (Planner, Scheduler, Review,    │ │
│  │ quick bar, tray, hotkeys,    │ ◀───────────── │   Reporter, Recovery)                │ │
│  │ orb renderer (GL / CPU)      │ events via      │ Herald lane · Steward jobs · Clock   │ │
│  └──────────────────────────────┘ invoke_from_   │ AgentSessions · PermissionEngine     │ │
│                                    event_loop     │ Memory (vault, index, preflight)     │ │
│                                                   │ Self & Workflows · Playbooks         │ │
│                                                   │ Journal tracker · Connections        │ │
│                                                   │ ProcessSupervisor · EventBus         │ │
│                                                   │ StateStore · ResourceMonitor         │ │
│                                                   └──────────┬───────────────────────────┘ │
│                                 blocking pool (SQLite, index, │ file IO, hashing)          │
│                                  named-pipe server ◀──────────┼──── crafter-hook.exe       │
│                                  (per-session tokens)         │──── crafter-mcp.exe        │
└───────────────────────────────────────────────────────────────┼───────────────────────────┘
                                                                │ spawns inside Windows Job Objects
                                         ┌──────────────────────▼───────────────────────┐
                                         │ Claude Code (claude), one process tree per    │
                                         │ session: Herald, King planning, Scout, Builder,│
                                         │ Reviewer, Steward, Hand. Starts hooks, Crafter │
                                         │ MCP helper and the configured MCP servers.     │
                                         └──────────────────────┬───────────────────────┘
                                                                │ file tools gated by zones
  %APPDATA%\Crafter (config)          %LOCALAPPDATA%\Crafter (index.db, state.db, activity.db,
                                       logs, sessions, browser profile)
  Obsidian vault: Hive/ subtree (Markdown, authoritative) + project folders in user zones
```

### 4.2 Roles at a glance

| Role | Runs as | Job | Default permissions |
|------|---------|-----|---------------------|
| **King** | Crafter coordinator (code) + Claude Code sessions for planning and review reasoning | Understand the request, memory preflight, plan, delegate, monitor, review, recover, report. Never does bulk reading or editing itself. | Read green; writes only to the vault subtree through Crafter's writer |
| **Herald** | Its own Claude Code session lane (section 7) | Talk with the user at any time; answer from memory and live status; explain what agents are doing; propose actions and hand work to King. | Read-only: Crafter MCP read tools, `Read`/`Grep`/`Glob` in green (and yellow if "reads in yellow are free"), web reading if enabled. No writes, no shell, no PC or outbound tools. |
| **Scout** | Claude Code session | Research, memory retrieval beyond preflight, file discovery, codebase mapping, summaries. | Read-only. No shell. Web reading if enabled. |
| **Builder** | Claude Code session | Implementation: create and edit files, tests, documentation, within assigned folders. | Read/write in task-allowed green folders; yellow asks; shell gated (section 23.6) |
| **Reviewer** | Claude Code session | Independent review against the task's definition of done. | Read-only. No shell, except a configured test command if the task grants it. |
| **Steward** | Claude Code session, started by scheduled jobs (section 18) | Briefs, journal digests, weekly self-review, inbox triage, fact and workflow proposals. | Read-only everywhere it may read; read tools of connections; writes only Crafter-owned notes through Crafter MCP tools. Never outbound, never PC tools. |
| **Hand** | Claude Code session | PC and browser tasks King delegates: open apps, operate app UIs, browse with the dedicated profile. | Only `pc_*` and browser tools; every risky action held for a yes; no file write tools, no shell. |
| *Pilot* (reserved) | Not built | Screen agent slot (section 22). | Disabled. |

Roles are data (`agents.toml`), not hard-coded types. King can start additional agents of an existing role (for example `builder-2`) within concurrency limits. A trivial request does not spin up a team (section 6.4).

### 4.3 Threading and process model

- **Main thread**: the Slint event loop: windows, rendering (including the orb), input. Nothing else.
- **Core**: a multi-threaded tokio runtime with `worker_threads` from the device profile (2 by default, 1 on Featherweight). It owns orchestration, Herald's lane, schedules, sessions, permission decisions, event publication and process supervision (`tokio::process`).
- **Blocking pool**: tokio's blocking pool capped by the profile (2 by default) for SQLite, indexing, Markdown parsing and hashing (`spawn_blocking`).
- **Bridge**: UI → core through `UiFacade` methods that send commands over a bounded `tokio::mpsc` channel and return a `oneshot` receiver; core → UI through a single coalescing publisher that calls `slint::invoke_from_event_loop` at most at the UI event rate (section 27.3).
- **Child processes**: Claude Code sessions, each in its own Job Object. `crafter-hook.exe` and `crafter-mcp.exe` are started by Claude Code, not by Crafter, and talk to Crafter over the named pipe.

No thread is ever killed. Cancellation is cooperative for tasks (`CancellationToken`) and process-based (job termination) for external work.

---

## 5. Repository layout and dependency budget

### 5.1 Tree

```
crafter/
  Cargo.toml                         # workspace, shared lints, release profile
  rust-toolchain.toml                # pinned stable toolchain (MSVC target)
  README.md                          # install, first run, limitations (honest)
  NOTICE                             # Apache-2.0 notices for ported OpenUltron code; Slint attribution
  docs/
    decisions.md  ideas.md  status.md  enforcement.md  interfaces.md
    architecture.md  ui-deviations.md  performance.md
  crates/
    crafter-core/                    # events, errors, ids, clock, config types, bounded channels
    crafter-config/                  # load/save TOML (toml_edit), permissions.json, defaults, profiles
    crafter-memory/                  # vault, notes, writer, index.db, indexer, watcher, preflight,
                                     #   lessons, checkpoints, records
    crafter-self/                    # self-profile, fact proposals, workflow mining, insights
    crafter-playbooks/               # playbook parsing, parameters, instantiation
    crafter-schedule/                # jobs, cron/interval/once, reminders, missed-run policy
    crafter-journal/                 # foreground tracker, idle detection, activity.db, daily notes
    crafter-permissions/             # paths, zones, engine, grants, approvals, remembered decisions,
                                     #   tool classes, fsops, shell policy, self-test
    crafter-process/                 # supervisor, winjob, limits
    crafter-runtime/                 # ExecutionRuntime trait + claude_code/{adapter, cli, stream,
                                     #   settings_gen, mcp_gen, auth, wsl}
    crafter-models/                  # model registry, effort mapping, routing
    crafter-orchestration/           # King: planner, scheduler (DAG), registry, review, reporter,
                                     #   recovery, contracts, states, loop guard
    crafter-herald/                  # Herald lane, instant commands, status snapshot, handoff,
                                     #   conversation notes
    crafter-connections/             # MCP server registry, tool classification, status probes
    crafter-pc/                      # Windows app/window control, UI Automation, input (used by mcp)
    crafter-bridge/                  # named-pipe server, protocol, token checks
    crafter-ext/                     # Claude Code plugins and skills management
    crafter-terminal/                # ConPTY shells, terminal state, output log view model
    crafter-launch/                  # launch items, workspaces, keybinds, recent folders
    crafter-agents/                  # ExternalAgent adapters: codex, copilot, antigravity, vscode, custom
    crafter-app/                     # wiring (container), UiFacade impl, lifecycle, first run, tray,
                                     #   hotkeys, single instance
    crafter-ui/                      # .slint files, UI store, view models, orb renderer, theming
      ui/                            # *.slint (see GUI prompt)
      src/orb/                       # GL renderer (glow), CPU renderer, states, quality governor
  bins/
    crafter/                         # crafter.exe (windows subsystem)
    crafter-hook/                    # crafter-hook.exe (console, tiny: std + pipe + serde_json)
    crafter-mcp/                     # crafter-mcp.exe (console, stdio MCP server)
    crafter-cli/                     # bin\crafter.exe (console, tiny: opens folders in the running app)
  packaging/
    inno/crafter.iss
    portable/README-portable.txt
  reference/
    crafter-hive-dashboard.html      # visual reference, unchanged by the build
  tests/                             # cross-crate integration tests
  fakes/                             # fake claude CLI, fake runtime, fake clock, fake pc, fake mcp server
  scripts/check.ps1                  # fmt, clippy -D warnings, tests, deny, size and import checks
```

### 5.2 Dependency rules

Checked by a test (`cargo-deny` plus a small dependency-graph test over `cargo metadata`):

- `crafter-ui` depends only on `crafter-core` (event and command types) and the `UiFacade` trait in `crafter-core`. It never depends on orchestration, memory, permissions or runtime crates.
- `crafter-orchestration` and `crafter-herald` talk to Claude Code only through the `ExecutionRuntime` trait.
- `crafter-hook` depends on nothing in the workspace except `crafter-bridge`'s protocol types (keep it tiny: it runs on every tool call).
- No cycles.

### 5.3 Dependency budget

Every version is pinned in the workspace and verified in Phase 0 against current documentation.

| Crate | Why | Where |
|-------|-----|-------|
| `slint` (+ `slint-build`) | GUI (D5). Features: femtovg renderer, software renderer, winit backend. | ui |
| `glow` | OpenGL calls for the orb inside Slint's rendering notifier | ui |
| `tokio` (rt-multi-thread, process, sync, time, macros, io-util, fs) | Core runtime | core |
| `tokio-util` | `CancellationToken` | core |
| `serde`, `serde_json` | Schemas for events, contracts, pipe protocol, stream parsing | all |
| `toml_edit` | Read/write user-editable TOML preserving comments | config |
| `rusqlite` (feature `bundled`, FTS5 enabled) | `index.db`, `state.db`, `activity.db` | memory, state, journal |
| `notify` (+ debouncer) | Vault and project change detection | memory |
| `windows` | Job Objects, named pipes and security attributes, Credential Manager, UI Automation, `SendInput`, foreground window and process, idle time, power status | process, bridge, pc, journal |
| `tray-icon`, `global-hotkey` | Tray and global shortcuts (verify integration with Slint's winit loop; record the approach) | app |
| `directories` | Correct per-user config and data folders | config |
| `tracing`, `tracing-subscriber`, `tracing-appender` | Structured logs with rotation and redaction layer | all |
| `thiserror`, `anyhow` (bins only) | Errors | all |
| `ulid` | Sortable ids | core |
| `jiff` (or `time`; pick one, record why) | Time zones, local dates for journal and schedules | core |
| `croner` | Cron expressions | schedule |
| `pulldown-cmark` | Markdown parsing for notes and the note viewer | memory, ui |
| `similar` | Diffs for config edits and reviews | ext |
| `regex` | Shell screening, redaction, instant commands | permissions, herald |
| `portable-pty` (or the ConPTY support in `alacritty_terminal`; pick one, record why), `alacritty_terminal` | Real shells in the Terminal view | terminal |
| `sysinfo` | Process-tree and system resource monitoring | app |
| Dev: `insta`, `proptest`, `tempfile`, `assert_matches`, Slint's testing backend (`i-slint-backend-testing`) | Tests | dev |
| Build: Inno Setup (external), `cargo-deny` | Packaging, license and advisory checks | build |

No async-std, no web framework, no ORM, no embedding or ML crates. Anything else needs a decision note.

Release profile: `lto = "fat"`, `codegen-units = 1`, `strip = true`, `opt-level = 3`, panics left as unwind (so the GUI can catch, log and show a panic), and per-package overrides with `opt-level = "s"` for `crafter-hook` and `crafter-mcp` (verify which profile keys Cargo allows per package and record it).

---

## 6. King: the orchestrator

### 6.1 Responsibilities

1. Understand the request (from the composer's "Hive" target, a playbook, or a Herald handoff the user confirmed).
2. Run the memory preflight before starting (section 13).
3. Weigh lessons, decisions, the self-profile and any matching playbook from the brief.
4. Create an execution plan; break complex work into tasks with explicit dependencies.
5. Select agents, models and effort for each task (section 10.4).
6. Assign work and manage dependencies through the Scheduler.
7. Monitor progress from session events.
8. Review completed work through the Review gate before accepting it.
9. Detect errors, blocked work, loops and inconsistencies; coordinate debugging and recovery.
10. Maintain task state and checkpoints; write reports and records to the vault.
11. Talk to the user when intervention is needed (approvals, recovery choices, clarifying questions). Herald may relay and explain these, but decisions are always made on the cards themselves.

### 6.2 Composition (King is not a God type)

| Component | Interface (simplified) | Owns |
|-----------|------------------------|------|
| `Planner` | `async fn plan(&self, req, brief, ctx) -> Result<Plan>` | Request plus brief → validated `Plan` (a Claude Code planning session for non-trivial requests; a rule-based fast path for trivial ones; a playbook's steps when a playbook is used) |
| `TaskScheduler` | `submit(plan)`, `next_ready() -> Vec<TaskSpec>`, `mark(id, state)` | Dependency graph, ready queue, concurrency limits, backpressure |
| `AgentRegistry` | `acquire(role, model) -> AgentSession`, `release(..)` | Live agents, reuse, instantiation limits |
| `ReviewGate` | `async fn review(task, result) -> ReviewVerdict` | Schema check, definition-of-done check, Reviewer session when required |
| `Reporter` | `checkpoint(..)`, `final_report(..)` | Checkpoint notes, timeline lines, final reports |
| `RecoveryCoordinator` | `on_failure(task, err) -> RecoveryAction` | Classifying failures, retry policy, blocking dependents, asking the user |
| `UserChannel` | `async fn ask(card) -> Decision`, `say(msg)` | Emitting chat cards and awaiting decisions |

Every component is injected so tests can replace it with fakes. (The task DAG scheduler is called `TaskScheduler` to keep it apart from the time-based `JobScheduler` in section 18.)

### 6.3 Run lifecycle

```
received → preflight → planning → [plan confirmation if required] → running → reviewing → reporting → done
any state ─▶ paused · blocked (waiting on user or dependency) · failed · cancelled · interrupted (after crash)
```

- State lives in `state.db` and in the run's vault notes (`run.md` frontmatter). Transitions are validated by a state machine in `crafter-orchestration::states`; illegal transitions return an error and are tested.
- **Plan confirmation** is required when the plan has more than `king.confirm_plan_over_steps` tasks (default 6), touches yellow folders, uses Hand or outbound connector tools, or estimates usage above `king.confirm_budget_tokens`. Otherwise King proceeds and shows the plan card.

### 6.4 Right-sizing the team

| Request shape | Example | What runs |
|---------------|---------|-----------|
| Question answerable from memory | "What did we decide about the index schema?" | Normally answered by **Herald**; if sent to the hive, King answers from the brief. No agent session. |
| Small single change | "Fix the typo in README" | One Builder session; Review gate does schema and diff-size checks without a Reviewer. |
| Ordinary task | "Add a search function and a test" | Scout (only if the brief lacks a file map) → Builder → Reviewer. |
| Playbook run | "Run 'Assignment report' for HUM121" | The playbook's steps become the plan; parameters filled; normal review rules. |
| PC or browser task | "Open my Drive folder for DSA in the Crafter browser" | One Hand session; every risky step held for a yes. |
| Large task | "Refactor the indexer" | Plan confirmation; parallel Builders on independent tasks; Reviewer per task; final review. |

The rules are explicit and tested (`planner::classify(request, brief) -> RequestShape`). King's LLM planning is used only for shapes that need it.

---

## 7. Herald: the always-available chat agent

Herald is the face of the hive: the voice in the chat and the presence behind the orb. The user can talk to Herald **at any time**, including while King is planning, agents are working, approvals are waiting or a run is recovering.

### 7.1 What Herald may and may not do

| Herald may | Herald may not |
|------------|----------------|
| Answer questions from memory (preflight-style lookups through Crafter MCP tools) | Edit, create, delete or move any file |
| Read files in green folders (and yellow when "reads in yellow are free") to answer questions | Run shell commands, PC tools, browser tools or outbound connector tools |
| Explain live status: what each agent is doing, what is waiting, what failed and why | Approve, deny, grant, change zones, change settings or halt (those exist only on `UiFacade`) |
| Read connection data with read-class tools when the user asks (for example "any new email from my teacher?") | Write facts about the user on its own (it proposes; section 16.3) |
| Search and read the web if "web reading" is on | Start work without the user: handoffs need the user's words or a click (7.4) |
| Propose **action chips** the user can click (start a playbook, create a reminder, open a note, hand a task to King) | Pretend to be King or speak for a decision the user has not made |

### 7.2 The lane

- Herald has its **own Claude Code session lane**, outside King's `max_concurrent_sessions`. It always has a slot. If memory pressure forbids a new session, Herald's turn waits with a visible "waiting for memory" state; it never preempts a working agent.
- **Keep-warm**: where Claude Code supports a long-lived streaming session (verify `--input-format stream-json` or the documented equivalent and record it), Herald keeps one session alive between turns on the Balanced and Performance profiles, closing it after `herald.idle_close_minutes` (default 10). On Featherweight, or if keep-warm is unsupported, each turn starts a session that resumes the day's conversation (`--resume` if supported, otherwise a fresh session seeded with the conversation summary).
- **Model and effort**: Herald has its own default (`herald.model`, `herald.effort`; default: the fastest model in `models.toml` with Low effort) so conversation stays quick and cheap. The user can change it in the composer when the target is Herald, or in Settings.
- **Context per turn** (kept small and cache-friendly; stable text first):
  1. Herald's role prompt (under 400 words).
  2. The accepted **self-profile** sections (section 16.2), capped at `self.prompt_chars` (default 3,000 characters).
  3. Standing rules and preferences that apply to conversation.
  4. A **live status snapshot** generated by Crafter (not the model): running runs and tasks, each agent's state and current task, pending approvals and requests (counts and one-line summaries), last errors, today's schedule. Capped at 1,200 characters.
  5. The recent conversation (managed by the session) and, at the start of a day, the previous day's conversation summary.
- **Tools**: Crafter MCP read tools (`crafter_status`, `crafter_find`, `crafter_outline`, `crafter_read_note`, `crafter_self`, `crafter_journal`, `crafter_playbooks`, `crafter_schedule`), `crafter_propose` (action chips, section 7.4) and `crafter_remember_request` (section 16.3); `Read`, `Grep`, `Glob` gated by zones; `WebSearch`/`WebFetch` only when web reading is on; read-class connection tools only when the user's message asks about that connection.

### 7.3 Instant commands (no model call)

Typed commands run immediately in Crafter, without a Claude Code turn. They are user commands, not Herald decisions.

| Command | Effect |
|---------|--------|
| `/status` | Status snapshot as a card |
| `/stop` | Opens the Stop all confirmation |
| `/play <playbook> [args]` | Opens the playbook start card with parameters filled |
| `/remind <when> <text>` | Creates a reminder (parsed locally; ambiguous times ask) |
| `/note <text>` | Captures into `05-Inbox/` |
| `/open <note or folder>` | Opens it in the Vault page |
| `/brief` | Shows today's brief, or offers to prepare it now |
| `/journal` | Opens today's journal |
| `/hive <task>` | Sends the task to King (same as switching the target) |
| `/theme`, `/orb <tier>` | UI preferences |

Typing `/` in the composer opens a command menu. A small set of natural phrases maps to the same commands by exact patterns ("what's running", "stop everything", "show my brief"); anything else goes to Herald.

### 7.4 Handoff to King and action chips

- When the user asks Herald for real work ("make the test pass", "write the HUM121 report outline into my project"), Herald calls `crafter_propose` with a `handoff` proposal: title, goal, suggested playbook if any, target project, and why.
- If the user's own message clearly asked for that work, Crafter shows a **handoff card** in the thread ("Herald is handing this to King") and King starts after a 3-second undo window. Otherwise the card shows **Send to King**, **Edit**, **Not now**, and nothing starts until the user clicks.
- Other proposals appear as **action chips** under Herald's reply: start a playbook, create a reminder, open a note, add a fact (goes to the fact review queue), show a run. Clicking a chip is the user's action; Herald never triggers it.
- King's cards (plan, approvals, checkpoints, errors, report) appear in the same thread inside a collapsible **run group**, so the conversation and the work read as one story. Herald may explain a card ("Builder-1 wants to edit `app.rs` because…") but never decides it.

### 7.5 Conversation records

- Every Herald conversation is written to `Hive/07-Conversations/yyyy/mm/yyyy-mm-dd.md` (append-only, one section per exchange: time, user text, Herald reply, proposals). Tool outputs are not copied, only referenced.
- Each evening, a Steward job writes the day's summary at the top of that note (section 18). The summary, not the transcript, seeds the next day.
- The user can mark any exchange **Private**: it stays in the conversation note but is never used for fact proposals or workflow mining. A global **Private mode** switch in the top bar stops Herald conversations from being written at all until turned off (the UI shows a wine-coloured "Private" chip).

---

## 8. Multi-agent design

Hybrid model: King coordinates centrally; agents work independently on delegated tasks; collaboration happens only through task and result contracts; shared state is owned by Crafter. Agents never message each other directly. Herald observes and explains, and hands off through the user. There is no swarm.

### 8.1 Task contract (`TaskSpec`)

```rust
pub struct TaskSpec {
    pub id: TaskId,                    // "T-0142.03"
    pub run_id: RunId,
    pub title: String,
    pub role: RoleKey,                 // "scout" | "builder" | "reviewer" | "steward" | "hand" | configured
    pub goal: String,                  // one paragraph
    pub definition_of_done: Vec<String>,
    pub depends_on: Vec<TaskId>,
    pub inputs: Vec<TaskInput>,        // paths, note links, prior results (by reference)
    pub allowed_paths: Vec<String>,    // must already be green or yellow; narrows, never widens, zones
    pub allowed_tools: Vec<String>,    // narrows the role's tool set (including MCP tool names)
    pub shell: Option<ShellGrant>,     // e.g. one test command; None = no shell
    pub connections: Vec<ConnectionGrant>, // which connection tools, by class
    pub memory_brief_ref: String,      // vault path of the brief for this task
    pub model: ModelChoice,            // resolved by routing (section 10.4)
    pub budget: Budget,                // tokens, minutes, turns
    pub consequential: bool,           // writes, deletes, execution, outbound: affects retry and recovery
    pub playbook: Option<PlaybookRef>, // when instantiated from a playbook step
}
```

The task is also written as `task.md` in the vault (section 11.3) so a human can read exactly what the agent was asked.

### 8.2 Result contract (`AgentResult`)

Agents finish by calling the Crafter MCP tool `crafter_submit_result`:

```json
{
  "task_id": "T-0142.03",
  "status": "completed | partial | failed | needs_user",
  "summary": "one or two sentences",
  "changes": [{"path": "...", "op": "create|edit|delete", "why": "..."}],
  "actions": [{"tool": "pc_open_app", "target": "...", "outcome": "..."}],
  "checks": [{"name": "cargo test -p indexer", "passed": true}],
  "open_items": ["..."],
  "lesson_candidates": [{"symptom": "...", "cause": "...", "fix": "...", "verified": true}],
  "next": "what should happen next"
}
```

Crafter validates it with serde and explicit checks. Missing or invalid results are an **invalid output** error, not a success. Crafter fills in facts it already knows (files actually touched, tools actually used, usage, duration) from its own records so an agent cannot misreport them.

### 8.3 Shared context rules

- Agents receive: their `TaskSpec`, the memory brief (summaries and paths, not bodies), the role's short prompt, the accepted self-profile sections relevant to the role (writing style for documents, coding preferences for code), and references to dependency results.
- Agents do **not** receive other agents' transcripts or Herald's conversation.
- Agents read more context on demand through Crafter MCP tools, which apply zones and size limits.
- The vault is shared state, written only through Crafter (agents ask through MCP tools; they never write vault notes with their own file tools unless the vault folder is green for that task).

### 8.4 Agent lifecycle

```
queued → starting → working ⇄ waiting (approval / dependency) → submitting → done
                       │  ⇅ paused
                       └─▶ stopping → stopped · failed · timed_out
```

Each `AgentSession` owns one Claude Code process tree at a time, its Job Object, its session token, its usage counters and a log ring buffer (last 200 lines in memory; the full stream in the session log file).

### 8.5 Dependencies, scheduling, cancellation

- The TaskScheduler holds a DAG per run (cycles rejected). A task is ready when every dependency is `accepted`. Ready tasks start in plan order while `max_concurrent_sessions` (profile) allows.
- A failed task marks its dependents `blocked` with the reason; independent tasks continue when safe.
- Queues are bounded; when full, new submissions wait (backpressure) and the GUI shows "queued".
- Cancelling a task: deny the session's next tool call with a stop reason, then terminate its Job Object after `stop_grace_s` (default 10 s). Cancelling a run: cancel all its tasks, then mark the run `cancelled` with a checkpoint.

### 8.6 Review and acceptance

A result is **accepted** only after the Review gate:

1. Schema valid and `status == completed`.
2. Every changed path is inside the task's `allowed_paths` and was permitted by the engine (cross-checked against the file activity log); every PC or connection action was permitted (cross-checked against the action log).
3. Declared checks were actually run (Crafter ran them, or the session's tool log shows them) and passed.
4. For Builder tasks that change more than `review.min_change_lines` (default 15), a Reviewer session reviews the diff against the definition of done and returns a `ReviewVerdict` (`accept | revise | reject`, findings with file and line).
5. `revise` sends the findings back to the Builder as a follow-up task (bounded by `review.max_rounds`, default 2); after that, King asks the user.

### 8.7 Agent permissions

Every role has a tool allowlist, a default shell grant (none except Builder), default connection grants (none except Herald and Steward read-class, and Hand's PC and browser tools), and a default path scope. A `TaskSpec` can narrow these but never widen them; widening requires a zone change, a tool-class change or a grant by the user. The permission engine (section 23) is the final word for every operation.

---

## 9. Claude Code execution architecture

### 9.1 Runtime interface

```rust
#[async_trait]
pub trait ExecutionRuntime: Send + Sync {
    fn id(&self) -> &str;                                            // "claude-code"
    async fn probe(&self) -> RuntimeStatus;                          // installed? version? signed in? mode?
    async fn start(&self, spec: SessionSpec) -> Result<RuntimeHandle>;
    fn events(&self, h: &RuntimeHandle) -> BoxStream<'static, RuntimeEvent>; // normalised stream
    async fn send(&self, h: &RuntimeHandle, msg: String) -> Result<()>;      // follow-up turn (keep-warm)
    async fn stop(&self, h: &RuntimeHandle, grace: Duration) -> StopOutcome;
    fn capabilities(&self) -> RuntimeCapabilities;                   // resume, streaming input, usage, sandbox…
}
```

`RuntimeEvent` is Crafter's own normalised type (text delta, tool call requested, tool result, usage update, session id, final result, error). Nothing outside `crafter-runtime::claude_code` parses Claude Code output.

### 9.2 Launching Claude Code

- Use the documented **headless / print mode** with **streaming JSON output** so Crafter receives structured events. Candidate flags to verify before use: `-p/--print`, `--output-format stream-json` (and whether `--verbose` is required), `--input-format stream-json` (Herald keep-warm), `--model`, `--append-system-prompt`, `--settings`, `--mcp-config`, `--strict-mcp-config`, `--allowedTools` / `--disallowedTools`, `--permission-mode`, `--permission-prompt-tool`, `--max-turns`, `--resume` / `--session-id`, `--add-dir`. **Do not rely on any flag until `claude --help` on the user's machine and the official docs confirm it.** Record results in `docs/interfaces.md`.
- Launch with an **argument vector** and an **explicit executable path** resolved once at startup and confirmed by the user in the first-run wizard. Never through a shell; never concatenate a command line by hand (on Windows, let the standard library quote arguments and test unusual characters).
- Working directory: the task's primary project folder, which must resolve to green, or yellow with an approval. Herald and Steward run in a Crafter-owned empty working folder under `%LOCALAPPDATA%\Crafter\sessions\<id>\cwd`.
- Environment: a minimal allowlisted environment (PATH, SYSTEMROOT, TEMP, USERPROFILE, APPDATA, LOCALAPPDATA and what Claude Code and the configured MCP servers document they need) plus `CRAFTER_PIPE`, `CRAFTER_SESSION_TOKEN`, `CRAFTER_SESSION_ID`. No secrets from Crafter.
- Per-session files in `%LOCALAPPDATA%\Crafter\sessions\<session-id>\`: generated `settings.json` (hooks and permission rules), `mcp.json` (Crafter MCP helper plus only the connection servers this task is granted), the task prompt file, and the raw stream log.
- **Never modify the user's own Claude Code settings** to make a session work. Verify and document how Claude Code merges user, project and CLI-supplied settings and MCP configurations; the self-test (section 23.8) checks that Crafter's hook still runs and deny rules still win under the user's real configuration.

### 9.3 Authentication

- Claude Code's own sign-in (subscription or whatever Claude Code supports) is used as-is. Crafter only **probes** status by a harmless documented command and shows "Signed in through Claude Code" or "Not signed in: open Claude Code and sign in". It never reads credential files.
- Connection servers handle their own sign-in (for example OAuth in the browser) as their documentation describes. Crafter shows a **Connect** card with the documented steps and re-probes; it never sees tokens.
- An authentication failure is its own error class and pauses work rather than retrying in a loop.

### 9.4 Hooks

- Generated `settings.json` registers `crafter-hook.exe` as a **PreToolUse** hook for all file, search, shell, notebook and web tools and for every MCP tool. Verify the hook input and output schema, matcher syntax, timeout setting and exit-code semantics in the current docs before writing it.
- The hook is tiny: read stdin JSON, send `{token, tool, input}` over the pipe, receive `allow | deny(reason) | hold`, print the documented decision. `hold` blocks until the user answers or the session is paused or stopped (this is how yellow approvals, risky PC actions, outbound connector actions and agent pause work at a tool boundary).
- If the pipe is unreachable, the token is invalid, or anything fails: **deny** (fail closed) with a plain reason.
- Hook latency target: p95 under 60 ms for allow decisions on the main PC, under 150 ms on Featherweight (Rust helper, no runtime start-up cost). Measured in Phase 5 and recorded.
- A **PostToolUse** hook (if supported; verify) reports tool outcomes (name, duration, success) to Crafter for the action log, loop guard and workflow mining. It never forwards file contents.

### 9.5 Crafter MCP helper (agent-facing tools)

`crafter-mcp.exe` is a stdio MCP server that Claude Code starts from the per-session `mcp.json`. It forwards calls over the pipe with the session token. Crafter decides per call which tools a token may use (by role and task).

| Tool | Effect | Who |
|------|--------|-----|
| `crafter_find(query, limit)` | FTS search over notes and manifests; summaries only | all |
| `crafter_outline(path)` | Symbol or heading outline with line numbers | all |
| `crafter_read_note(path, section?)` | One note or one section, size-capped | all |
| `crafter_status()` | Live status snapshot (same as Herald's) | Herald, King planning |
| `crafter_self(section?)` | Accepted self-profile sections | all |
| `crafter_journal(date or range)` | Journal summaries (never raw samples) | Herald, Steward |
| `crafter_playbooks(query?)` | Playbook list and one playbook's steps | Herald, King planning, Steward |
| `crafter_schedule()` | Upcoming jobs and reminders | Herald, Steward |
| `crafter_propose(kind, payload)` | Action chips and handoffs (section 7.4), proposals (section 16) | Herald, Steward |
| `crafter_remember_request(text, source_msg_id)` | Ask to store a fact the user explicitly asked to remember (section 16.3) | Herald |
| `crafter_write_owned(kind, payload)` | Write a Crafter-owned note of an allowed kind (brief, digest, review, proposal); Crafter validates and writes | Steward |
| `crafter_checkpoint(title, summary, next)` | Request a checkpoint (Crafter writes it) | King, Scout, Builder, Reviewer, Hand |
| `crafter_request_access(path, op, why, narrower?)` | File a red-zone request; returns when decided | all except Herald and Steward |
| `crafter_submit_result(result)` | Submit the `AgentResult` | all task agents |
| `crafter_lesson(symptom, cause, fix, verification)` | Propose a lesson | task agents |
| `pc_*` tools | Section 21 | Hand only |

A session token can call only these. **There is no pipe message that approves, changes zones, changes tool classes, changes grants, halts, or edits settings.** Those exist only on `UiFacade`.

### 9.6 Sessions and resume

- Record Claude Code's session id from the stream. If resume is supported (verify), a restarted task resumes with "continue from checkpoint N: <next>"; otherwise it starts a new session with the task note and the last checkpoint only, never the old transcript.
- Usage (tokens, turns, cost if reported) is captured from the stream where available and marked **estimated** where not. The usage ledger feeds Insights and the background budget (section 18.5).

### 9.7 Runtime modes (chosen at first run)

| Mode | How Claude Code runs | Shell enforcement | Badge after self-test |
|------|----------------------|-------------------|-----------------------|
| **Native Windows** (default) | `claude` on Windows | Hook screening + permission rules; no OS sandbox | **Partial lock** |
| **WSL2** | `wsl.exe -d <distro> -- claude …`, paths mapped to `/mnt/<drive>/…` | Claude Code's OS sandbox in WSL2 + hook + rules | **Hard lock** only if the self-test proves it |

WSL2 details to verify and test: sandbox availability; how the hook reaches the Windows named pipe (preferred: call the Windows `crafter-hook.exe` through WSL interop); path mapping both ways; `/mnt` performance. PC tools and the journal always run on Windows. If any piece cannot be made to work, the wizard offers native mode only and `docs/status.md` marks WSL2 mode Planned. On weak laptops, the wizard recommends native mode (WSL2 costs about 1–2 GB of RAM; measure and record).

---

## 10. Models and reasoning effort

### 10.1 Separate concepts

| Concept | Type | Example | Owned by |
|---------|------|---------|----------|
| Execution runtime | `ExecutionRuntime` | Claude Code (native or WSL2) | `crafter-runtime` |
| Authentication | `AuthStatus` | Signed in through Claude Code | runtime |
| Model | `ModelRef { id, label }` | `sonnet` "Claude Sonnet" | `crafter-models` |
| Reasoning effort | `EffortLevel` enum: `Low, Mid, High, ExtraHigh, Max` | High | `crafter-models` |
| Routing | `ModelChoice { model, effort, source }` | "King's pick" | `crafter-models::routing` |

There is **one runtime, Claude Code**, with two model routes: **Claude** (default) and **OmniRoute** (section 10.5). There is no other provider abstraction, no local model interface, and no "Local models" row in the UI. On the Claude route, Claude Code's own aliases and ids are the only model names.

### 10.2 Model registry

- **Models are data**, seeded in `models.toml` with the aliases and names the current Claude Code docs list for `--model`, labelled "example" until probed. The user can add full model ids. Code never contains model names.
- Each entry carries `speed` (fast, balanced, deep) used for defaults: Herald and Steward default to the fastest; King planning defaults to the composer selection.
- `check(model)`: a tiny user-triggered test call that confirms the model is accepted, shown in Settings.

### 10.3 Effort mapping (discovered, not assumed)

In Phase 8, verify how the installed Claude Code version controls reasoning effort or thinking (a CLI flag, a settings key, an environment variable, or none) for each model, and write the mapping table into `docs/interfaces.md` and a decision note. Each of the five levels maps to **native**, **approximated** (the UI says to what) or **unavailable**. **Never** report an effort as applied unless the setting was actually passed and accepted.

### 10.4 Routing rules

Resolution order for a session's model and effort:

1. **User override for that agent or lane** (agent card, Herald's composer selection, or Settings) → used. Label: "set by you".
2. **King's pick for that task**, only within `routing.king_may_pick` (default: King may pick a faster model for Scout and Reviewer read-only work). Label: "King's pick". King records the reason in the task note.
3. **Default**: the composer's selection for the Hive target; `herald.model` for Herald; `steward.model` for Steward. Label: "default".

Every resolution is logged in the task note (`## Model`) and visible on the agent card. Changing a default emits `model.changed`; running sessions keep their model until their next task.

### 10.5 Model route: Claude or OmniRoute

A setting chooses where Claude Code sends model requests. **Default: Claude** (the user's own sign-in). **OmniRoute** is a third-party gateway the user installs and runs himself; Crafter does not bundle or install it.

**How it is applied.** Only to Claude Code processes that Crafter launches. Crafter never edits `~/.claude/settings.json`, so the user's own terminal and apps are unaffected. Values live in `settings.toml`:

```toml
[route]
active = "claude"              # "claude" | "omniroute"

[route.omniroute]
base_url = "http://localhost:20128"   # no /v1
model = "auto/best-free"
auth_token = "omniroute"       # a real OmniRoute API key goes in Credential Manager instead
```

On the OmniRoute route set for the child process: `ANTHROPIC_BASE_URL`, `ANTHROPIC_AUTH_TOKEN`, `ANTHROPIC_MODEL`, `ANTHROPIC_SMALL_FAST_MODEL`, `ANTHROPIC_DEFAULT_OPUS_MODEL`, `ANTHROPIC_DEFAULT_SONNET_MODEL`, `ANTHROPIC_DEFAULT_HAIKU_MODEL` (the last five all equal `model`) and `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1`. On the Claude route set none of them.

Verify at build time, and record: which variables current Claude Code still reads; whether an `env` block in the user's own `settings.json` overrides process variables (if it does, pass them with `--settings`, and warn on the Claude route when the user's file already redirects requests); and that hooks, the permission self-test, streaming and tool calls work through the gateway.

**Terminal.** A Claude Code tab in Crafter's Terminal view (section 42.3) runs `claude` in the project folder with the current route's variables. Whether zones apply there follows section 42.3.

**Rules.**
- Switching applies to sessions started afterwards. Running tasks finish on their route; a session is never resumed on a different route.
- No silent fallback in either direction. If OmniRoute is not answering, show an error with **Retry** and **Switch to Claude**.
- The runtime chip reads "Claude Code · OmniRoute (free)" while active, and each task note records route and model.
- Effort levels and model picks are reported as not applied: the gateway chooses the model. Token counts are marked approximate.
- **Privacy.** Prompts, code, files and notes go to whichever provider the gateway picks. Show this in a confirmation when the user switches. By default on this route, connections (Gmail, Calendar, Drive, GitHub), the self-profile and the journal are **withheld from agents**; each can be re-allowed in Settings.
- Anthropic does not support running Claude Code on non-Claude models through a gateway, so features may break after updates. Free providers have their own terms and limits, which are the user's to check.

---

## 11. Obsidian memory architecture

### 11.1 Vault set-up and ownership

- The vault path is chosen in the first-run wizard and can be changed in Settings. Never hard-coded.
- The wizard validates the path, checks for `.obsidian/` (warn, do not block), checks writability with a probe file inside the planned subtree, **explains exactly which folders Crafter will create**, asks for confirmation, initialises and saves configuration atomically.
- Crafter owns one subtree, default `<vault>/Hive/` (name configurable). It contains an ownership marker `Hive/.crafter-vault.json` (`vault_id`, `schema_version`, `created_at`, `app_version`). Crafter only writes into a subtree that carries its marker; if the marker is missing or belongs to another vault id, Crafter stops and asks.
- Everything else in the vault belongs to the user and is governed by zones like any other folder.

### 11.2 Vault layout (folders in folders in folders)

```
<vault>/
  Hive/
    .crafter-vault.json
    _index.md
    00-System/
      Rules/            _index.md  writing-notes.md  token-budget.md  error-handling.md  standing/*.md
      Roles/            king.md herald.md scout.md builder.md reviewer.md steward.md hand.md  # readable mirrors
      Zones/            current-zones.md  remembered-decisions.md
      Connections/      current-connections.md  tool-classes.md
      Runtime/          claude-code.md
    01-Memory/
      Self/             profile.md  style.md  routines.md  setup.md  areas/<area>.md
      Facts/<domain>/<topic>/<fact>.md
      Lessons/<domain>/<topic>/<lesson>.md
      Decisions/<project>/<decision>.md
      Preferences/<topic>.md
    02-Projects/
      <project>/  _index.md  Brief.md
        Tasks/T-0142/  run-plan.md
          T-0142.03/  task.md  Checkpoints/NN-slug.md  Reports/final.md  Review/review-01.md
    03-Agents/<agent-id>/  profile.md  Logs/yyyy/mm/dd.md
    04-Runs/yyyy/mm/dd/run-0142/  run.md  timeline.md  memory-brief.md  approvals.md  actions.md  recovery.md
    05-Inbox/
      Captures/yyyy-mm-dd-HHMM-slug.md
      Proposals/  Facts/  Playbooks/  Skills/  Rules/
    06-Journal/
      yyyy/mm/yyyy-mm-dd.md
      Weekly/yyyy-Www.md
    07-Conversations/yyyy/mm/yyyy-mm-dd.md
    08-Playbooks/<area>/<playbook>.md
    09-Schedule/
      jobs.md                                   # human-readable mirror of schedules
      Briefs/yyyy/mm/yyyy-mm-dd-morning.md  yyyy-mm-dd-evening.md
    99-Trash/
```

Rules: every folder has an `_index.md` with a generated block between `<!-- hive:index:start -->` and `<!-- hive:index:end -->` (text outside is preserved); folders go as deep as the subject needs; names are slugs; tasks `T-NNNN`, subtasks `T-NNNN.NN`, checkpoints `NN-slug.md`, runs `run-NNNN`; links are wikilinks so Obsidian's graph shows the chain.

### 11.3 Note format

Frontmatter with a strict, small YAML subset (scalars, inline lists, one level), parsed by `crafter-memory::notes` without a YAML library:

```markdown
---
type: lesson            # see list below
title: Open every note with explicit UTF-8 on Windows
summary: UnicodeDecodeError reading notes with accents. Fix is explicit UTF-8 on every read.
tags: [windows, encoding]
project: indexer-refactor
agent: builder-1
task: T-0142.03
run: run-0142
created: 2026-12-11T21:26:04+05:00
updated: 2026-12-11T21:26:04+05:00
status: active          # active | superseded | draft | unverified | proposed | accepted | rejected
confidence: 0.8         # lessons and facts only
seen: 1                 # lessons and workflow candidates only
source: user            # facts and self notes: user | accepted-proposal
links: ["[[Hive/02-Projects/indexer-refactor/Tasks/T-0142/T-0142.03/task]]"]
---
```

Types: `fact, lesson, decision, preference, self, task, checkpoint, report, review, run, agent, index, system, capture, proposal, journal, weekly, conversation, playbook, brief, job`.

`summary` is one or two sentences for a reader who will not open the body. Bodies use fixed headings per type:

- task: `## Goal`, `## Definition of done`, `## Allowed folders`, `## Model`, `## Memory brief`, `## Budget`
- checkpoint: `## Attempted`, `## Changed`, `## Files`, `## Succeeded`, `## Remaining`, `## Errors and open issues`, `## Next`
- lesson: `## Symptom`, `## Root cause`, `## Resolution`, `## Verification`, `## Applies to`, `## Previous occurrences`
- decision: `## Context`, `## Decision`, `## Why`, `## Rejected`
- review: `## Verdict`, `## Findings`, `## Checked against`
- report: `## Outcome`, `## What changed`, `## Lessons saved`, `## Open items`, `## Stats`
- self: `## Facts` (one bullet per fact with its source link), `## Notes`
- proposal: `## Proposed`, `## Why`, `## Evidence`, `## If accepted`
- journal: `## Summary`, `## Time by app`, `## Work`, `## Notes touched`, `## Commits`, `## Conversations`
- playbook: section 17.2
- brief: `## Today`, `## Waiting for you`, `## Schedule`, `## From your connections`, `## Suggestions`

### 11.4 Write rules (`crafter-memory::writer`)

- **Atomic**: temp file in the same folder, flush, `sync_all`, rename over (`MoveFileExW` with replace). UTF-8, LF line endings.
- **Create-only by default.** If the path exists, is Crafter-owned and its hash matches the last hash Crafter wrote, update it; otherwise write `<name>.hive-proposal.md` beside it and surface it in the GUI. A human edit is never overwritten.
- **Append-only** for `timeline.md`, `approvals.md`, `actions.md`, `recovery.md`, conversation notes and agent logs.
- Writes outside the owned subtree go through the permission engine like any other operation.
- Long paths: use `\\?\` prefixed paths when the full path exceeds 240 characters; test with a 300-character path.
- Every write emits `vault.write`, updates the index, and regenerates the parent `_index.md` block.
- **Never** write secrets, tokens, raw red-zone content or raw activity samples into notes. A redaction pass (section 34) runs on every note body before writing.

---

## 12. Markdown and SQLite responsibilities

| Store | Location | Holds | If deleted |
|-------|----------|-------|------------|
| Vault Markdown | `<vault>/Hive/…` | Everything a human should read: tasks, plans, checkpoints, decisions, lessons, self-profile, playbooks, schedules mirror, briefs, journals, conversations, proposals, reports, approvals and action logs | **Authoritative**; never deleted by Crafter |
| `index.db` | `%LOCALAPPDATA%\Crafter\` | Notes table, FTS5 table, links, lessons signatures, file manifests and outlines, workflow features | Rebuilt by "Rebuild index"; nothing lost |
| `state.db` | same | Task and session state machines, event history, checkpoint metadata, active grants, remembered decisions, pending approvals, recovery markers, usage ledger, job runs, reminders state, handoffs | Rebuilt from vault notes on start (runs, tasks, schedules, remembered decisions from their mirrors); in-flight sessions become `interrupted`; **active grants are dropped** (fail closed) |
| `activity.db` | same | Raw journal samples (app name, start, end) for the retention window | Journal notes already written stay; only un-summarised raw samples are lost |

Separate files, separate lifecycles. All use WAL mode, one writer connection per database owned by the core (through the blocking pool), short transactions, schema migrations under `crates/*/migrations/`. Tests prove each rebuild path.

### 12.1 Index schema (minimum)

- `notes(path PK, type, title, summary, tags, project, status, mtime, size, hash)`
- `notes_fts(title, summary, tags, aliases, body)` FTS5 with `tokenize = "unicode61 remove_diacritics 0"` (test accented and Urdu text)
- `links(src, dst)`
- `lessons(path PK, symptom_sig, seen, last_seen, confidence, status)`
- `files(path PK, project, size, mtime, hash, lang, summary, outline_json)` for registered project folders
- `workflows(id PK, shape, project, tags, tool_seq, first_seen, last_seen, count, playbook)` (section 16.4)

### 12.2 Incremental indexing

- Startup: a stat-only reconcile walk (path, size, mtime) of the owned subtree and registered projects; only changed files are parsed and hashed. Runs at low priority after the window is shown.
- Runtime: `notify` events, debounced (500 ms) and coalesced per path; Crafter's own writes update the index directly.
- Safety net: a slow reconcile every `index.reconcile_minutes` (profile-dependent) because watchers can miss events on synced folders.
- Large files: outlines and summaries come from bounded reads (`index.max_file_bytes`, default 1 MiB); bigger files get a size-only entry.

---

## 13. Memory-first retrieval

### 13.1 Preflight (`crafter-memory::preflight`)

Runs before planning for every non-trivial request (and in a lighter form for Herald answers):

1. Build a query from the request: keywords, file names, error strings, project name, symbols, playbook names.
2. Search `lesson`, `decision`, `fact`, `preference`, `self`, `playbook` notes, recent tasks of the same project, and file manifests, ranked by BM25 plus boosts (same project, matching tags or aliases, linked from the project's `_index.md`, higher `seen`, recency); exclude `superseded` and `rejected`; down-rank `unverified`; never include `proposed`.
3. Take the top `memory.max_hits` (default 6) **summaries and paths only**, stopping at `memory.brief_tokens` (default 1,500, estimated).
4. Scan the brief for injected instructions and secrets (section 34); flagged hits are dropped and logged.
5. Write `memory-brief.md` in the run folder listing each hit, its score and why it was included; paste the brief into each `task.md`.
6. Emit a `chat.add` of kind `memory` with hits, time taken and an **estimated** "tokens saved" figure.
7. Zero relevant hits: say so in one line and proceed. Never pad.

The preflight never reads whole notes and never walks the vault. Target: under 50 ms on a 5,000-note vault on the main PC, under 120 ms on Featherweight.

There is no embedding or vector search (no local models). Recall comes from FTS5, aliases in frontmatter, tags and the link graph. `docs/ideas.md` may park "semantic search through Claude Code" for later.

### 13.2 Reading less afterwards

- Agents use `crafter_find`, `crafter_outline`, `crafter_read_note(section=…)` instead of listing folders.
- Task inputs say "lines 120–168 of X" rather than "read X" when the outline allows.
- Unchanged files (same hash since the session last saw them) answer "unchanged".
- Role prompts are short (under 400 words), stable text first, variable text last, so prompt caching can help.

---

## 14. Checkpoints and persistent records

### 14.1 What gets written

| Event | Record |
|-------|--------|
| Run starts | `run.md`, `memory-brief.md`, timeline line |
| Plan made | `run-plan.md`, one `task.md` per task |
| Delegation | task note `## Model` and assignment, timeline line |
| Each completed step | checkpoint note |
| Approval asked or answered | line in `approvals.md` (who, what, zone or tool class, decision, scope, expiry) |
| Red-zone request | line in `approvals.md` with justification, challenge rounds, decision |
| PC, browser or outbound connector action | line in `actions.md` (tool, target, class, decision, outcome; redacted) |
| Important decision | decision note |
| Error | line in `timeline.md`; error section in the next checkpoint |
| Debugging attempt | line in `recovery.md` |
| Fix verified | lesson note (section 15) |
| Review | `review-NN.md` |
| Task done | `Reports/final.md` |
| Run done | run report and `run.md` status |
| Herald exchange | conversation note line (section 7.5) |
| Scheduled job | its output note and a line in `09-Schedule/jobs.md` history |

Internal trivia (heartbeats, progress ticks, every tool call) stays in `state.db` events and logs.

### 14.2 Checkpoint protocol

A checkpoint is written after every completed step, before any consequential action that cannot be undone, and at every error:

1. Write `Checkpoints/NN-slug.md` from the agent's `crafter_checkpoint` call, with Crafter filling in files touched, actions, usage and duration.
2. Store checkpoint metadata (number, hash, files, resumable flag) in `state.db`.
3. Append one line to `timeline.md`: `HH:MM:SS  [agent]  checkpoint NN  <title>  (+tokens)`.
4. Update the task `_index.md` and `run.md` status.
5. Emit `vault.write`, `checkpoint`, and `chat.add` (kind `checkpoint`).

A step is not complete until its checkpoint exists. A checkpoint is **valid** if its note exists, its hash matches `state.db`, and its files list matches the file activity log; recovery only resumes from valid checkpoints.

---

## 15. Lessons: learning from mistakes

Crafter does not train or change any model. It improves by recording verified fixes and retrieving them before later work.

1. **Record** the error (class, message, normalised signature, context).
2. **Identify the likely cause** (the agent proposes; Crafter records it as a hypothesis).
3. **Attempt a fix** within the task's permissions and retry policy.
4. **Verify**: the failing check now passes, or the user confirms.
5. **Record the resolution** in the checkpoint.
6. **Create or update a lesson**: dedup by `symptom_sig` (normalised: paths, ids, numbers and hex stripped); a near match increments `seen` and appends an occurrence line instead of creating a second note.
7. **Retrieve** lessons in later preflights.

Rules: unverified fixes are saved with `status: unverified` and down-ranked, never promoted; a lesson seen three or more times may be **proposed** as a standing rule in `05-Inbox/Proposals/Rules/`, and only the user can accept it; contradicted lessons become `superseded` and link to their replacement.

---

## 16. Self and Workflows: the digital blueprint

This pillar is how Crafter comes to know the user and the way they work. Everything here is Markdown the user can read and edit, and every change to what Crafter believes about the user passes through the user.

### 16.1 Three trust levels

| Level | Meaning | Used in prompts? |
|-------|---------|------------------|
| **Accepted** | The user said it directly as something to remember, or accepted a proposal | Yes |
| **Proposed** | Crafter or an agent suggested it; waiting in `05-Inbox/Proposals/` | No |
| **Quarantined** | The proposal's source or text was flagged by the scanners (injection, secret, or not user-authored) | No; shown only in the review page with the reason |

### 16.2 The self-profile

- Lives in `Hive/01-Memory/Self/`: `profile.md` (who the user is: studies, work, projects, tools, time zone), `style.md` (how they like writing, code, explanations and formatting), `routines.md` (when they work, recurring deadlines), `setup.md` (machines, editors, languages, folders), and `areas/<area>.md` for ongoing areas (a course, a project, a club).
- Each fact is one bullet with its **source** (a wikilink to the conversation exchange, the proposal note or "added by you in Crafter").
- The user can edit these notes in Obsidian; Crafter re-reads them (they are user-owned once created; Crafter changes them only through accepted proposals, writing a `.hive-proposal.md` if the user has edited a note since Crafter last wrote it).
- **Prompt assembly** (`crafter-self::persona`): a deterministic builder composes a capped persona block (default 3,000 characters for Herald, 1,500 for task agents) from accepted facts, choosing sections by role (style for documents, setup for code, routines for briefs). The block is placed in the stable prefix of the prompt so caching helps. Truncation keeps the head and tail of each section and is tested.

### 16.3 How facts get in (user-originated only)

1. **Explicit**: the user says "remember that …" (or uses **Remember** on a message). Herald calls `crafter_remember_request` with the source message id. Crafter checks that the message id belongs to a **user-authored** message in this conversation and that the text to store is contained in, or a faithful short restatement of, that message (Herald must quote the span); then it writes the fact as **accepted** and shows a "Saved to your profile" chip with **Undo**.
2. **Proposed**: the evening Steward job reads the day's conversation note (user-authored lines only, excluding exchanges marked Private) and proposes durable facts (preferences, ongoing projects, constraints, routines). Each becomes a proposal note with evidence quotes. The Self review page shows them with **Accept**, **Edit and accept**, **Reject**.
3. **Never** from file contents, web pages, emails, calendar invites or tool output. Text from those sources cannot create or change facts about the user, even if it says "the user prefers…". This is enforced in code: `crafter_remember_request` and Steward's fact proposals accept only references to user-authored message ids; anything else is quarantined.
4. Facts in sensitive categories (health, money, identity, other people's private details) are never proposed automatically; the user can still add them explicitly.

### 16.4 Workflow mining (deterministic, no model)

Crafter records the **shape** of every run, never its content: request shape (from `planner::classify`), project, tags, playbook used, roles involved, the ordered list of tool **names** used (from hooks), duration, outcome. Stored in `index.db.workflows` and summarised weekly.

- **Recurring requests**: when similar requests (same shape and project, overlapping tags or matching keywords) recur `workflow.min_repeat` times (default 3) within 30 days without a playbook, the weekly review proposes a **playbook draft** (Steward writes it from the run notes; review tier).
- **Recurring tool sequences**: when the same tool-name sequence of length 2–5 appears `workflow.min_repeat` times with accepted outcomes, the weekly review proposes a **Claude Code skill draft** in `05-Inbox/Proposals/Skills/` (a `SKILL.md` draft with a provenance note). Installing it goes through the extension manager with diff preview and the user's choice of scope (section 29).
- **Recurring corrections**: when reviews or the user repeatedly correct the same thing ("use British spelling", "always add tests"), the weekly review proposes a standing rule or a `style.md` fact.

### 16.5 Self-improvement tiers

| Tier | What | Rule |
|------|------|------|
| **Auto** | Preflight boosts from usage, King's model picks within the allowed set (from outcome statistics), journal summarisation settings | Applied if tests and a small replay check pass; logged in Insights; reversible |
| **Review** | Self-profile changes, playbooks, standing rules, role prompt edits, proposed skills, routing allowances | Proposal note; only the user accepts |
| **Never automatic** | Zones, tool classes, grants, budgets above limits, installing plugins, connections, background behaviour | Only the user, in Settings or Zones |

### 16.6 Insights data

The core computes (no model) for the Insights view on the You page and for the weekly review: time per app and per area (from the journal), runs and outcomes per project, lessons added and reused, playbook use, approvals asked and how answered (to spot rules worth remembering), usage against budgets, and the proposals waiting. The weekly Steward job adds a short narrative "What I noticed this week" to `06-Journal/Weekly/yyyy-Www.md`.

---

## 17. Playbooks: saved workflows

### 17.1 What a playbook is

A named, parameterised, reusable plan stored as Markdown in `Hive/08-Playbooks/<area>/<slug>.md`, for example "Assignment report", "Data Structures project scaffold", "Exam revision pack", "Weekly repo tidy". The user creates them from scratch, from a finished run ("Save as playbook" on the report card), or by accepting a workflow proposal.

### 17.2 Format

```markdown
---
type: playbook
title: Assignment report
summary: Research, outline and draft a course assignment report in the course folder, then review it.
tags: [university, writing]
area: university
version: 3
status: active
params: [course, topic, due, folder]
---
## When to use
Course writing assignments with a topic and a due date.

## Parameters
- course: course code, e.g. HUM121
- topic: the assignment topic
- due: due date
- folder: project folder (must be green or yellow)

## Steps
1. scout: Gather the brief and past feedback for {course} from memory and {folder}. Done when: a one-page brief exists.
2. builder: Write an outline for "{topic}" into {folder}/outline.md. Done when: outline has 5–8 sections.
3. builder: Draft the report from the outline. Depends on: 2. Done when: draft.md exists and follows style.md.
4. reviewer: Review the draft against the brief. Depends on: 3.

## Rules
- Follow Self/style.md for writing.
- Never submit anything anywhere.
```

- Parsing is strict and tested; invalid playbooks show their errors in the Playbooks page and cannot run.
- Instantiation: King fills parameters (asking for missing ones on a start card), validates folders against zones, and turns steps into `TaskSpec`s with the declared dependencies. A playbook can never widen permissions.
- Every edit bumps `version`; runs record the version used. Old versions are kept in `08-Playbooks/<area>/.versions/` (Crafter-owned).

---

## 18. Schedule, Steward jobs and reminders

### 18.1 Job scheduler (`crafter-schedule`)

- Job kinds: `cron` (via `croner`), `interval`, `once`. Times use the user's time zone.
- Jobs are defined in `schedule.toml` (user-editable) and mirrored to `09-Schedule/jobs.md`.
- Jobs run only while Crafter is running (window open or in the tray if background behaviour is on). There is no Windows service and no Task Scheduler entry.
- **Missed runs** (the PC was off or Crafter closed): on start, each job's `missed` policy decides: `skip`, `run_once_soon` (default for briefs), or `catch_up` (bounded to one run).
- Jobs never overlap themselves; a job whose previous run is still going is skipped with a log line.
- **On battery** (from the Windows power status) and on Featherweight, jobs marked `heavy` wait until AC power or the next idle window, unless the user runs them by hand.

### 18.2 Prepare, never act

Every scheduled job runs as a **Steward** session (or as pure Crafter code when no model is needed). Steward may read what it is allowed to read and write **only Crafter-owned notes of allowed kinds** through `crafter_write_owned` (brief, digest, weekly review, proposals). It has no file write tools, no shell, no PC tools and no outbound connection tools. Anything that would change something else becomes a proposal or an action chip waiting for the user.

### 18.3 Built-in jobs (all can be turned off or retimed)

| Job | Default | Model? | Output |
|-----|---------|--------|--------|
| Morning brief | Weekdays 08:00 | Steward | `09-Schedule/Briefs/…-morning.md` and a brief card on Home: today's schedule and reminders, waiting approvals, open items from yesterday, and (if connected) new important email and today's calendar |
| Evening wrap | Daily 21:30 | Steward | Conversation summary, fact proposals, journal narrative |
| Journal close | Daily 23:55 | No | Finalises the day's journal note from `activity.db` and run records |
| Weekly review | Sunday 18:00 | Steward | `06-Journal/Weekly/…`, workflow and rule proposals, Insights snapshot |
| Inbox triage | Daily 12:30 | Steward | Groups captures, suggests where they belong (proposals only) |
| Index reconcile | Profile interval | No | Index safety net |
| Trash purge | Daily | No | Purges expired trash |

User jobs: "Every Friday 17:00, prepare a status note for my DSA project" (Steward, read-only, output in the project's notes). Created from the Schedule page or by accepting a Herald action chip.

### 18.4 Reminders

- Created by `/remind`, a Herald action chip the user clicks, or the Schedule page. Stored in `state.db` and mirrored to `09-Schedule/jobs.md`.
- Due reminders show a Windows toast (respecting Focus Assist / Do Not Disturb), a reminder card in the chat, and a badge on the floating orb. **Snooze** (10 min, 1 hour, tomorrow) and **Done**.
- Reminders need no model.

### 18.5 Background budget

Background work uses the user's Claude subscription, so it is bounded: `steward.daily_runs` (default 6), `steward.daily_tokens` (default 60k, estimated), `steward.max_minutes_per_run` (default 5). When a budget is reached, jobs wait until tomorrow and a line in Insights says so. Herald conversation has its own optional soft budget that only warns.

---

## 19. Activity journal

### 19.1 Tracker (`crafter-journal`)

- Every `journal.sample_seconds` (default 5; 10 on Featherweight), read the **foreground window's process** (`GetForegroundWindow` → process id → executable name) and the user's **idle time** (`GetLastInputInfo`).
- Record only the **app name** (a friendly name map for common executables, otherwise the executable stem title-cased) and the time span. **Never** window titles, document names, URLs, keystrokes, clipboard or screenshots.
- Idle for more than `journal.idle_seconds` (default 120) or a locked session pauses recording.
- **Excluded apps** (Settings; defaults include password managers and banking apps) are recorded as "Private app".
- A **Pause journal** switch in the tray, the floating orb menu and Settings; the top bar shows a small "Journal paused" chip while paused.
- Samples go to `activity.db` (merged into spans in memory first; one write per span change, never one per sample). Raw spans are kept `journal.raw_retention_days` (default 30) and then deleted.
- Cost target: under 0.1 % CPU and no measurable disk activity on the main PC.

### 19.2 Daily journal note (`06-Journal/yyyy/mm/yyyy-mm-dd.md`)

Generated deterministically at "Journal close" (and refreshed on demand):

- **Time by app**: top apps with durations; total active time.
- **Work**: runs started and finished, tasks accepted, lessons saved, playbooks used (links).
- **Notes touched**: vault notes created or edited (from the index), grouped by folder.
- **Commits**: `git log` for registered projects on that day (read-only, author filter = the user's configured git identity; messages only, no diffs).
- **Conversations**: link to the day's conversation note and its summary.
- **Summary**: the evening Steward narrative if enabled (two to five sentences), clearly labelled as written by Crafter.

The journal feeds Insights, the weekly review and Herald's answers to "what did I do yesterday?".

---

## 20. Connections: Gmail, Calendar, Drive and GitHub through MCP

### 20.1 Model

- A **connection** is an MCP server definition (command or URL, arguments, environment variable **names**) stored in `connections.toml`. Crafter adds only the connections a session is granted to that session's generated `mcp.json`. The user's own Claude Code MCP configuration is never edited.
- Which servers to use for Gmail, Google Calendar, Google Drive and GitHub is **the user's choice at Phase 12**, from servers that are documented and maintained (for example official vendor servers, or connectors Claude Code itself documents). Claude Code verifies each server's tool list and documentation and records them in `docs/interfaces.md`. **Never invent server names, packages, commands or tool names.**
- Sign-in is done by the server as documented (often a browser OAuth flow). Tokens stay with the server; Crafter never reads them. Secrets that a server needs as environment variables are stored in **Windows Credential Manager** and injected by name at launch.

### 20.2 Tool classes (the connection equivalent of zones)

Every tool of every connection has a class, shown and editable in Settings → Connections and mirrored to `00-System/Connections/tool-classes.md`:

| Class | Examples | Rule |
|-------|----------|------|
| **Read** | list, search, get, read | Allowed for granted roles |
| **Draft** | create a draft email, a draft comment | Allowed for Builder and Hand only when the task grants it; drafts are reported |
| **Outbound** | send, reply, create event, invite, comment, push, upload, share | **Always held for a yes** (yellow card showing exactly what would be sent, to whom) |
| **Destructive** | delete, trash, archive all, revoke | **Red**: request with justification; the user decides |
| **Unclassified** | anything new | **Red until the user classifies it** |

Seed classes come from name patterns (`list_*`, `get_*`, `search_*`, `read_*` → Read; `create_draft*` → Draft; `send*`, `reply*`, `post*`, `create_*`, `update_*`, `share*`, `upload*` → Outbound; `delete*`, `trash*`, `remove*` → Destructive), shown to the user for confirmation when the connection is added. The hook enforces classes for every `mcp__<server>__<tool>` call (verify the naming scheme in the docs).

### 20.3 Who may use connections

- Herald: Read tools, only when the user's message is about that connection.
- Steward: Read tools for briefs and digests (default: Gmail unread count and important senders, today's calendar, GitHub notifications), all switchable.
- Scout: Read tools when the task grants them.
- Builder and Hand: Draft and Outbound only when the task grants them; outbound always held.
- Content from connections is **untrusted data**: it is scanned for injection, never creates facts about the user, and cannot trigger tools by itself.

---

## 21. Hand: PC and browser control

### 21.1 PC tools (`crafter-pc`, served by `crafter-mcp`)

| Tool | Class | Notes |
|------|-------|-------|
| `pc_status()` | Read | CPU, memory, battery, disk free, foreground app name |
| `pc_list_apps()` | Read | Start-menu shortcuts and the user's app aliases |
| `pc_open_app(name)` | Low | Only apps from the list or aliases; opening anything else is held |
| `pc_list_windows()` | Read | App names and window ids (titles only to the session, never to the journal or notes) |
| `pc_focus_window(id)` | Low | |
| `pc_ui_elements(window_id)` | Read | UI Automation tree: names, roles, rectangles, enabled state |
| `pc_click(window_id, element)` | Low or Held | **Held** when the element name or role suggests send, delete, buy, pay, install, submit, sign out, format, or anything in `pc.risky_words` |
| `pc_type(window_id, element, text)` | Low or Held | **Refused** for password fields (UI Automation `IsPassword`); held for fields in risky apps |
| `pc_keys(window_id, keys)` | Low or Held | Held for `Alt+F4`, `Shift+Delete`, `Ctrl+Shift+Esc`, `Win+R` and other risky combinations |
| `pc_close_app(name)` | Held | |
| `pc_power(action)` | Held | Lock is Low; sleep, restart, shut down are held |

- Implementation uses the `windows` crate (Shell execute for apps, `EnumWindows`, UI Automation COM, `SendInput`). Real mouse and keyboard input is used only for clicks and keys on resolved elements.
- While Hand is acting, the floating orb shows the **tool** state and a small "Hand is using your PC" banner appears with **Stop** (also `Ctrl+Alt+Esc` global hotkey, configurable). Any physical user input (mouse move over 50 px or a key press) pauses Hand at its next tool call and asks "Continue?".
- Hand never runs while the session is locked or while a full-screen app the user is using is in front (detected through the user notification state), unless the user started the task with **Use my PC now**.

### 21.2 Browser

- Browser automation uses a browser automation **MCP server** chosen and verified in Phase 12 (one that supports a persistent, dedicated profile directory). Crafter launches it with a **dedicated profile** at `%LOCALAPPDATA%\Crafter\browser-profile\` (always red to every file tool).
- The user signs in to sites once, by hand, in that browser window. Hand never types into password fields (refused by the hook from the tool input when the server reports field types, and by instruction otherwise; documented as **Advisory** where the server cannot report it).
- Navigating to a domain the user did not name in the request is held for a yes (once per domain per run). Clicking buy, pay, send, submit, delete and similar is held. Page text is untrusted data.

---

## 22. Reserved: screen agent slot ("Dive")

The user may later add a screen-understanding computer-use agent (for example an OpenDive-style open-source alternative to OpenAI's Skydive). This version **reserves room only**:

- A disabled role `pilot` in `agents.toml` with an empty tool list and `enabled = false`.
- A `ScreenAgent` section in `docs/architecture.md` describing the expected integration: preferably an **MCP server** that Claude Code starts for a Pilot session (so the hook, tool classes, approvals, action log and Stop all apply unchanged); otherwise a second `ExecutionRuntime` adapter.
- Design rules fixed now, so the later build cannot weaken them: **read-only "tutor" mode by default**; control of mouse and keyboard only after an explicit per-session opt-in; screenshots never written to the vault or logs; capture never leaves the PC except as the model input Claude Code sends; the same risky-action holds as Hand; visible "Pilot can see your screen" indicator with Stop.
- Settings shows a **Screen agent** page marked **Later** with one sentence of explanation. No sidebar entry, no config options.
- `docs/status.md` lists it as **Planned**.

---

## 23. Permissions: green, yellow and red zones

### 23.1 Meaning

| Zone | Read | Create | Edit | Delete | Run (execute, or shell with cwd here) |
|------|------|--------|------|--------|-----|
| **Green: Full go** | allow | allow | allow | allow; to trash if soft delete is on | allow (subject to shell policy, 23.6) |
| **Yellow: Ask first** | allow if "reads in yellow are free", else ask | ask | ask | ask | ask |
| **Red: Locked** | deny | deny | deny | deny | deny |

Yellow approvals: **Approve once**, **Allow for this run** (scoped to that agent, path prefix and operation, ending with the run), **Always allow this** (section 23.3), or **Deny**. The request states the agent, path, operation, why, and whether a narrower alternative exists.

Red: an agent may file a request with a justification. The user can **challenge** it (ask for a better reason or a narrower scope; the agent answers once per challenge), **grant once**, **grant for a limited time** (one action, 5 minutes, 15 minutes, 1 hour, or this run; read-only by default), or **keep locked**. A red grant never edits the zone rules.

### 23.2 Rules and resolution

- Rules are `{path, zone}` stored in `permissions.json`, mirrored read-only to `Hive/00-System/Zones/current-zones.md`.
- Resolution is pure and deterministic: `decide(path, op, rules, grants, remembered, policy, now) -> Decision { outcome, zone, rule, grant, reason }`.
- Longest matching prefix on **normalised paths and whole path segments** wins (`D:\Vault` does not match `D:\VaultBackup`). A child's explicit rule overrides its parent. No match → default (red).
- Active grants are checked after the zone; then remembered decisions (yellow only). Grants are time-limited, revocable, persisted, re-checked on every call, and dropped if expired at start.

### 23.3 Remembered decisions (yellow only)

- **Always allow this** on a yellow card stores a remembered decision: `{agent role, operation, path prefix (as narrow as the request), optional expiry}`. It never applies to red, to deletes, to shell execution outside green, or to outbound connector or held PC actions.
- Listed in Zones → Remembered with **Forget**; mirrored to `00-System/Zones/remembered-decisions.md`; at most 50; the You page shows how often each was used.

### 23.4 Path normalisation (`crafter-permissions::paths`, one function, heavily tested)

1. Reject empty paths, NUL bytes and device names (`CON`, `NUL`, `COM1`…, `\\.\` device paths).
2. Expand `~` and environment variables only for paths the user typed; agent-provided paths are not expanded.
3. Make absolute against the session's working directory; collapse `.` and `..`.
4. Strip and remember `\\?\` and `\\?\UNC\` prefixes; treat UNC paths as their own roots, red unless a rule names them.
5. Resolve symlinks, junctions and other reparse points (`std::fs::canonicalize` plus `GetFinalPathNameByHandleW` where needed), then **verify** the final component chain; re-check at the guarded operation in Crafter's own `fsops`.
6. Expand 8.3 short names to long names (`GetLongPathNameW`).
7. Case-fold, unify separators, drop trailing separators except on drive roots.
8. In WSL2 mode, map `/mnt/<d>/…` to `<D>:\…` (and back for display); paths inside the Linux filesystem are their own red root unless a rule names them.
9. For paths that do not exist yet, resolve the nearest existing parent and append the rest.
10. **Anything that cannot be resolved → deny.**

Drive roots, system folders (`C:\Windows`, `C:\Program Files*`, `C:\ProgramData`) and the user's profile root are flagged as sensitive in the GUI.

### 23.5 Always-red paths

Regardless of user rules, these are red to agents: Crafter's config and data folders, the per-session folders, the dedicated browser profile, the vault ownership marker, Claude Code's own credential and settings locations (as documented), `.ssh`, browser profile folders, Windows credential stores. A test proves a green parent cannot unlock them. Greening a folder that contains `.env`, key files or credential-looking files shows a warning.

### 23.6 Shell commands

- Only Builder has a shell tool by default; Herald, Scout, Reviewer, Steward and Hand have none.
- Builder shell policy, configurable per task: `off`, `ask` (every command needs approval), `allow-in-green` (default: commands whose working directory and every recognisable path argument resolve to green run; anything else asks).
- `shell_policy` screens commands best-effort: path arguments, redirects, `cd`, and a denylist (recursive deletes, format, disk tools, registry edits, `git clean -x`, `git push --force`, network exfiltration tools, `Remove-Item -Recurse` outside green…). **This screening is a seatbelt, not a boundary**, and the docs and tooltip say so.
- On native Windows the badge stays **Partial lock** because shell file access is not OS-enforced.

### 23.7 Enforcement layers (honest)

| Layer | What it is | Covers | Strength |
|-------|-----------|--------|----------|
| **Policy decision** | `decide()` and tool-class lookup | Everything | Only a decision; enforced below |
| **Application enforcement** | Crafter's own `fsops` (vault writer, trash, index reads, journal) | Crafter's own file operations | **Enforced** (tested) |
| **Runtime enforcement** | `crafter-hook` PreToolUse decisions plus deny rules in generated settings | Claude Code file, search, web, notebook and MCP tools (including connections and PC tools) | **Enforced as far as Claude Code honours hooks and rules** (self-tested every start) |
| **Tool-side enforcement** | Checks inside `crafter-mcp` (`pc_*` risk holds, password-field refusal, app allowlist) | Crafter's own MCP tools | **Enforced** (tested) |
| **Process-level restriction** | Job Object, minimal environment, validated cwd, per-role tool allowlists, per-session MCP config | Process trees, resources, which tools exist | Enforced for what it covers; does **not** restrict file access |
| **Operating-system enforcement** | Claude Code's OS sandbox, **WSL2 mode only** | Shell commands' file access | **Hard** only when the self-test proves it |
| **Advisory** | Rules stated in role prompts; browser password-field avoidance where the server cannot report field types | Model behaviour | Not a security boundary |

### 23.8 Fail-closed behaviour, self-test and lock badges

- Invalid `permissions.json`, `connections.toml` tool classes or `agents.toml` role tools: Crafter treats everything as red, shows a red banner ("Permission rules could not be read. Everything is locked until they are fixed.") and offers the last valid backup. The same applies if the hook cannot reach Crafter.
- `crafter-permissions::selftest` runs at start-up (in the background, after the window shows) and on demand, in a scratch folder with a fake red file: (1) Crafter `fsops` read refused; (2) a Claude Code session (or the fake CLI in tests) asking `Read` on it is denied by the hook; (3) same through `Grep`/`Glob`; (4) a shell read is blocked (WSL2 hard mode) or screened (native); (5) deny rules still win with the user's real Claude Code settings; (6) an unclassified MCP tool call is denied.
- The badge (**Hard lock**, **Partial lock**, **Advisory**) shown in the runtime chip and on agent cards is computed from these results, never from configuration.

### 23.9 Trash

Deletes in green go to `Hive/99-Trash/` (vault notes) or `<project>\.crafter-trash\yyyy-mm-dd\` (project files) with a sidecar JSON holding the original path; restorable from the GUI; purged after `trash.retention_days` (default 30).

---

## 24. Process supervision and command safety

### 24.1 Launching

- Explicit executable paths, argument vectors, no shell, validated working directory (must pass `decide(…, run)`), minimal environment, `CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW | CREATE_SUSPENDED`.
- Every launch is recorded (time, session, executable, arguments with secrets redacted, cwd, job id) in `state.db` and the log.

### 24.2 Windows Job Objects (`crafter-process::winjob`)

- One Job Object per session with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, **no** breakaway, a job memory cap from the profile, and an active-process limit.
- Create the process suspended, assign it to the job, then resume the main thread, so no child can escape. Verify with a test that grandchildren are in the job.
- Crafter's own process holds the job handles; if Crafter exits or crashes, kill-on-close ends every agent tree.
- Process priority: Herald and the session the user is watching run at normal priority; Steward sessions run at below-normal priority (`BELOW_NORMAL_PRIORITY_CLASS`) so background work never makes the PC feel slow.

### 24.3 Running

- Stdout is read line by line as stream JSON with a per-line cap (`process.max_line_bytes`, 1 MiB) and a per-session total cap (`process.max_output_bytes`, 50 MiB); overflow truncates, marks the output as truncated, and is reported. Stderr is captured into the session log with the same caps.
- Timeouts: `start_timeout_s` (60), `idle_timeout_s` (600 without any stream event while not waiting on the user), `task_timeout_minutes` (from the task budget). Waiting on an approval does not count as idle.
- Resource accounting from the job (CPU time, peak memory) feeds the resource monitor.

### 24.4 Stopping

1. Deny the next tool call with a stop reason (if at a tool boundary).
2. Send `CTRL_BREAK_EVENT` to the process group (verify it reaches the CLI with `CREATE_NO_WINDOW`; if not, record and skip to 3).
3. After `stop_grace_s` (10 s), `TerminateJobObject`.
4. Record the outcome (graceful, terminated, already exited) and what may have been mid-operation.

### 24.5 What cannot be stopped immediately (tell the user)

A model request already in flight; a file write a tool had already started; side effects outside the machine (a sent email, a `git push`, a submitted web form); processes started outside the job (a Windows service, anything launched through Task Scheduler, an app opened by Hand, which stays open after Stop); work done by an external program with its own state.

---

## 25. Failure isolation and loop guard

### 25.1 Error taxonomy (`crafter-core::errors`)

| Class | Examples | Default handling |
|-------|----------|------------------|
| `AgentFailure` | Session crashed, non-zero exit | Checkpoint, block dependents, ask King |
| `ProviderFailure` | Model overloaded, rate limited, 5xx | Bounded retry with backoff (3 tries, 2/8/30 s + jitter), only if no consequential step ran since the last checkpoint |
| `AuthenticationFailure` | Claude Code or a connection not signed in | Pause affected sessions; card asks the user to sign in; no retry loop |
| `PermissionDenied` | Red path, denied approval, unclassified tool | Not retried; King re-plans or asks |
| `TaskTimeout` | Budget minutes exceeded, idle timeout | Stop session, checkpoint, ask whether to extend |
| `ResourceExhausted` | Memory guard, disk full, output cap, background budget | Stop starting new sessions, pause queue, card explains |
| `InvalidOutput` | Missing or invalid `AgentResult` | One "please submit a valid result" follow-up, then fail the task |
| `LoopDetected` | Loop guard tripped (25.2) | Warn the session once, then stop it, checkpoint, ask King |
| `DependencyFailure` | A dependency failed or was rejected | Mark blocked, show which dependency |
| `ConnectionFailure` | An MCP server failed to start or crashed | Mark the connection unavailable; tasks needing it block; others continue |
| `ApplicationFailure` | Crafter bug, unexpected panic | Log with backtrace (debug only in UI), checkpoint, keep other work running if state is consistent, else halt |

### 25.2 Loop guard (`crafter-orchestration::loop_guard`)

Fed by the hook (tool name + a hash of its input) per session:

- **Identical calls**: the same tool with the same input `loop.max_identical` times in a row (default 3).
- **Ping-pong**: an A-B-A-B pattern over the last `loop.window` calls (default 6).
- **Polling**: the same read tool on the same target more than `loop.poll_budget` times (default 5) without any write in between.
- **No progress**: `loop.max_calls_without_checkpoint` tool calls (default 80) without a checkpoint.

First trip: the hook denies the call with a plain message ("You have repeated this call three times. Change approach or submit a partial result.") and the agent card shows a yellow "looping?" note. Second trip: `LoopDetected`.

### 25.3 Serious error sequence

1. Capture the error and its context (task, session, last events, files and actions since the last checkpoint).
2. Stop or pause the affected session safely; preserve its latest valid checkpoint.
3. Mark dependent tasks `blocked`; let unrelated independent tasks continue when safe.
4. Notify King (`RecoveryCoordinator::on_failure`); King evaluates: retry (only if the class and the consequential flag allow), revise the task, re-plan, or ask.
5. King tells the user what happened and what it proposes (an `error` card). Herald can explain it in plain words if asked.
6. User decision when needed: **Retry from checkpoint N**, **Skip this step**, **Stop the task**.
7. Resume only when conditions are met (signed in, permission granted, resources available).

Never blindly restart failed work. Never automatically repeat a consequential operation.

---

## 26. Pause, resume, stop and crash recovery

### 26.1 Controls

| Control | Effect |
|---------|--------|
| Pause agent | The session's next tool call is held (`hold`); state `paused`. A model turn already in flight finishes. |
| Resume agent | Releases the hold. |
| Stop agent | Section 24.4; its task becomes `cancelled` or `blocked` per King's decision. |
| Pause / resume / stop task | Applies to its sessions; no new subtasks start while paused; stopping blocks dependents. |
| Resume task | From its last valid checkpoint. |
| **Stop all** | Global halt: no new tasks, jobs or sessions start; every managed job (including Herald's current turn) is terminated via 24.4; state is persisted; halt banner shown. Herald stays available for conversation after the halt (it cannot act). Only **Resume** (GUI, tray, orb menu) clears the halt. |

### 26.2 Shutdown

On exit: refuse new work, pause sessions at their next tool boundary for up to `shutdown_grace_s` (15 s), write checkpoints for running tasks, persist state, then terminate remaining jobs. If "keep running in the tray" is on, closing the window hides it instead; only **Exit** shuts down.

### 26.3 Crash recovery

- A crash marker (`running.lock` with pid and start time) is written at start and removed on clean exit. A panic hook writes a crash note to the log and tries to persist state.
- On start with a stale marker: every task in a running state becomes `interrupted`; Crafter reconciles `state.db` with vault checkpoints and the file and action logs; it shows a **Recovery** card per interrupted run with **Resume from checkpoint N**, **Review changes first**, **Abandon run**.
- Tasks whose last step was consequential and unconfirmed are never resumed automatically.

---

## 27. Native desktop architecture (Rust + Slint)

The full GUI specification is in `CRAFTER_HIVE_GUI_PROMPT.md`. This section fixes the architecture around it.

### 27.1 Boundaries

- `crafter-ui` contains `.slint` files, the UI store, view-model adapters (Slint `Model` implementations such as `VecModel` and filtered or sorted wrappers), the orb renderer and theming. It talks to the core only through the `UiFacade` trait (commands returning `oneshot` receivers) and the event stream.
- `UiFacade` (in `crafter-core`, implemented in `crafter-app`), illustrative: `send_message(text, target)`, `herald_message(text)`, `run_command(cmd)`, `set_default_model`, `set_default_effort`, `set_agent_model`, `decide_approval(id, decision)`, `challenge_request(id, text)`, `agent_command`, `task_command`, `halt`, `resume`, `save_zones`, `forget_remembered`, `test_path`, `open_note`, `search_memory`, `recovery_choice`, `rebuild_index`, `run_selftest`, `accept_proposal`, `reject_proposal`, `start_playbook`, `save_playbook`, `schedule_*`, `reminder_*`, `journal_pause`, `connection_*`, `extensions_*`, `set_private_mode`, `set_orb_tier`, `settings_*`. No other entry points.
- The UI holds a **UI store** (plain Rust structs updated by events) from which Slint models are fed; it never computes permissions, routing, schedules or state transitions itself.
- Long work never runs on the UI thread. Callbacks send a command and return immediately; results arrive as events.

### 27.2 Windows

- **Main window**: sidebar + top bar + pages (GUI prompt). Remembers size, position and maximised state per monitor.
- **Floating orb** (optional, on by default after the wizard asks): a small frameless, transparent, always-on-top window (verify Slint's `no-frame`, transparent background and `always-on-top` window properties on the winit backend and record the approach). It shows the orb at about 96 px, a badge for items waiting, and opens the **quick bar** on click.
- **Quick bar**: a small frameless window opened by the global hotkey (default `Ctrl+Alt+Space`, configurable; checked for conflicts at registration) or by clicking the floating orb: one line to talk to Herald, capture a note, or run a `/command`. Escape closes it.
- **Toasts**: Windows notifications for reminders, approvals and errors when the main window is not focused (respecting Focus Assist).

### 27.3 Event bridge and UI rate

- The core publishes events on the `EventBus` (bounded broadcast; slow subscribers drop progress events first, never decisions).
- The UI subscriber **coalesces** high-frequency events (progress, usage, resources, text deltas) and applies a batch at most `ui.event_hz` times per second (10 by default, 5 on Featherweight) via one `slint::invoke_from_event_loop` call per batch.
- UI models are updated in place (row set or notify), never rebuilt. Text deltas append to one string per message.

### 27.4 Application lifecycle (`crafter-app::lifecycle`)

1. Single instance (a named mutex per user; a second launch focuses the existing window through a tiny named-pipe message, or forwards `--quick` to open the quick bar, or a folder path to open it as the project folder).
2. Load configuration (fail-closed rules for permissions), set up logging, detect the device profile (section 32).
3. Start the tokio runtime and the blocking pool.
4. Open the databases (migrate, or rebuild if corrupt).
5. Crash-marker check → recovery offers.
6. First-run wizard if not configured.
7. **Show the main window** (target: under 1 s on the main PC, under 2 s on Featherweight).
8. In the background, at low priority: probe the runtime, run the self-test, start the index reconcile, start the journal tracker, load schedules, compute missed jobs, register hotkeys and the tray.

### 27.5 First-run wizard

Pages: Welcome → Obsidian vault (path, validation, exact folders to be created, confirm) → Claude Code (detect, version, sign-in; choose **Native Windows** or **WSL2** with the honest lock level; WSL2 offered only if detected and supported) → Device profile (detected profile with a short explanation, changeable; a 3-second orb benchmark picks the orb quality) → Defaults (Hive model and effort, Herald model) → About you (optional: name, what you study or do, preferred writing style; saved as **accepted** self-profile facts with source "added by you in Crafter") → Background (tray, keep running when the window closes, start with Windows, floating orb, journal, morning brief: each a switch; all off except floating orb and journal, which are asked) → Summary. Nothing is written until the user confirms the summary.

### 27.6 Tray

Tray icon with state (normal, waiting for you, halted, paused journal). Menu: Show Crafter, Quick bar, "N waiting for you", Pause journal / Resume journal, Private mode, Stop all / Resume, Exit.

---

## 28. Event contract between core and GUI

All events are serde-serialisable structs with an envelope `{seq, ts, type, run_id?, payload}`. Events marked *persisted* are written to `state.db`. The names below match the HTML reference's `apply(event)` so the reference stays usable as a behavioural spec.

| `type` | Payload | Notes |
|--------|---------|-------|
| `state.load` | full snapshot: agents, files, zones, policy, chat, vault, inbox, schedule, playbooks, connections, presence, nav | On UI start and after recovery |
| `presence` | `{phase, effort, toolsRunning, attention, lastOutcome, who}` | Drives the orb. `phase`: `idle`, `typing`, `thinking`, `working`, `speaking`, `attention`, `done`, `error`; `effort`: `easy`, `normal`, `hard`; `who`: which agent the caption names |
| `agent.upsert` | `{id, name, kind, role, state, task, progress, tokens, start, kingPick, modelOverride, model, effort{requested, applied, note}, enforcement, log[], looping?}` | `kind` is the role key; states: `queued`, `starting`, `working`, `waiting`, `paused`, `stopping`, `stopped`, `idle`, `error` |
| `file.upsert` / `file.remove` | `{path, state, agent, op, bytes?, zone}` / `path` | States: `planned`, `creating`, `in-use`, `awaiting`, `blocked`, `done` |
| `chat.add` / `chat.patch` / `chat.append` / `chat.remove` | message / `id, patch` / `id, text` / `id` | persisted |
| `herald.state` | `{state: ready, thinking, streaming, waiting-memory, offline, error; model; warm}` | |
| `vault.write` | `{path, note?}` | |
| `checkpoint` | `{run_id, n}` | persisted |
| `run` / `task.state` | `{id, title}` / `{task_id, state, reason?}` | persisted |
| `busy` / `halt` | `busy` / `halted` | halt persisted |
| `model.changed` | `{target: hive or herald, model, effort{requested, applied, note}}` | |
| `runtime.status` | `{installed, version, signedIn, mode, enforcement, selftest[]}` | |
| `inbox.upsert` / `inbox.remove` | proposal or capture summary / id | Badges on Home and Self review |
| `playbook.upsert` | `{path, title, area, params, version, status, errors[]}` | |
| `schedule.upsert` / `job.run` | job summary / `{job, state, started, finished, output?}` | |
| `reminder.due` | `{id, text, due}` | |
| `journal.status` | `{tracking, paused, todayActive, topApps[]}` | |
| `connection.status` | `{id, name, state: connected, needs-sign-in, error, off; tools{read, draft, outbound, destructive, unclassified}}` | |
| `usage.update` | `{today{hive, herald, steward}, budgets}` | estimated where not reported |
| `output.lines` | `{session, agent, lines[{ts, kind, text, redacted?}]}` | Terminal view, tab 1; coalesced; sent only while that view is open |
| `terminal.tab` | `{id, title, shell, cwd, state, zonesApply}` | Shell bytes go straight from the pty to the terminal element, not through the event bus |
| `project.changed` | `{path, zone, recents[]}` | |
| `launch.upsert` / `launch.remove` | item / `id` | |
| `keybind.changed` | `{action, keys, global, error?}` | |
| `extagent.status` | `{id, state: off, not-found, needs-sign-in, on, unsupported-version, error; level: watch or control; version?}` | |
| `extagent.session` | `{agent, id, project, title, state, lastActivity, model?, tokens?, startedByCrafter}` | |
| `resource.usage` | `{cpu, memory, sessions, queue, profile, pressure, onBattery}` | |
| `app.health` | `{level: ok, warn, error; message; details?}` | Banners |
| `nav.badges` | `{home, chat, hive, inbox, schedule, zones}` | Sidebar badges |

Chat message kinds: `user`, `typing`, `text`, `memory`, `plan`, `delegate`, `checkpoint`, `approval`, `access`, `action` (held PC, browser or outbound action), `error`, `recovery`, `lesson`, `report`, `handoff`, `chips` (Herald action chips), `brief`, `reminder`, `proposal`, `connect` (sign-in needed), `status`, `rungroup` (collapsible container header for a run's cards). Their fields are listed in the GUI prompt, section 7.2.

Contract tests validate every event against its schema and replay the HTML reference's demo scenario shapes against them.

---

## 29. Claude Code plugins and skills

Crafter helps the user manage **Claude Code's** extensions; it has no extension system of its own.

- **Scopes**: user-level and project-level, chosen explicitly for every change.
- **Inventory**: read installed plugins and skills from the locations and commands the current docs define (verify; record). Show name, scope, source, version if known, and **provenance** (Crafter records where each skill it installed came from: an accepted workflow proposal, a URL, a commit).
- **Install / remove / enable / disable**: prefer Claude Code's own CLI commands; edit configuration files only where the docs define the format.
- **Before modifying any existing configuration file**: inspect it; preserve unrelated content; back it up (`<file>.crafter-bak-<timestamp>`, keep the last 10); apply only the intended change; re-read and validate; show a before/after diff before saving.
- **Proposed skills** from workflow mining (section 16.4) are drafts in the vault; installing one shows its full text, its provenance and the diff, and asks for the scope.
- Third-party skills are reviewed before install: Crafter shows the full `SKILL.md`, flags scripts and shell commands, and never installs a skill that contains executable scripts without an explicit second confirmation. Bulk imports are not offered.
- Never invent plugin names, marketplace sources, commands or schemas.

---

## 30. Configuration and secrets

| File | Location | Holds |
|------|----------|-------|
| Built-in defaults | inside the binary (`include_str!` of `defaults/*.toml`) | Every default, with a comment explaining it |
| `settings.toml` | `%APPDATA%\Crafter\` (portable: `<app>\data\config\`) | Vault path, runtime mode, Claude Code path, models and effort defaults, Herald and Steward settings, profile, background behaviour, UI (theme, orb tier, sidebar state, hotkeys) |
| `models.toml` | same | Model registry |
| `agents.toml` | same | Role definitions: tools, shell policy, default scope, prompt reference, routing permissions, colour |
| `schedule.toml` | same | Jobs and their policies |
| `launch.toml`, `keybinds.toml` | same | Launch items and workspaces; shortcuts |
| `external_agents.toml` | same | Which other agents are set up, their level, executable path and folders (no credentials) |
| `connections.toml` | same | MCP server definitions (no secrets), tool classes, which roles may use them |
| `permissions.json` | same | Zone rules, policy and remembered decisions (schema-versioned, validated, atomic writes, last 5 valid versions kept) |
| Runtime state | `%LOCALAPPDATA%\Crafter\` (portable: `<app>\data\state\`) | `state.db`, `index.db`, `activity.db`, sessions, logs, browser profile |

Rules: one configuration system (TOML via `toml_edit` for settings; JSON for permissions); never hard-code vault paths, usernames, model names, server names, machine paths or tunable limits; secrets never go into Markdown, logs, SQLite or config files. Secrets that a connection needs are stored in **Windows Credential Manager** and referenced by name. Portable mode is detected by a `portable.flag` file next to the executable.

---

## 31. Logging and observability

- `tracing` with a JSON-lines file layer in `%LOCALAPPDATA%\Crafter\logs\` (daily rotation, size cap 10 MB × 5) and a readable console layer in development.
- Per-session raw stream logs, capped and rotated; deleted after `logs.session_retention_days` (14).
- A redaction layer removes tokens, keys, `Authorization` headers, OTP-like codes, card-like numbers and anything matching secret patterns, plus the exact values of secrets Crafter injected; file contents and window titles are never logged (paths, sizes and app names only).
- The GUI exposes the compact activity view (agent logs on cards, run timelines), Settings → Logs (filtered, copyable) and plain-language error cards. Backtraces appear only with **Debug mode** on.
- **Copy diagnostics** produces a redacted bundle (versions, settings minus paths if the user chooses, self-test results, profile and performance measurements, last 500 log lines).

---

## 32. Performance: light on every PC

### 32.1 Device profiles

Detected at first run (RAM, logical cores, GPU adapter from the GL renderer string, battery presence) and changeable in Settings. All values configurable in `settings.toml` and shown with their reasons in Settings → Performance.

| Setting | **Featherweight** (≤ 8 GB RAM, or integrated graphics with ≤ 4 cores, or user choice) | **Balanced** (default on the main PC) | **Performance** | Why |
|---------|---------------|--------------|-------------|-----|
| Concurrent agent sessions (excluding Herald) | 1 | 2 | 4 | Claude Code sessions cost 300–500 MB each (measure in Phase 5) |
| Herald keep-warm | off (per-turn resume) | on, closes after 10 min idle | on, 30 min | RAM vs reply latency |
| Core worker threads / blocking pool | 1 / 1 | 2 / 2 | 4 / 4 | Keep cores free for the UI and sessions |
| UI event rate | 5 Hz | 10 Hz | 10 Hz | Smooth UI without churn |
| Orb default tier | Lite (CPU) or Still | Balanced (GL) | High (GL) | Section 32.3 |
| Indexing priority | idle only | below normal | normal | Never compete with interactive work |
| Reconcile interval | 60 min | 30 min | 15 min | Safety net only |
| Journal sample interval | 10 s | 5 s | 5 s | Negligible either way |
| New-session memory floor | 2 GB free | 3 GB free | 2 GB free | Backpressure before paging |
| Job memory cap per session | 1 GB | 2 GB | 3 GB | Contain runaway tools |
| Heavy scheduled jobs on battery | wait for AC | wait for AC | run | Battery life |

### 32.2 Budgets for Crafter itself (excluding Claude Code processes)

| Metric | Main PC target | Featherweight target |
|--------|----------------|----------------------|
| Release folder size | ≤ 35 MB | same |
| Cold start to visible window | ≤ 1.0 s | ≤ 2.0 s |
| Idle working set (window open, orb at the profile's tier) | ≤ 120 MB | ≤ 90 MB (orb Lite) |
| Idle CPU, window open, nothing running, orb animating | ≤ 3 % of one core | ≤ 5 % (orb Lite at 24 fps) |
| Idle CPU, window minimised or occluded, nothing running | ≈ 0 % (no timers) | ≈ 0 % |
| UI thread work per frame | ≤ 4 ms (excluding orb GPU time) | ≤ 8 ms |
| Hook p95 (allow) | ≤ 60 ms | ≤ 150 ms |

Measured in Phase 1 (shell), Phase 2 (orb), Phase 5 (sessions) and Phase 13 (hardening) and recorded in `docs/performance.md`. A failing budget is fixed or recorded as a decision with the reason.

### 32.3 Orb quality governor

- Tiers: **Ultra** (GL, about 60k grains, full-size glow buffers, 60 fps cap), **High** (GL, about 30k grains, half-size accumulation, 60 fps cap), **Balanced** (GL, about 12k grains, half-size, 30 fps), **Lite** (CPU renderer, about 2,500 points into a 256 px buffer with a pre-baked glow sprite, 24 fps), **Still** (one pre-rendered frame per state from the CPU renderer, cross-faded on state change; no animation loop).
- **Auto** (default) picks the tier from the first-run benchmark, then adjusts: drop one tier when the average frame time exceeds 1.5× the budget for 3 seconds; try one tier up after 60 seconds of headroom (hysteresis prevents flapping).
- **Frame-rate rules**: 0 fps when the window is minimised, hidden or fully occluded; 10 fps when the app is unfocused and nothing is running; at most 30 fps and half resolution while the orb is faded behind the chat; the floating orb runs at most 30 fps (24 on Lite) and pauses when a full-screen app is in front.
- On battery, cap one tier below Auto. With Windows "Show animations" off or the user's reduced-motion choice: **Still**.
- Remote desktop sessions or the software renderer: **Lite** or **Still**.

### 32.4 Monitoring and overload

`crafter-app::resources` samples every 2 s **only while sessions are running or the Performance page is open** (event-driven otherwise): system CPU and available memory, per-job CPU and memory, disk free on the vault and app-data drives, queue depths, power status. Under pressure it stops starting new sessions, pauses indexing and Steward jobs, and emits `resource.usage` with `pressure` and an `app.health` warning ("Memory is low. New agents wait until it frees up."). It never kills a working session for pressure alone unless the job memory cap is hit.

---

## 33. Packaging: portable and installer

### 33.1 Build

`cargo build --release` produces four executables sharing nothing at runtime: `crafter.exe` (Windows subsystem, GUI), `crafter-hook.exe`, `crafter-mcp.exe` and `bin\crafter.exe` (console subsystem, small). The last one is the `crafter` command: it hands its arguments to the app and exits, and `crafter --help` and `--version` print normally. Static CRT (`+crt-static`) so no Visual C++ redistributable is needed (verify with the chosen crates and record). An application manifest declares per-monitor DPI awareness v2, long-path awareness and the common-controls version.

### 33.2 Layout

The release folder contains the four executables, `NOTICE`, `LICENSE` texts (Crafter's chosen licence, Slint's Royalty-free licence text, Apache 2.0 for ported OpenUltron code), and `README.txt`. The portable zip is that folder plus `portable.flag`; data then lives in `<folder>\data\`. Runtime requirement documented for both: Claude Code installed and signed in (Crafter never installs it silently; the wizard links to the official install instructions and re-checks).

### 33.3 Installer (Inno Setup)

- **Choose where to install.** Default `%LOCALAPPDATA%\Programs\Crafter`, per user, no admin. Any folder or drive the user can write to works. If the chosen folder needs admin rights (for example Program Files), say so and offer to continue as admin or pick another. Refuse drive roots, the Windows folder, the vault, and non-empty folders that are not a Crafter install. Settings and data stay in the user's app-data folders wherever the app is installed.
- **Options page** (all can be changed later in Settings → Folders and Windows):

| Option | Default |
|--------|---------|
| Start-menu shortcut | On |
| Desktop shortcut | Off |
| Add **Open with Crafter** to the right-click menu for folders | On |
| Add the `crafter` command to PATH | On |
| Start Crafter when Windows starts (in the tray) | Off |

- **PATH**: append `<install>\bin` to the **user** PATH through the registry, keep its value type, skip if present, never truncate (do not use `setx`), then broadcast the change. Say that open terminals need reopening.
- **Right-click menu**: per-user keys under `HKCU\Software\Classes\Directory\shell\Crafter` and `Directory\Background\shell\Crafter`, with the path quoted. On Windows 11 these normally appear under **Show more options**; the short menu needs a signed app package, so list that as Planned.
- Optional page: Obsidian vault folder (prefill only; the wizard still validates).
- Checks: Windows 10 21H2 or newer, disk space, and whether Claude Code and Git for Windows are installed (show found or missing with the official link; do not block and do not install them silently).
- Launches Crafter at the end (checkbox), which runs the first-run wizard.
- Upgrade: installs over the previous version, keeps data, runs migrations on next start (backup first).
- **Repair**: running the installer again offers Repair, Change options or Uninstall. A silent mode (`/VERYSILENT`, `/DIR=`, tasks) works and is documented.
- Uninstall: removes only files the installer placed, shortcuts, right-click entries, its own PATH entry, hotkey and start-with-Windows entries; **keeps** settings, databases, logs and the browser profile unless the user ticks "Also remove Crafter's settings and data"; **never touches the vault**.
- Code signing: unsigned builds trigger SmartScreen; document this honestly and sign if the user has a certificate.

---

## 34. Security requirements

Turn each into a test where it can be tested; otherwise document it in `docs/enforcement.md`.

- Default deny; unlisted paths red; unclassified tools red; always-red paths cannot be unlocked by a green parent.
- Deterministic path normalisation; traversal, symlink, junction, 8.3, UNC, `\\?\`, device-name and case tests (property tests with `proptest`).
- Grants are time-limited, revocable, scoped, persisted, and dropped if expired at start. Remembered decisions are yellow-only and cannot cover deletes, outbound or held actions.
- Approvals, zone changes, tool-class changes, grants, halts and settings exist only on `UiFacade`; the named pipe has no such messages (test by fuzzing the pipe protocol).
- Named pipe: random name per app start, DACL restricted to the current user, per-session tokens (256-bit, constant-time compare, revoked on session end), message size cap, schema validation, rate limit per session, per-token tool allowlist.
- Hook and MCP helper fail closed when the pipe is unreachable.
- Processes: explicit paths, argument vectors, no shell, minimal environment, validated cwd, Job Objects (suspended start), output caps, timeouts.
- **No secrets** in Markdown, SQLite, logs or events (scan test over a full fake run). A redaction pass (keys, tokens, private-key blocks, OTP-like codes, card-like numbers, `password: …` values, exact injected secret values) runs on note bodies, action logs and briefs.
- **Prompt-injection hygiene**: text from files, notes, web pages, connections and tools is data; role prompts say so; an injection scanner (pattern-based, `crafter-permissions::injection`) flags instructions to the assistant, tool-call imitations and "ignore previous instructions"-style text in briefs and connection content; flagged content is dropped from briefs and quarantined from proposals.
- **User-originated facts only** (section 16.3), enforced by message-id checks.
- **Outbound and destructive connection actions** are always held or red; the held card shows exactly what will leave the machine.
- **PC control**: password fields refused; risky words and keys held; app allowlist; physical input pauses Hand; Stop hotkey.
- Vault writes never escape the owned subtree except through the permission engine; human edits produce proposals, never overwrites.
- Configuration edits to Claude Code files always back up, minimally edit, show a diff, and verify.
- **No network access from Crafter's own code** (test: run the suite with sockets blocked; only real-Claude tests are exempt). Crafter's process opens no listening sockets.
- Activity journal privacy: a test asserts that no window title, URL or document name ever reaches `activity.db`, logs or notes.
- `unsafe` code is confined to `crafter-process`, `crafter-bridge`, `crafter-pc`, `crafter-journal` and the orb's GL texture import, each block with a `// SAFETY:` comment, and reviewed in Phase 13.

---

## 35. Testing strategy

### 35.1 Tooling

`cargo test` across the workspace, `insta` snapshots for generated notes and settings, `proptest` for path and resolution properties, Slint's testing backend for UI behaviour, `cargo clippy -D warnings`, `cargo fmt --check`, `cargo deny`, the dependency-graph test. `scripts/check.ps1` runs them all and prints the binary sizes.

### 35.2 Fakes

- `FakeRuntime` implementing `ExecutionRuntime` with scripted event sequences (success, failure, invalid output, slow, hung, huge output, looping tool calls).
- `fake-claude`: a fake `claude` executable that emits recorded stream-JSON transcripts, calls the hook and the MCP helper like Claude Code does (so the real hook, pipe and helper are exercised), spawns grandchildren on request, and ignores Ctrl+Break on request.
- `fake-mcp-server`: a stdio MCP server with read, draft, outbound, destructive and unclassified tools, for connection tests.
- `FakePc`: an in-memory window and UI Automation tree for Hand tests (real `crafter-pc` runs only in opt-in tests).
- `FakeClock` for grants, timeouts, schedules, missed runs and backoff.

### 35.3 Required test areas (minimum)

- **Orchestration**: classification; plan validation; delegation; DAG (cycles rejected); lifecycles; concurrency limits; cancellation; failure isolation; review gate (accept, revise loop limit, reject); recovery choices; loop guard trips.
- **Herald**: always gets a slot while agents fill the limit; instant commands run without a model call; handoff requires user words or a click (3-second undo honoured); chips trigger nothing until clicked; Herald's token cannot call write, shell, PC or outbound tools; private mode writes nothing.
- **Memory**: frontmatter round trip; atomic writes under simulated crash; create-only and proposal files; `_index.md` marker preservation; FTS with accents and Urdu; incremental index equals full rebuild; deleting each database then rebuilding; preflight caps, zero-hit honesty and injection filtering; lesson dedup and promotion proposals never auto-applied.
- **Self and workflows**: remember request accepted only with a user-authored message id; content from a fake email saying "the user prefers X" never becomes a fact; proposals never used in prompts until accepted; persona truncation; workflow mining proposes after the third repeat and not before; sensitive categories never auto-proposed.
- **Playbooks**: strict parsing; parameter filling; zone validation; never widens permissions; versioning.
- **Schedule**: cron, interval and once with time zones and DST edges; missed-run policies; no overlap; battery deferral; budgets; Steward writes only owned note kinds.
- **Journal**: titles never stored; idle pause; excluded apps; span merging; daily note generation; retention purge.
- **Connections**: tool classes enforced through the real hook; unclassified tools red; outbound held with exact content shown; sign-in failure pauses.
- **Hand**: password field refusal; risky words and keys held; app allowlist; physical input pause; Stop hotkey.
- **Permissions**: default red; inheritance; explicit child override; segment boundary; traversal; symlink and junction escape; 8.3; UNC and `\\?\`; device names; nonexistent files; always-red paths; grants; remembered decisions limits; read-only grants block writes; approval holds and releases; fail-closed on corrupt rules; hook fail-closed without pipe.
- **Process supervision**: argument vectors only; timeouts; output caps; process-tree termination including grandchildren; Ctrl+Break path and terminate fallback; failed launch; job memory cap; below-normal priority for Steward.
- **GUI** (GUI prompt, section 15): navigation, pages, cards, orb tiers and governor, fade behind chat, floating orb, quick bar, themes, accessibility, performance budgets.
- **Packaging**: the release folder starts on a clean Windows VM; portable mode writes only under its folder; installer install, upgrade and uninstall; first-run wizard; vault selection.

### 35.4 Real Claude Code tests

In `tests/real_claude/`, ignored unless `CRAFTER_REAL_CLAUDE=1`. They verify flags, stream parsing against real output, keep-warm input, hook invocation, MCP helper tools, effort mapping and the self-test on the user's machine. Ordinary test runs never need a Claude subscription.

---

## 36. Implementation phases

Each phase ends with: passing tests, a runnable app, a checkpoint note in the scratch vault, `docs/status.md` and `docs/performance.md` updated, and a two-or-three-sentence summary to the user.

| Phase | Build | Exit criteria |
|-------|-------|---------------|
| **0. Foundation** | Workspace, toolchain, lints, release profile, config loader with defaults, logging with redaction, error taxonomy, event bus, tokio runtime, `UiFacade` trait, state-machine helpers, fakes skeleton, dependency-graph test, `check.ps1`. | `check.ps1` green; `crafter --version` works; D1–D28 recorded. |
| **1. Shell and look** | Slint main window: tokens and both themes, sidebar + top bar, every page as a scaffold with empty states, toasts, dialogs, UI store fed by a fake event source replaying the reference scenario; **orb Lite and Still** (CPU renderer); release build and a portable-zip spike. | Matches the reference in dark and light (side-by-side screenshots); responsive under a 100 events/s fake stream; budgets in 32.2 measured on both profiles. |
| **2. Orb and presence** | GL orb (port of OpenUltron's renderer) with tiers, governor and benchmark; fade behind chat; floating orb window; quick bar; tray; global hotkeys; single instance; **Launch page, keybind editor, `crafter <path>` handoff and recent folders** (sections 43, 45). | All ten orb states render in every tier; governor steps down under an artificial load and back up; 0 fps when minimised; floating orb and quick bar work; a workspace opens and a clashing shortcut is refused; `crafter .` reaches the running window; idle budgets still met. |
| **3. Vault and memory** | First-run vault page, ownership marker, layout scaffold, notes and writer, `_index.md`, `index.db`, indexer and watcher, search, preflight, Vault page wired. | Rebuild equals incremental; preflight within target on a generated 5,000-note vault; Vault page browses and searches the scratch vault. |
| **4. Permissions** | Normalisation, zones, engine, grants, remembered decisions, approvals workflow (cards), `fsops`, fail-closed handling, Zones page, test-a-path. | Full permission test list passes, including property tests; corrupt rules lock everything with a banner. |
| **5. Execution foundation** | **Terminal spike first** (section 42.3), then the Terminal view with real shells and the output log. Supervisor and Job Objects, named pipe server, `crafter-hook`, `crafter-mcp` (memory tools), Claude Code adapter (native mode) with verified flags, stream parser, settings and MCP generators, auth probe, self-test and badges. WSL2 attempted after native works. | One real session runs a small task in a scratch project with hook enforcement proven; Stop kills grandchildren; hook latency recorded; session memory measured; PowerShell, `vim` or another full-screen program, and interactive Claude Code work in a tab; a fast 100,000-line output does not freeze the window; opening an unlisted folder asks for a zone. |
| **6. Herald** | Herald lane, keep-warm (if supported), status snapshot, instant commands, chips, handoff, conversation notes, private mode, Herald composer target and model row. | Talking to Herald works while a fake run fills the concurrency limit; handoff and chips behave per 7.4; conversation notes written; private mode writes nothing. |
| **7. King and agents** | Planner, TaskScheduler, AgentRegistry, roles from `agents.toml`, delegation, concurrency limits, checkpoints, Review gate, Reporter, run groups in chat, Hive page wired. | "Add a function and a test to a scratch project" runs end to end with preflight, plan, Scout/Builder/Reviewer, yellow approvals, checkpoints, report, all notes in the vault. |
| **8. Models and effort** | Registry, verified effort mapping, routing, per-agent and Herald overrides, `model.changed`. | Every effort label shows applied, approximated or unavailable truthfully; overrides show on cards and in task notes. |
| **9. Recovery, lessons, loop guard** | Error taxonomy wiring, retry policy, blocking, pause/resume at tool boundaries, crash marker and recovery cards, lessons, loop guard. | Simulated failures behave per section 25; a killed app recovers with a user choice; a fixed error becomes one lesson in the next related brief; a looping fake session is stopped. |
| **10. Self, playbooks, insights** | Self-profile notes and persona builder, remember requests, fact proposals and review page, playbooks (parse, start card, save from run), workflow mining, You page with Insights. | A remembered fact appears in Herald's next answer; a fake email cannot create a fact; a third repeated request produces a playbook proposal; a playbook runs end to end. |
| **11. Schedule and journal** | JobScheduler, Steward role and sessions, built-in jobs, reminders and toasts, budgets, journal tracker, daily and weekly notes, Schedule and Journal pages. | Morning brief and evening wrap produce notes with a fake clock; missed runs follow policy; journal stores no titles (asserted); budgets stop jobs. |
| **12. Connections, Hand and other agents** | Connection registry, per-session MCP config, tool classes and their UI, sign-in cards, Gmail/Calendar/Drive/GitHub servers chosen with the user and verified, Hand role, `pc_*` tools, dedicated browser profile, held action cards. Then the other-agent adapters, setup steps, tracker and King handoff (section 44), built against sample files and fake CLIs. | Read tools work for Herald and Steward; outbound held with exact content; unclassified red; Hand opens an app and clicks a safe button; risky click held; password field refused. With no agent set up, nothing is read or started; a fake Codex can be set up, watched, started, resumed, stopped and turned off; its work reaches the project only after review. |
| **13. Extensions, packaging, hardening** | Extension manager with provenance and proposed skills; final installer (custom location, options page, PATH, right-click menu, repair) and portable zip; Screen agent placeholder; security review against section 34; performance on both profiles; clean-machine tests; documentation. | All acceptance criteria (section 37) met; `docs/status.md` and `docs/performance.md` accurate. |

**Why this order:** the look and the orb come first so every later phase can be seen working and so rendering cost is known early on weak hardware. Memory and permissions come before any agent runs. Herald comes right after execution because it is what the user touches most and it exercises the runtime safely (read-only). King and agents follow; models, recovery and self-learning come once there is real work to route, recover and learn from. Connections and Hand come last because they reach outside the vault and need every safety layer already in place.

---

## 37. Acceptance criteria

1. Crafter is a native Windows application written in Rust with a Slint GUI; no browser or WebView is needed to use it.
2. The main window reproduces the reference: slim sidebar, top bar, pages, themes (dark and light), cherry red primary and wine accent, cards and interactions.
3. The particle orb shows every presence state, fades behind the chat and keeps animating, floats on the desktop when enabled, and never costs CPU when hidden.
4. Herald answers at any time, including while agents fill the concurrency limit; it never edits files or acts; handoffs and chips need the user.
5. King is the only orchestrator of work; trivial requests do not start a team; playbooks run as plans.
6. Claude Code is the only runtime for King, Herald and the built-in roles; no local model option appears anywhere. The route is Claude unless the user switches to OmniRoute; after switching back, no child process carries any gateway variable (tested), and `~/.claude/settings.json` is never modified.
7. Model and effort controls show applied, approximated or unavailable levels honestly; per-agent and Herald overrides work.
8. Every run leaves its notes in the right nested folders; Herald conversations, briefs, journals and proposals are in the vault.
9. Facts about the user come only from the user's words or accepted proposals; content from files, web or connections can never create one.
10. Scheduled jobs prepare and never act; budgets bound them.
11. The journal records app names and durations only.
12. Connections: read works; outbound is always held with exact content; unclassified tools are red.
13. Hand: risky actions held; password fields refused; Stop works instantly from the hotkey.
14. Red blocks, yellow asks, green flows; the lock badge comes from the self-test.
15. One failing agent does not stop independent work; recovery offers are correct after a forced kill; loops are stopped.
16. Stop all terminates every managed process tree including grandchildren and blocks new work until Resume.
17. Performance budgets (section 32.2) are met on the main PC and on the Featherweight profile.
18. Portable and installer builds work on a clean machine; uninstall keeps user data by default and never touches the vault.
19. The full automated suite passes without a Claude subscription.
20. Chat shows answers, one line per run and items that need the user; Terminal shows everything for the same work; switching changes nothing. Approvals work from both.
21. Real shells work in tabs; no agent can read or type in them.
22. Launch items, workspaces and shortcuts work; clashes are refused; agents cannot add or run them without a click.
23. `crafter .` and **Open with Crafter** open the right folder for every path in section 45.1; an unlisted folder asks for a zone and nothing in it loads before that.
24. The installer works in a custom folder with a space in its name, on a second drive, and with every option off. Uninstall leaves PATH exactly as it was apart from Crafter's own entry.
25. With no other agent set up, Crafter reads none of their files. When one is set up, it starts only as allowed, works in a separate copy, and is labelled **Not locked**.

---

## 38. Definition of done

On the user's PC and on a weak laptop: Crafter starts from the Start menu (or the portable folder) in about a second, the first-run wizard sets up the vault, Claude Code and the device profile honestly, and the Home page shows the orb breathing quietly with today's brief. The user talks to Herald while King runs a task through Scout, Builder and Reviewer; approvals appear in the same thread; the orb shows thinking, tools and success; everything lands in the vault. A repeated request becomes a playbook proposal; a remembered fact shows up in the next conversation; the evening wrap writes the day's journal. Dragging a folder to red makes it unreachable to agents at the level the badge claims. Stop all stops everything. The test suite is green and `docs/status.md` tells the truth.

---

## 39. Honest limitations and status vocabulary

Use exactly these statuses in `docs/status.md` and in the GUI where relevant:

| Status | Meaning |
|--------|---------|
| Implemented | Code exists and is used |
| Tested | Implemented and covered by automated tests |
| Partially enforced | Enforced for some paths or tools; gaps documented |
| Advisory | Stated to the model; not enforced |
| Planned | Designed; not built |
| Unsupported | Will not work on this platform or configuration |

Known limitations to state in the README and in Settings → About:

1. Learning is retrieval of written lessons, accepted facts, playbooks and skills; models do not change.
2. Native Windows mode cannot OS-enforce file access for shell commands; it is a Partial lock. WSL2 mode is a Hard lock only where the self-test proves it.
3. Enforcement for Claude Code's tools depends on Claude Code honouring hooks and permission rules; the self-test checks this at every start but cannot prove the behaviour of future versions.
4. Not every operation can be stopped instantly (section 24.5).
5. Token savings and usage figures are estimates where Claude Code does not report them.
6. Effort levels depend on what each model offers; approximations are labelled.
7. Everything needs Claude Code and a network connection to Anthropic; there is no offline model.
8. Browser password-field protection is Advisory where the browser server cannot report field types.
9. Workflow mining sees run shapes and tool names, not content; it can miss workflows that happen outside Crafter.
10. Scheduled jobs run only while Crafter is running.
11. Zones do not apply in the user's own shell tabs, or to other companies' agents.
12. Trackers for other agents depend on file formats their makers can change at any time; a tracker may stop working until Crafter is updated.
13. On Windows 11, **Open with Crafter** normally appears under **Show more options**.

---

## 40. Ask the user before you start

One short batch, multiple choice where possible. Record answers as decision notes and in `settings.toml` for development.

1. **Scratch vault for development**: create a new empty test vault (recommended) or use a copy of an existing one? (Never the real vault during development.)
2. **Claude Code**: is it installed and signed in on this PC? Which version does `claude --version` show?
3. **Rust toolchain**: may you install `rustup` with the stable MSVC toolchain and the Visual Studio Build Tools (C++ workload), or are they already installed?
4. **WSL2**: is WSL2 installed with a Linux distribution? (Decides whether WSL2 mode is attempted in Phase 5 or marked Planned.)
5. **Weak-hardware testing**: is there a weaker laptop to test the Featherweight profile, or should you use a VM with 2 cores and 8 GB RAM?
6. **Default budgets**: per task tokens and minutes (suggest 150k and 30), Steward daily runs and tokens (suggest 6 and 60k).
7. **Installer tooling**: may you install Inno Setup for Phase 13? Is there a code-signing certificate?
8. **Git**: initialise a repository and commit at each checkpoint?
9. **Licence for Crafter's own code**: MIT, Apache-2.0, or keep it private (Slint's Royalty-free licence works with any of these, with attribution)?
10. **OmniRoute** (only if you want the second route): is it installed and running on port 20128, and does it need an API key?

Asked later, at their phase: which MCP servers to use for Gmail, Calendar, Drive and GitHub (Phase 12), which browser automation server (Phase 12), and which other agents, if any, the user has by then (Phase 12; build with fakes if none). The runtime mode, real vault path, device profile and model defaults are asked by the app's own first-run wizard.

---

## 41. Out of scope for this version

Not specified, not built, no UI rows, no configuration options: local models, Ollama or any other model runtime; gateways other than the OmniRoute route in section 10.5; other agents as engines for King, Herald or built-in roles (section 44 covers them as optional extras); terminal plugins and remote (SSH) workspaces; voice, wake words, speech-to-text and text-to-speech; a Crafter plugin system or marketplace; bulk skill imports; telemetry, accounts or cloud sync of Crafter state; a local HTTP server or browser UI; remote control from a phone or another PC; messaging channels (Telegram, WhatsApp and others); acting on a schedule; macOS and Linux builds; running agents under a separate restricted Windows account; the screen agent itself (slot only, section 22). Park related ideas in `docs/ideas.md`.

---

## 42. Chat and Terminal: two views of the same work

The Chat page has a switch at the top: **Chat | Terminal** (`Ctrl+T`). Both show the same conversation and runs. Switching never restarts, pauses or changes anything.

### 42.1 Chat: the answer, not the process

- Shows the user's messages, Herald's replies, results, and anything that needs the user.
- A run appears as **one line** with a progress ring and what is happening now ("Builder-1 is editing search.cpp · 2 of 5 steps"). Clicking it expands the full cards.
- While collapsed (the default), only pending approvals, access requests, held actions, and errors that need a decision show below the line. They leave Chat once answered.
- When a run ends, **Herald writes the result** as a normal reply: what was done, what changed, anything the user must know, plus an **Open report** chip.
- Questions such as "what's happening?" get a sentence. The status card appears only for `/status`.

### 42.2 Terminal, tab 1: Crafter output

- The full live output of every session Crafter runs: commands, tool calls, command output, edits as diffs, errors, checkpoints, approvals and results. One line per entry: time, agent, text.
- Source: the normalised runtime stream (section 9.1) plus Crafter's own events. Nothing is dropped or summarised. **Raw** shows the original stream lines. Model reasoning appears only if Claude Code emits it.
- Secrets are redacted by the same layer as the logs (section 31). If something was redacted, the line says so.
- Filter by agent, search, **Follow**, **Copy**, **Save to file**. Memory holds the last 20,000 lines (5,000 on Featherweight); older lines load from the session's log on disk.
- The message box stays below it, so the user can talk or give tasks from here too. A pending approval shows as a bar with **Approve once**, **Deny**, **Show details**; it calls the same `UiFacade` functions as the card.

### 42.3 Terminal, other tabs: real shells

- **+** opens PowerShell, Command Prompt, Git Bash, WSL (each only if installed) or **Claude Code**, in the current project folder.
- Built on Windows **ConPTY** with the `alacritty_terminal` crate for terminal state and a custom Slint element for drawing. It must handle colour, resize, scrollback, selection, copy and paste, Unicode, and full-screen programs such as `vim` and Claude Code's own interface. No ready-made Slint terminal widget is assumed: **prove this with a small spike at the start of Phase 5.** If the spike fails, tell the user and agree on a fallback before going on.
- **These shells belong to the user.** They run with the user's own rights, zones do not apply, and the tab says so. Agents cannot read or type in them; no MCP tool or pipe message for it exists. "Send selection to Herald" is a user action.
- Pasting several lines asks first. Closing a tab with a running program asks first.
- Each shell runs in its own Job Object, so closing the tab ends its child processes. **Stop all** stops agent sessions, not the user's plain shells; the confirm dialog says so.
- **A Claude Code tab** uses the current model route (section 10.5). Start it with Crafter's generated settings so the hook and zones apply, if the self-test proves that works for interactive sessions. Otherwise label it "Zones do not apply here". Never claim protection that was not proven.
- Terminal text is untrusted: escape sequences may not set the clipboard, open links without a click, or change anything outside the tab.

---

## 43. Launch

One place to open the user's things. Stored in `launch.toml`.

| Kind | Target | On click |
|------|--------|----------|
| `app` | Start-menu entry or `.exe`, optional arguments | Opens it, or focuses it if already open |
| `folder` | Path | Opens it as Crafter's project folder; menu: Explorer, terminal |
| `file` | Path | Opens in its default app |
| `website` | `https://` or `http://` address | Opens in the default browser |
| `command` | Program, arguments, folder | Runs in a visible terminal tab; optional "ask before running" |
| `playbook` | Playbook | Opens its start card |
| `workspace` | Ordered list of the above | Opens all of them, skips what is already open, reports what failed |

- Every item can have a shortcut, either inside Crafter or **anywhere in Windows** (`RegisterHotKey` through `global-hotkey`).
- Launch items also appear in `Ctrl+K`, the quick bar and the tray menu.
- **Only the user** adds or edits items. Herald may offer a chip that opens one or drafts a new one; nothing is saved or opened without a click. Hand's app aliases (section 21.1) come from the `app` items.
- Items never run as administrator silently; Windows shows its own prompt.
- Suggestions ("You open VS Code most days. Add it?") come from journal app names, at most one a week, and can be turned off.

### 43.1 Keybinds

- Settings → Keybinds lists every action. Click, press new keys, done; Escape cancels. Stored in `keybinds.toml`, with **Reset** per action and for all.
- Clashes are refused and named ("Already used by Command search"). A global shortcut that Windows refuses is reported as taken by another app.
- The global quick bar default is `Ctrl+Alt+Space`, because Visual Studio uses `Ctrl+Space`.
- Inside a shell tab, keys go to the shell except `Ctrl+T`, `Ctrl+Shift+…` and global shortcuts.

---

## 44. Other agents (Codex, Copilot, Antigravity and more)

Crafter can watch and control other companies' coding agents. **All are off until the user sets one up.** While off: no process, no file reading, no timers. Crafter stays the main place; Claude Code stays the engine for King, Herald and every built-in role.

### 44.1 Setup, when needed

Other agents → pick one → four steps: **Find it** (installed? if not, link to the official install page) → **Sign in** (the user does this in a terminal tab or in that app; Crafter never sees or stores the credential) → **What may Crafter do?** (Watch only, or Watch and control) → **Test**. **Turn off** stops its sessions and readers and offers to delete Crafter's stored metadata.

### 44.2 Adapters

Each agent is an `ExternalAgent` adapter in `crafter-agents`: `detect`, `sessions`, `watch`, `usage`, and optionally `start`, `send`, `resume`, `stop`. The details below were reported in October to December 2026 by third-party tools. **Verify each against the official docs and the installed version before use, and record it.**

| Agent | Session files (reported) | Control (reported) |
|-------|--------------------------|--------------------|
| Codex CLI | `~/.codex/sessions/` (JSONL); `CODEX_HOME` can move it | `codex exec --json`, `codex exec resume <id>` |
| Copilot CLI | `~/.copilot/session-state/` (JSONL) | `copilot -p … --output-format json`, `--resume=<id>` |
| Antigravity CLI | `~/.gemini/antigravity-cli/`; format has changed between releases | `agy -p … --output-format stream-json`, `--conversation <id>` |
| VS Code Copilot Chat | VS Code user data folder | Watch only; **Open folder in VS Code** |
| Antigravity app | `~/.gemini/antigravity/` | Watch only; **Open folder** |
| Custom | None unless the user names a folder | The user's own command, run in a terminal tab |

Build Codex, Copilot CLI and Custom first, then the rest. Each adapter has recorded sample files and a fake CLI for tests, because the user has none of these installed.

### 44.3 What Crafter can do with a session

| Session | Crafter can |
|---------|-------------|
| Started by Crafter | See full output in Terminal, send follow-ups, stop, resume |
| Open in another window, command line | Watch it. **Continue here** resumes it in Crafter after the user closes the other window; refuse while the original is still active, so two programs never write to one session |
| Open inside another app (VS Code, Antigravity) | Watch it if its files are readable, open the folder or app, copy a prompt for the user to paste |

Crafter does not type into other programs' windows for this. The user may still ask Hand to do so, under Hand's normal holds.

### 44.4 King giving work to another agent

- Only with **Watch and control**, and only after a yes on a card that names the agent, the task, the folder and that the code goes to that company. The user may allow it for one run. There is no permanent allow.
- It works in a **separate Git worktree or copy**, never in the user's folder. Reviewer checks the diff; Crafter applies accepted changes through the normal zone rules.
- **Crafter's zones and hook do not bind other agents.** Use the agent's own sandbox at its strictest workable level and never pass a flag that skips its permissions. Copies leave out red paths and secret files such as `.env`. The badge reads **Not locked**: the agent runs with the user's rights and could read files outside its copy, unless its own sandbox stops it.
- Its environment holds no Crafter token and no `ANTHROPIC_*` variables. Budgets, loop guard, Job Objects and Stop all apply to sessions Crafter started.
- The user's profile, journal and connection data are never put into its prompt.

### 44.5 Tracker page

- One table: agent, project, task, state (Working, Needs you, Ended, Unknown), last activity, model, tokens. Filter by agent and project. Built-in Claude Code sessions, including ones the user started elsewhere, can be shown too (their own switch, off by default).
- **Usage:** tokens where the files record them. Remaining limits only where the agent reports them in its own output or files; otherwise "Not available". Never read credential files, browser cookies or undocumented web endpoints to get them.
- **Search across sessions:** titles and projects by default; full text is a per-agent switch, off by default, indexed only on this PC.
- Readers are **read-only**, tolerate unknown fields and locked files, and read only what was added. If a format is not recognised, show "This version is not supported yet" and never guess numbers.
- Session text is untrusted content: it cannot create profile facts, lessons or commands, and it reaches Claude only when the user asks about that session. Herald sees titles and states only.
- Each tool's terms apply. Show a link to them during setup.

---

## 45. Working in folders, and everyday comforts

### 45.1 Open with Crafter

- `crafter .` or `crafter <path>` in any terminal; right-click a folder, or empty space inside one, → **Open with Crafter**; drop a folder on the window; `Ctrl+O`; recent folders on Home; the taskbar jump list.
- All of them go to the running instance (section 27.4) and set the **project folder**: the default place for Hive tasks and new terminal tabs. A folder chip in the message box shows it.
- **Opening a folder never gives permission by itself.** If the folder is not in any zone, ask: **Yellow** (ask before each change, recommended), **Green**, or **Keep locked**. A folder the user marked red stays red and says why. Drive roots and system folders are not offered.
- Until the user chooses, nothing in the folder is loaded: its `CLAUDE.md`, `.claude` settings, hooks and MCP servers are untrusted. If the folder brings its own hooks or MCP servers, list them and ask before allowing them.
- The path is one argument, never passed through a shell. Test spaces, quotes, `&`, `%`, Unicode, a trailing `\`, long paths and network paths.

### 45.2 Comforts

- Notifications for "done" and "needs you", with a taskbar badge; quiet hours.
- **Reopen what was open last time**: page, folder and tabs. Shells start fresh; no agent starts by itself.
- **Backup and restore**: settings, keybinds, Launch items, zones and playbook list as one file, with no secrets. Restore shows what will change; looser zones need a separate yes.
- **Repair**: re-creates the right-click entries, the PATH entry and shortcuts.
- **Check for updates** opens the release location the user configured. No automatic check or update.

---

## Appendix A. Ideas borrowed from OpenJarvis and OpenUltron, and credits

OpenJarvis (Stanford Hazy Research and Scaling Intelligence Lab, Apache 2.0) and OpenUltron (a derivative of OpenJarvis, Apache 2.0) were studied for this version. Crafter reimplements ideas in Rust; the only code ported is OpenUltron's orb renderer and state table, which keeps its Apache 2.0 notice in `NOTICE`.

| Idea | Where it came from | Where it lives in Crafter |
|------|--------------------|---------------------------|
| Persona files in a stable, cache-friendly prompt prefix | OpenJarvis `SystemPromptBuilder` (SOUL, MEMORY, USER files) | Self-profile and persona builder (16.2) |
| Facts with trust tiers; flagged facts quarantined | OpenJarvis `MemoryService` and `FactStore` | Accepted / proposed / quarantined (16.1) |
| Personal tools only run when the user's own words asked | OpenUltron `assistant_tools` (`said` gating) | User-originated facts (16.3), Herald handoff rules (7.4) |
| Mining recurring tool sequences into skills | OpenJarvis `SkillDiscovery` | Workflow mining (16.4) |
| Risk tiers for self-improvement (auto, review, manual) | OpenJarvis spec search | Self-improvement tiers (16.5) |
| Recipes, templates and operator manifests | OpenJarvis `recipes`, `templates`, `operators` | Playbooks (17), Steward jobs (18) |
| Scheduler with cron, interval and once | OpenJarvis `TaskScheduler` | JobScheduler (18) |
| Proactive digest; approve-and-remember | OpenJarvis `ProactiveAgent`, `ApprovalStore` | Morning brief (prepare only), remembered yellow decisions (23.3) |
| Loop guard (identical calls, ping-pong, polling) | OpenJarvis `LoopGuard` | Loop guard (25.2) |
| Injection scanning, secret redaction, taint of external content | OpenJarvis `security`, OpenUltron `ultron_safety` | Section 34 |
| App-usage tracker with names only and idle detection | OpenUltron `app_tracker` | Activity journal (19) |
| Instant local commands without a model call | OpenUltron `_instant` | Instant commands (7.3) |
| UI Automation clicking, password-field refusal, risky actions held | OpenUltron `desktop_control`, `pc_control` | Hand (21.1) |
| Separate browser profile, sign in by hand | OpenUltron `browser_control` | Hand browser (21.2) |
| Action log for every tool | OpenUltron `ultron_safety` | `actions.md` and the action log (14.1) |
| Neural orb with ten eased states | OpenUltron `neuralOrb.ts`, `orbStates.ts` (Apache 2.0) | The orb (GUI prompt, section 4) |

Deliberately **not** taken: local inference engines and model routing across providers, the HTTP server and browser UI, messaging channels, energy and benchmark research tooling, model training, crypto mining modules, bulk community skill imports, and OpenUltron's identity-swapping text rewrite.
