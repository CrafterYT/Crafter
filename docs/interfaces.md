# Verified interfaces

What was checked, against which version, and when. Anything marked **Unverified** must not
be relied on.

## Claude Code 2.1.358, from `claude --help`, 2026-12-25

| Need | Flag | Result |
|------|------|--------|
| Headless mode | `-p`, `--print` | Exists. Skips the workspace trust dialog and silently ignores invalid settings files. |
| Streaming output | `--output-format stream-json` | Exists, only with `--print`. Used with `--verbose`. |
| Partial text | `--include-partial-messages` | Exists, only with `--print` and `stream-json` |
| Keep-warm input | `--input-format stream-json` | Exists, only with `--print` |
| Model | `--model` | Alias (help names `fable`, `opus`, `sonnet`) or full name |
| Effort | `--effort` | `low`, `medium`, `high`, `xhigh`, `max`. Support per model is in `models.toml`, from the documentation (all current models know all five). An unknown level falls to the next lower one. **Unverified** with a real model. |
| Prompt | `--append-system-prompt`, `--system-prompt` | Exist. The prompt is recorded on the first request and reused on resume unless `--system-prompt-snapshot off`. |
| Settings | `--settings`, `--setting-sources` | Exist |
| MCP | `--mcp-config`, `--strict-mcp-config` | Exist |
| Tools | `--tools`, `--allowedTools`, `--disallowedTools` | Exist |
| Permissions | `--permission-mode` | `acceptEdits`, `auto`, `bypassPermissions`, `manual`, `dontAsk`, `plan` |
| Permissions | `--permission-prompts host\|none` | Exists, with `--print` |
| Permissions | `--permission-prompt-tool` | Named in the help for `--permission-prompts`, not listed itself. **Unverified** |
| Turn limit | `--max-turns` | Not in the help. **Unverified** |
| Sessions | `--resume`, `--session-id`, `--fork-session` | Exist |
| Folders | `--add-dir` | Exists |
| Lockdown | `--restricted` | Exists. Removes shell tools and WebFetch, ignores user and project settings, and confines file tools to the working folders. Used for every session. |
| Never use | `--dangerously-skip-permissions`, `--allow-dangerously-skip-permissions`, `--bare` | `--bare` skips hooks and cannot use a subscription sign-in. |

Sign-in: `claude auth status` prints JSON with `loggedIn` and exits with 1 when signed out.
On 2026-12-25 the `claude` command on the main PC was **signed out**.

Tried with the real program and a stand-in for the model (`tests/tests/real_claude.rs`):

- `PreToolUse` gets JSON on stdin: `tool_name`, `tool_input`, `cwd`, `tool_use_id`. The answer
  is `hookSpecificOutput.permissionDecision`, `allow` or `deny`, with exit code 0.
- `"args": []` starts the hook without a shell. `"onFailure": "block"` needs 2.1.295 or newer.
- A deny rule wins over a hook that allows. Paths are written like `Read(//c/folder/**)`.
- `PostToolUse` and `PostToolUseFailure` carry `duration_ms`.
- `ANTHROPIC_BASE_URL` in the environment of the process sends all model calls there.

A session with a real, signed-in model is **Unverified**.

## Toolchain, 2026-12-25

- Rust 1.101.0 (`x86_64-pc-windows-msvc`), `RUSTUP_HOME=D:\Rust\rustup`, `CARGO_HOME=D:\Rust\cargo`.
- Visual Studio Build Tools 2026 in `D:\VSBuildTools`: `VC.Tools.x86.x64`, `Windows11SDK.26100`.
- Static CRT (`+crt-static`) checked with `dumpbin`: no Visual C++ runtime imports.

## Crates, from the source of the pinned versions

- `jiff` 1.1.1: the zoned type is `ZonedDateTime` (called `Zoned` before 1.0).
- `tracing-appender` 0.2.6: rotates by time only. It has no size limit.
- `toml_edit` 0.25.22: `de::from_document` reads a `DocumentMut`. Replacing a value drops its comment unless the decor is copied.
- `ulid` 3.0.0: `Ulid::generate()`.
- `serde`: a flattened, adjacently tagged enum gives the `{seq, ts, type, run_id?, payload}` envelope (tested).

## Slint 1.19.1, from the crate sources, 2026-12-25

