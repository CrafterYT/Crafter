# Crafter Hive specification package: changelog

## Version 6 (2026-12-21)

Specification rebuild. Nothing here is implemented; these files are the blueprint for Claude Code. v6 adds a personal-assistant pillar (Herald, self-profile, playbooks, schedule, journal) alongside the v5 workshop, moves to Rust and Slint, and borrows proven ideas from OpenJarvis and OpenUltron (credited in Appendix A of the build prompt).

### Added 2026-12-25
- Optional **OmniRoute** model route (build prompt section 10.5, GUI Settings → Model route), off by default, applied only to processes Crafter launches. The HTML preview shows the switch in Settings.
- **Chat | Terminal** (section 42): Chat shows answers and one line per run; Terminal shows the full output and real shells.
- **Launch** page, workspaces and editable shortcuts (section 43).
- **Other agents** (section 44): optional set-up-when-needed tracking and control for Codex, Copilot, Antigravity, VS Code and custom command-line agents.
- **Folders and Windows** (section 45, 33.3): custom install location, `crafter` command, Open with Crafter, repair, backup and restore, recent folders.
- The global quick bar shortcut is now `Ctrl+Alt+Space`; `Ctrl+Space` is taken by Visual Studio.
- The HTML preview has all the new screens. Its shell, launches and agent sessions are examples; nothing really runs.

### Package
- `CRAFTER_HIVE_DASHBOARD_PROMPT.md` is replaced by **`CRAFTER_HIVE_GUI_PROMPT.md`** (Slint instead of PySide6).
- `crafter-hive-dashboard.html` is rebuilt from scratch with OpenUltron's particle orb bundled in (Apache 2.0, credited in the file header).

### CRAFTER_HIVE_BUILD_PROMPT.md (rewritten)
- **All Rust**: one Cargo workspace for the core and the GUI. A tokio core, the Slint event loop on the main thread, and a blocking pool for SQLite and file IO. The helpers `crafter-hook` and `crafter-mcp` are tiny Rust executables.
- **Everything goes through Claude Code.** Local models, Ollama and the provider abstraction are removed. Herald and Steward default to the fastest Claude model.
- **Herald** (new): an always-available chat agent with its own session lane outside King's concurrency limit. It talks, reads memory and live status, explains what agents are doing, offers action chips and hands work to King. It never edits files or acts. Also adds:
  - instant `/commands` that run without a model call
  - keep-warm sessions on stronger PCs
  - daily conversation notes, and a private mode
- **Self and Workflows** (new): a self-profile in `01-Memory/Self/` with three trust levels (accepted, proposed, quarantined).
  - Facts about you come only from your own words or proposals you accept. Text in files, web pages and connections can never create one.
  - Deterministic workflow mining proposes playbooks, Claude Code skills and standing rules.
  - Self-improvement has three tiers: auto, review, never automatic.
- **Playbooks** (new): saved, parameterised workflows in `08-Playbooks/`, started from Chat, the command palette or a finished run.
- **Schedule** (new): cron, interval and one-off jobs with missed-run policies and battery deferral, plus reminders and a daily background budget. A new **Steward** role runs scheduled jobs (morning brief, evening wrap, weekly review, inbox triage) that **prepare, never act**.
- **Activity journal** (new): foreground app names and durations only, with idle detection, excluded apps and a pause switch. It writes daily and weekly journal notes.
- **Connections** (new): Gmail, Calendar, Drive and GitHub run as MCP servers inside Claude Code. Every tool is classed read, draft, outbound or destructive. Outbound actions always wait for a yes, and unclassified tools are locked.
- **Hand** (new): PC and browser control through Crafter's own MCP tools.
  - Uses UI Automation clicks.
  - Refuses to type into password fields.
  - Holds risky words and keys for a yes.
  - Uses a dedicated browser profile.
  - Can be stopped with a global hotkey.
- **Reserved screen agent slot ("Dive")** for a later OpenDive-style agent: an interface, a disabled role and fixed safety rules, nothing more.
- **Remembered yellow decisions** ("Always allow this"): revocable, and never used for red zones, deletes or outbound actions.
- **Loop guard**: catches repeated identical calls, back-and-forth calls, over-polling, and work without checkpoints.
- **Light on every PC**:
  - device profiles (Featherweight, Balanced, Performance)
  - hard budgets for start time, memory, idle CPU and hook latency
  - an orb quality governor that never animates when the orb is hidden
  - background work at below-normal priority
- New events (`presence`, `herald.state`, `inbox.*`, `schedule.*`, `journal.status`, `connection.status`, `usage.update`, `nav.badges`) and new chat cards (`handoff`, `chips`, `action`, `brief`, `reminder`, `proposal`, `connect`, `status`, `rungroup`).
- **Phases**: 0–13. Phase 1 (shell) and Phase 2 (orb) come early so rendering cost on weak laptops is known before any agent runs.
- **Kept from v5 and adapted to Rust**:
  - King and the task and result contracts
  - green, yellow and red zones with path normalisation and self-test lock badges
  - Job Objects, checkpoints, lessons
  - crash recovery, Markdown as the authority, Claude Code plugin and skill management

