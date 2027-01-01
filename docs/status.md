# Status

Uses only the words from build spec section 39. Updated 2026-12-26, Phase 13.

| Part | Status | Notes |
|------|--------|-------|
| Error classes, ids, clock | Tested | |
| Event contract | Tested | All event names exist. Payloads that belong to later phases are untyped until then. |
| Event bus | Tested | Drops old progress first. If anything else is lost, the subscriber is told to reload. |
| Run states | Tested | The run lifecycle |
| `UiFacade` | Implemented | Halt, Resume, loading the state, saving the look and everything on the Launch page work. Every other command answers that it is not available yet. |
| Settings | Tested | Defaults, user overrides, saving with comments kept. `launch.toml` and `keybinds.toml` work the same way; one that cannot be read is reported and never overwritten. |
| Logging | Tested | JSON lines, daily and size rotation, secrets removed by pattern. |
| Execution runtime trait, `FakeRuntime`, `FakeClock` | Tested | |
| Portable mode | Tested | Data stays below the program's folder. |
| `crafter`, `crafter .`, `crafter <folder>`, `--quick`, `--version`, `--help` | Tested | Reaches the running window or starts it. Settings or the installer puts it on the PATH. |
| One Crafter at a time | Tested | A second start shows the first one. |
| Dependency rules | Tested | |
| Window: sidebar, top bar, themes, palette, dialogs, toasts | Tested | Keyboard and screen-reader names are tested by a program. Trying it with Narrator is **Unverified**. |
| Home, Chat, Hive, Inbox | Tested | With a pretend hive (`crafter-fakes`), which is never shipped. In the real program they are empty, because nothing sends them anything yet. |
| Other pages | Implemented | Scaffolds with an honest empty state |
| Settings page | Implemented | Appearance, Keybinds, Folders and Windows, Background and About work. The other 14 sections say when they come. |
| Launch page | Tested | Apps, folders, files, websites, commands and workspaces. Commands run in a terminal tab. |
| Shortcuts | Tested | Change, reset, search. A clash inside Crafter or with another app is refused by name or reported. |
| Project folder and recent folders | Tested | An opened folder that no rule covers stays locked, and Crafter asks whether to make it yellow. |
| Orb, Lite and Still | Tested | Drawn by the processor |
| Orb, Ultra, High and Balanced | Tested | Drawn by the graphics card. Tested on one card, a GTX 1650. Intel and AMD graphics are **Unverified**. |
| Orb quality by itself | Tested | Measures the PC once, steps down under load and back up. Rests when covered, minimised or behind a full-screen app. |
| Battery and remote desktop rules for the orb | Implemented | **Unverified**: the main PC has no battery, and no remote session was tried. |
| Floating orb, tray, quick bar | Tested | Orb and tray are on at first; Settings, Background switches them off. The orb hides while Crafter's window is in front. Two monitors and other display scales are **Unverified**. |
| Portable zip | Tested | `scripts/package.ps1` unpacks it, starts it and checks where it writes. A clean PC is **Unverified**. |
| Vault: choosing, marker, layout, writer | Tested | Never writes outside its own folder. A note you changed is never overwritten; Crafter writes a proposal beside it. |
| Index, watcher, search, preflight | Tested | An index kept up to date equals one built from nothing. 5,000 notes: see `docs/performance.md`. |
| Vault page | Tested | Browse, search, read, follow links. Tried by hand on the scratch vault, up to the Connect button. |
| Writing the memory brief and its chat card | Tested | |
| Zones: rules, path checks, grants, remembered decisions, approval cards | Tested | Includes random tests with thousands of paths and rules. Crafter's own guarded file work follows them. |
| Zones page | Tested | Folder tree, inspector, test a path, active grants, remembered decisions, repair of broken rules |
| Zones for agents (hook, deny rules, helper program, shell checks, self-test, lock badge) | Tested | With the real Claude Code 2.1.358 and a stand-in for the model. See `docs/enforcement.md`. |
| Terminal view: output of the sessions | Tested | Plain, as Claude Code prints it. Filter, search, Follow, JSON, Copy, Save. Older lines stay in the session's log. |
| Terminal view: own shells | Tested | PowerShell, Command Prompt, Git Bash, Claude Code. WSL is **Unverified**, it is not installed. |
| Agent tools `crafter_find`, `crafter_read_note`, `crafter_outline`, `crafter_request_access` | Implemented | |
| Taking files back out of the trash in the window | Planned | The code is tested; the list comes when agents can delete (Phase 7). |
| Claude Code sessions, native Windows | Tested | With a stand-in for the model. With a real model **Unverified**: `claude` is signed out. |
| Herald: own session, kept open, one conversation a day | Tested | The whole way with the real Claude Code and a stand-in for the model. A real talk is **Unverified** until `claude` is signed in. |
| Herald changes files, runs commands and reads the web | Tested | In the open folder, inside its zone. On 2026-12-26 also with a real model through OmniRoute: a greeting, a new file and a web search. |
| Formatted answers in the chat, with links; a name for the assistant that you can change | Tested | The name counts from the next message. |
| OmniRoute chooses the model, and Crafter tries one more way when it gives no answer | Tested | With the real OmniRoute and Gemini 4 Hydrogen through its combo `crafter` (docs/omniroute.md). Answers took 7 to 50 seconds, because Google's free models are often busy. |
| `/ask chatgpt`, `/ask claude`: a prompt in the app, Enter by you | Tested | With the real ChatGPT Classic, open and closed, and the real Claude app. Nothing was sent. That Crafter presses Enter itself (Settings, PC and browser) is **Unverified**. |
| Accent colours | Tested | Nine, in Settings, Appearance or with `/theme gold` |
| Handoff card with undo, chips, conversation notes, private mode | Tested | Nothing of a private talk is written, neither by Crafter nor by Claude Code. |
| Typed commands | Tested | `/status`, `/note`, `/open`, `/private`, `/hive`, `/play`, `/remind`, `/brief`, `/help`. |
| Your profile: facts with a source, add, forget, undo | Tested | Herald and the agents get a short version. Only your own words, or your yes, make a fact. A fact from a file or a page is quarantined. |
| Inbox: proposals and quick notes | Tested | Accept, reject, give a note to the hive. Editing a proposal is done in its note. |
| Playbooks: read, start with parameters, save from a run | Tested | Also proposed after the third similar run in 30 days. |
| Schedule: jobs, reminders, missed runs, daily limits | Tested | With a clock that the test sets. The morning brief also with the real Claude Code and a stand-in for the model. |
| Journal: app names and times, daily and weekly notes | Tested | The commits of the day are **Planned**. Nothing but names and times is ever stored. |
| Insights | Implemented | Apps, projects and use. How approvals were answered is **Planned**. |
| Proposed skills from tool sequences | Planned | The sequences are recorded; the proposals come with the extension manager. |
| King: plan, tasks side by side, review, checkpoints, report | Tested | A Scout, a Builder and a Reviewer add a function and a test to a scratch project, in a yellow folder with every approval, with the real Claude Code and a stand-in for the model. |
| Roles in `agents.toml` | Tested | A task can only take rights away, never add any. |
| Plans for large requests | Tested | King plans with a model and asks before it starts. The quality of real plans is **Unverified**. |
| Model and thinking level for Herald and the hive | Tested | `models.toml`. A level that a model does not know is shown as what it becomes. |
| A model for one agent, King's pick, the default | Tested | In this order. The card of the agent and the note of the task say which one it was. |
| Test of a model in Settings | Tested | One tiny request, with the stand-in for the model. |
| Errors: retry, skip or stop | Tested | An unreachable model is tried three more times without asking, if nothing was changed yet. |
| Pause, resume and stop of one agent or the whole run | Tested | An agent stops before its next tool. |
| Agents that go in circles | Tested | One warning, then the session is ended and you decide. |
| Going on after Crafter was closed or crashed | Tested | From the last checkpoint, and only when you say so. |
| Lessons | Tested | The same mistake is counted, not written twice. The third time proposes a rule. |
| Connections: keys, classes, roles | Tested | With a pretend mail server and real Claude Code. **Unverified** with GitHub, Google or any real server. |
| Browser for the Hand | Implemented | **Unverified**: Playwright was never downloaded. The rules for addresses and clicks are tested. |
| The Hand: apps, clicks, typing | Tested | With a small app of our own. It cannot see inside apps that give Windows no list of controls. |
| Other agents: Codex | Tested | With a pretend Codex. **Unverified** with the real one. |
| Other agents: Copilot CLI and your own | Implemented | **Unverified** with a real program. Copilot's sessions show no task and no tokens. |
| Other agents: Antigravity, VS Code Chat | Planned | Shown as "Not supported yet"; nothing of them is read. |
| WSL2 mode | Planned | WSL2 is not installed on the main PC. |
| OmniRoute route | Tested | Set in Settings, Model route, with a real gateway. With an API key **Unverified**. |
| Installer | Tested | Run silently in a folder with a space in its name: all options off, with shortcuts and right-click menu, as repair, and uninstall. Refuses full folders, vaults and the Windows folder. The PATH and autostart options were tested only in a test corner of the registry. With a Crafter already installed it opens with a page to update and keep the settings; that page was opened on the real PC, but the update itself was not run there. **Unverified**: the other pages seen by eye, admin folders, a second drive, a clean PC. |
| Portable version | Tested | The packing script starts it from a new folder. |
| Right-click menu, `crafter` command, shortcuts, start with Windows, repair | Tested | In a test corner of the registry. Not switched on in the real one. |
| Backup and restore | Tested | Keys and passwords are left out. |
| Claude extensions: plugins and skills | Tested | Skills in a test folder. **Unverified**: switching or removing a real plugin. |
| Skills proposed from repeated work | Tested | The rule, not a real month of work. |
| Screen agent | Planned | Only its place is kept (`docs/architecture.md`). |

## Known gaps

- An address for the model in the user's own Claude Code settings is not noticed.
- The first-run wizard has only its vault step, on the Vault page. "About you" is
  on the You page.
- Pictures in notes are not shown.
- Differences from the visual reference are listed in `docs/ui-deviations.md`.
- Ctrl+Alt+Space, the quick bar's own shortcut, is taken by another app on the main PC.
  Crafter says so in Settings, Keybinds, where another one can be chosen.
- Messages of Crafter appear in its own small window, not as Windows notifications. There is
  no badge on the taskbar, no jump list and no quiet hours.
- Crafter does not open the page and tabs of last time.
- There is no "Check for updates", because there is no place to get them from.
- The installer does not ask for the vault. Crafter does at its first start.
- Keys of connections stay in Windows Credential Manager when Crafter is uninstalled. Remove
  the connections first.
- The menus of the floating orb and the tray icon are drawn by Windows, so they are light
  even in the dark theme.
- The simulated weak PC is at the edge of its processor budget with the moving orb, and a
  real one will probably miss it (`docs/performance.md`).