| Need | How | Checked |
|------|-----|---------|
| Drawing | Windows backend `winit`. It tries OpenGL (`femtovg`) and falls back to drawing with the processor. `SLINT_BACKEND=winit-software` forces the fallback. | Both run |
| Orb picture | `Image::from_rgba8_premultiplied`. No colour channel may exceed the alpha. | Tested |
| Shortcuts | `KeyBinding` takes fixed keys only. Crafter's can be changed, so `capture-key-pressed` on the outer `FocusScope` asks a callback, before a focused text field sees the keys. | Tested |
| Reduced motion | Slint follows Windows' "Show animations" switch, but a `.slint` file cannot read it. `MainWindow.probe-motion()` starts an hour-long animation: it is over at once when motion is off. | Tested |
| Dark or light | `Palette.color-scheme`; `unknown` follows Windows. | Dark and light tested. Follow Windows is **Unverified**. |
| Orb on the graphics card | `Window::set_rendering_notifier` gives the OpenGL context in `BeforeRendering`. The texture reaches Slint through `BorrowedOpenGLTextureBuilder` and is set again only when its size changes; `request_redraw()` shows the next frame. Opacity belongs on the `Image`: on a group it is drawn once and kept. | Tested |
| Window events, position, focus | `slint::winit_030` (feature `unstable-winit-030`). On Windows winit never reports that a window is covered, so Crafter looks at points of the window once a second. | Tested |
| Windows without the focus | winit shows every window with the focus. The floating orb is shown with `ShowWindow(SW_SHOWNOACTIVATE)` and the styles `WS_EX_NOACTIVATE` and `WS_EX_TOOLWINDOW`. | Tested |
| Tray icon | `SystemTrayIcon`, feature `system-tray`. A visible one keeps the event loop alive. | Tested |
| Context menus | `ContextMenuArea` opens Windows' own menu, which may be larger than the window. | Tested |
| Globals | Every window has its own copy, so the small windows are told about the theme and the state. | Tested |
| Tests without a screen | `i-slint-backend-testing` with `renderer_name: "software"`, then `Window::take_snapshot()`. Buttons are found by label only when the interface was built with debug information. A `ListView` creates its rows when it is drawn. | Tested |
| `changed` callbacks | Run in the event loop, not at once. | Tested |

The feature `internal` of `i-slint-backend-testing` does not build from crates.io.

## `state.load`

The core sends it as the answer to `Command::LoadState`. Every part is optional; a part that
is missing leaves the window as it is, and one that cannot be read is logged and skipped.

| Part | Shape |
|------|-------|
| `halted` | bool |
| `presence`, `badges`, `agents`, `files`, `messages` | As in their events |
| `inbox` | `id`, `type`, `title`, `why`, `source`, `status` (`proposed`, `quarantined`, `accepted`, `rejected`), `reason` |
| `captures` | `id`, `text`, `note` |
| `playbooks` | `id`, `title`, `note`, `status` |
| `schedule` | `id`, `kind` (`reminder` or a job), `name`, `when`, `next`, `last`, `runsAs`, `on` |
| `models` | `id`, `label`, `effort`: per label `native`, `unavailable`, or the label that runs instead |
| `brief` | `note`, `items` |
| `yesterday`, `recents` | Lists of text and of folders |
| `launch` | `id`, `kind`, `name`, `target`, `folder`, `ask`, `items`, `keys`, `global`, `error` |
| `keybinds` | `action`, `name`, `keys`, `global`, `changed`, `error` |
| `project` | The project folder, or null |
| `runtime` | The same as `runtime.status` |

Model choices and the current run are not in it: the core sends `model.changed` and `run`
right after it. The Hive page takes the plan and the timeline from the run's chat cards.

## Events added to section 28

| Event | Payload | Why |
|-------|---------|-----|
| `app.show` | `what`: `window` or `quick` | Another start of Crafter, or a shortcut, asks for a window |
| `app.notice` | `text` | An answer to something the user did outside the window |
| `app.open` | `note` | `/open` and a chip open a note on the Vault page |
| `private.mode` | `on` | The window shows whether talks are written down |

`launch.upsert` and `keybind.changed` carry one entry of the lists above. `project.changed`
carries `path`, `zone` (always `red` until zones can be given) and `recents`.

## The vault

`vault.status` (new, not in the build specification) carries `path`, `subtree`, `notes`,
`indexing` and `problem`. Without a vault `path` is empty. `vault.write` follows every note
Crafter writes. Folders, search results, notes and "what would connecting do" are answers of
`UiFacade::ask`, not events.

## Zones

`zones.status` (new, not in the build specification) carries `rules`, `policy`, `grants`,
`remembered` and `problem`. With a problem everything is locked. `project.changed` now also
says whether a rule covers the folder (`listed`).

## Claude Code and the Terminal view