### CRAFTER_HIVE_GUI_PROMPT.md (new, replaces the dashboard prompt)
- **Look**: Slint UI with bright cherry `#E3173E` as the primary colour and dark wine `#6B1328` as the accent, in dark and light themes. Contrast was measured, and status colours never reuse cherry (the red zone uses vermilion).
- **Navigation**: a slim icon sidebar with ten pages (Home, Chat, Hive, Inbox, You, Playbooks, Schedule, Journal, Vault, Zones) and Settings. A top bar holds the command palette, presence, the waiting count, the runtime chip and Stop all.
- **The particle orb**: a port of OpenUltron's neural orb with ten eased states and five quality tiers.
  - It sits on Home, then fades behind the chat (and keeps animating) when you talk.
  - It can float on the desktop.
  - In the light theme it sits inside a wine "lens".
- **Chat**: Herald plus collapsible run groups. Time order is kept with run continuation segments. The composer has a Herald/Hive target switch, a `/` command menu, and a model and effort row (no local models).
- **New windows**: a quick bar opened by a global hotkey, and a floating orb window.
- **Pages and Settings**: every page and every Settings section is specified, along with performance budgets, accessibility, Slint pitfalls and acceptance tests.

### crafter-hive-dashboard.html (rebuilt)
- Bundles the orb with every tier (WebGL2 for Ultra, High and Balanced; the canvas sphere for Lite; a still frame for Still), an automatic governor and an orb tour.
- Includes every page, the command palette (Ctrl+K), the quick bar (Ctrl+Alt+Space or the floating orb), slash commands, Stop all with a halt banner, and both themes.
- A demo scenario plays: brief, handoff, run with memory, plan, checkpoint, error and lesson, a yellow approval, a red request with a challenge, a held outbound action, review and report. A playbook proposal follows, and Herald answers mid-run.
- Makes no network requests.

## Version 5 (2026-12-12)

Specification overhaul. Nothing here is implemented; these files are the blueprint for Claude Code.

### CRAFTER_HIVE_BUILD_PROMPT.md (rewritten)
- Clean-slate native Windows app (PySide6), single process: Qt UI thread, asyncio core thread, bounded worker pool, supervised Claude Code child processes in Job Objects.
- Queen replaced by **King**, a thin coordinator made of Planner, Scheduler, AgentRegistry, ReviewGate, Reporter, RecoveryCoordinator and UserChannel.
- Roles: King, Scout, Builder, Reviewer (data-driven, right-sized per request). Task and result contracts, dependency DAG, concurrency limits, review and acceptance.
- Claude Code is the only runtime, behind an adapter, with every flag to be verified against the docs and `claude --help`. Hooks and a Crafter MCP server connect agents to Crafter over a named pipe whose tokens cannot approve anything.
- New: model and effort selection (Low, Mid, High, Extra High, Max) with honest effort mapping, King's picks and per-agent overrides. Local models are an interface only and come later as an in-app option.
- Runtime mode chosen at first run: native Windows (Partial lock) or WSL2 (Hard lock only if the self-test proves it).
- Vault Markdown stays authoritative. SQLite is split into a rebuildable `index.db` and a recoverable `state.db`, both moved out of the vault into app data.
- Kept and tightened: green/yellow/red zones (always-red paths, Windows path normalisation, grants, fail-closed), checkpoints, lessons, memory-first preflight.
- Added: error taxonomy and failure isolation, pause/resume at tool boundaries, crash recovery, Claude Code plugin and skill management, configuration layout, logging, performance profiles for the user's PC, PyInstaller plus Inno Setup packaging (portable and installer), testing strategy, phases 0–10, acceptance criteria.
- Removed: Hermes, OpenClaw, Codex CLI and Gemini CLI adapters; the HTTP daemon, SSE and REST API; the browser as runtime UI; the session-secret scheme; the standard-library-only rule; the `.hive/` machine folder inside the vault.

### CRAFTER_HIVE_DASHBOARD_PROMPT.md (rewritten)
- Now a PySide6 widget specification that uses the HTML as a visual reference (no WebView, no HTML app).
- Covers tokens to QSS templates, hive map painting, every card (including the new error and recovery cards), the model and effort row under the composer, per-agent model overrides, Settings dialog, first-run wizard, tray, keyboard, accessibility, UI store and event bridge, performance targets and pytest-qt acceptance tests.
- All harness UI removed.

### crafter-hive-dashboard.html (updated, same design)
- Queen renamed to King. Hermes and OpenClaw agents replaced by a Reviewer; agent colours now come from the role.
- Harness list and "Add a harness" modal replaced by a Runtime section (Claude Code row with its lock badge, plus a "Local models: Later" row).
- Added a model picker and a Low / Mid / High / Extra High / Max effort control directly under the composer, a model override in each agent card, a Settings dialog, an error card, and a Reviewer step in the demo run.
- Removed the live HTTP mode. The file is a standalone prototype with no network access.
