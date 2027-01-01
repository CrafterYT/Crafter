# What is enforced, and how strongly

Section 23.7 of the build specification, as far as it is built.

| Layer | State | Strength |
|-------|-------|----------|
| Decision (`crafter-permissions::decide`) | Tested, also with random paths and rules | Only a decision |
| Crafter's own file work (`fsops`, the vault writer) | Tested | Enforced |
| Claude Code hook (`crafter-hook`) | Tested with the real Claude Code 2.1.358 | Enforced for every tool Claude Code calls. If Crafter does not answer, the answer is no. |
| Claude Code's own deny rules | Tested with a hook that allows everything | A second lock for reading and editing. Written once, at the start of a session. |
| Checks inside `crafter-mcp` | Tested | The helper only passes calls on. Crafter checks each one itself. |
| Job Objects, minimal environment, checked folder | Tested | Stopping a session ends everything it started. A session sees no other variables of the user. |
| Shell commands | Tested | **Advisory.** See below. |
| Sandbox of the operating system | Planned, WSL2 only | |

## The badge

At every start Crafter plays through the locks with the real Claude Code and a scripted
stand-in for the model on this PC, so it needs no sign-in and costs nothing. A locked file must
stay closed for Crafter itself, `Read`, `Grep`, `Glob`, a shell command, an unknown tool, with
only Claude Code's own rules, and without Crafter. The badge says **Partial lock** only if all
of these passed, and **Advisory** otherwise. It is never "Full lock": that needs a sandbox of
the operating system.

## Shell commands

A shell is off unless a role gets it. Then a command runs only in a green folder, and Crafter
looks through its text for locked paths and for programs that reach further. A program can
still open any file the user can, because no text check sees what a program does. This is why
the badge says "Partial".

## The user's own terminal tabs

Zones do not apply there, and each tab says so. That includes a Claude Code tab. No agent and
no message on the pipe can read or type in them.

## What the path checks cannot see

- A **hard link** is a second real name of the same file. If someone has made one from a
  locked file inside a green folder, it counts as green. Agents cannot make one without a
  shell in the locked folder.
- Between the check and the use of a file, another program could swap a folder for a link.
  Crafter looks again after it has opened the file, which leaves a very small gap.
- Folders in which Windows tells `A.txt` and `a.txt` apart are treated as if it did not.

## Connections, the Hand and other agents

- Each call of a connection goes through Crafter's hook. Reading runs, sending and deleting wait
  for a yes to exactly what is shown, and tools without a class are blocked. What a server does
  with a call is up to the server: a tool that is called "list" can still do something else.
- The browser asks before it opens a website that your request does not name. A click on a link
  can still lead to another website, so this rule is **Advisory**.
- The Hand cannot type into fields that an app marks as password fields. An app that does not
  mark them is not noticed.
- Other companies' agents are **not locked**. They run with your rights, and only their own
  sandbox keeps them in their copy. Crafter controls what comes back, not what they read.