`runtime.status` carries `installed`, `version`, `signedIn`, `problem`, `mode`, `route`,
`enforcement` and `selftest` (`name`, `ok`). `terminal.tab` carries `id`, `title`, `shell`,
`cwd`, `state` (`running`, `ended`, `closed`) and `zonesApply`. `output.lines` comes only while
the window shows the output. `state.load` also has `shells`. What is typed or printed in a
shell goes straight between the window and the shell (`UiFacade::terminal`), never through an
event, a log or an agent.

## Between a session and Crafter

`crafter-hook` and `crafter-mcp` ask on a named pipe with a random name, open only to the same
user. Each session has a secret token, in the environment of its process only. One line of JSON
holds one question; the answer is allow, deny, a result or a failure.

## Between `crafter` and the running window

A named pipe, `\\.\pipe\crafter-<hash of the settings folder>`, open only to the same user
and not from the network. One line of JSON says `show`, `quick` or `open` with a folder;
nothing else is understood. Whoever creates the pipe is the running Crafter.

## Models and thinking levels

From https://code.claude.com/docs/en/model-config, read on 2026-12-25, and `claude --help`
of 2.1.358:

- `--model` takes `haiku`, `sonnet`, `opus` and `fable`, or a full name.
- `--effort` takes `low`, `medium`, `high`, `xhigh` and `max`, for one session.
- The current models behind those four names know all five levels. Opus 4.6 and Sonnet 4.6 do
  not know `xhigh`. A level that a model does not know becomes the next lower one.
- The page does not say whether a resumed conversation keeps its level. Crafter passes it each
  time.
- `--no-session-persistence` keeps Claude Code from saving a private talk. A test looks for it.

## Connections (MCP)

Read on 2026-12-25 on the pages of their makers. Nothing was tried with a real account.

- **GitHub**: `https://api.githubcopilot.com/mcp/`, with `/readonly` at the end for reading only,
  and the header `Authorization: Bearer <key>`.
- **Google** (https://developers.google.com/workspace/guides/configure-mcp-servers): Gmail,
  Calendar and Drive have servers at `gmailmcp`, `calendarmcp` and `drivemcp` `.googleapis.com/mcp/v1`.
  They need an OAuth client of the user's own. Google does not name Claude Code as a tested
  client, so Crafter has no ready template. **Unverified.**
- **Playwright** (`npx @playwright/mcp`, 0.0.88 on npm): `--user-data-dir`, `--browser msedge`.
  Its `--allowed-origins` is, in its own words, not a security boundary. Crafter checks the
  addresses itself. **Never started here:** it would have to be downloaded first.
- Claude Code expands `${NAME}` in the headers and the environment of a server. Whether it
  uses a stored OAuth sign-in in `-p` mode together with `--strict-mcp-config` is not written
  down. **Unverified**, so connections use keys.

## Other companies' agents

- **Codex CLI** (https://learn.chatgpt.com/docs/codex/cli): `codex exec --json --sandbox
  workspace-write --skip-git-repo-check -C <folder> -` reads the task from its input;
  `resume <id>` comes after those options. Events: `thread.started`, `turn.completed` with
  `usage`, `turn.failed`, `item.completed` with `agent_message` or `command_execution`, `error`.
- Session files of Codex are not documented. The fields were taken from a file that was on the
  main PC already (field names only): `session_meta` (`id`, `cwd`), `turn_context` (`model`),
  `event_msg` with `task_started`, `user_message`, `token_count`, `task_complete`. A file that
  starts with anything else shows "This version is not supported yet".
- **Copilot CLI** (https://docs.github.com/en/copilot/reference/copilot-cli-reference/cli-command-reference):
  `-p`, `--silent`, `--no-ask-user`, `--allow-tool=write`, `--resume=<id>`. A task through its
  input is not documented, so Crafter puts it into a file in the copy. The fields of its session
  files are not documented either; Crafter shows only the time and the id.
- Crafter was tested with a pretend Codex. **Neither real program was ever started.**

## Plugins and skills of Claude Code

From `claude plugin --help` of 2.1.358, read on 2026-12-25:

- `claude plugin list --json` gives a list with `id`, `version`, `scope`, `enabled`, `installPath`.
- `enable`, `disable` and `uninstall` take the id and `--scope user|project|local`.
- A skill is a folder with a `SKILL.md` in `~/.claude/skills` or `.claude/skills` of a project.
  It starts with `name` and `description`.

## Inno Setup

6.7.3 from https://github.com/jrsoftware/issrc/releases, SHA-256 `9c73c3ba…97b732`, installed for
the current user on 2026-12-26. Only needed to build `setup.exe`: `scripts/package.ps1 -Installer`.
