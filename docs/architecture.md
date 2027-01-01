# Architecture in short

`crafter.exe` is one process. The window (`crafter-ui`) knows only `crafter-core`: it sends
commands and receives events through `UiFacade`. `crafter-app` puts the parts together.

| Part | Crates |
|------|--------|
| Words that all share, events, redaction | `crafter-core` |
| Settings and folders | `crafter-config` |
| Zones, questions, locks | `crafter-permissions` |
| Programs and their limits | `crafter-process`, `crafter-terminal` |
| Claude Code | `crafter-runtime`, with `crafter-bridge`, `crafter-hook` and `crafter-mcp` |
| King, roles, runs | `crafter-orchestration` |
| Herald | `crafter-herald` |
| Notes, facts, journal, jobs | `crafter-memory`, `crafter-self`, `crafter-journal`, `crafter-schedule` |
| Connections, the Hand, other agents | `crafter-connect`, `crafter-pc`, `crafter-agents` |
| Launch, shortcuts, entries in Windows | `crafter-launch` |

`tests/tests/dependency_graph.rs` checks which part may use which.

## ScreenAgent (reserved)

There is no screen agent. The role `pilot` exists, is off and has no tools. If one is added, it
should be an MCP server that Claude Code starts for a Pilot session, so that the hook, tool
classes, questions, the action log and Stop all work without changes. Otherwise it is a second
adapter of `ExecutionRuntime`.

Rules that a later version must keep:

- It only watches and explains, unless the user allows mouse and keyboard for that one session.
- Pictures of the screen are never written into the vault or the logs, and leave the PC only as
  input for the model that Claude Code talks to.
- Risky actions wait for a yes, as with the Hand.
- "Pilot can see your screen" is visible all the time, with a Stop button beside it.
