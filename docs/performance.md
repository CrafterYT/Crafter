# Performance

Budgets are in build spec section 32.2. Measured with `scripts/measure.ps1`, which starts the
window with a pretend hive. "Weak PC" is **simulated** on the main PC with `-Weak`: two
logical processors, no graphics card, fewer updates a second. Its processor is faster than a
real weak PC, so those numbers are too good.

## Phase 13, 2026-12-26

| Measure | Main PC | Budget | Weak PC, simulated | Budget |
|---------|---------|--------|--------------------|--------|
| Release folder | 32.8 MB, zip 13.7 MB | 35 MB | same | 35 MB |
| Start to visible window, portable version | 0.37 to 0.38 s, the first 1.04 s | 1.0 s | not measured | 2.0 s |
| Start to visible window, `demo` | 1.05 to 1.09 s | | 0.77 to 0.81 s | |
| Memory, moving orb (working set) | 111 MB | 120 MB | 38 MB | 90 MB |
| Processor, nothing running, moving orb | 2.7 % of one core | 3 % | **8.4 to 9.5 %** | 5 % |
| Processor, nothing running, still orb | 0 % | | 0 % | |
| Processor, minimised | 0.2 % | about 0 % | 0 % | about 0 % |
| Processor, 100 events a second | 4.5 % | | 8.7 % | |
| Longest update of the window | 0.3 ms | 4 ms | 0.4 ms | 8 ms |
| Hook, 95 of 100 answers within | 9 ms | 60 ms | not measured | 150 ms |

- **Missed: processor with the moving orb on the simulated weak PC.** One frame took 2.3 ms
  instead of 1.1 to 1.4 ms in Phase 2, although the orb's code is the same. Other programs were
  running on the PC. The cause was not looked for. The Still orb needs nothing.
- **At its limit: the first start** after unpacking. Later starts are far below it.
- `demo` needs 0.8 s before its first line runs, the real program 0.04 s. Why is not known, so
  the numbers of the real program count.

## Phase 5, 2026-12-25: sessions

Main PC, release build. Repeat the first line with
`cargo test -p crafter-tests --test hook_speed -- --ignored --nocapture`.

| Measure | Result | Budget |
|---------|--------|--------|
| One permission decision, 200 times: start of the hook, pipe, rules | median 9 ms, 95 % under 10.1 ms, longest 63 ms | 95 % under 60 ms |
| Memory of one Claude Code session, all its processes, short task | 252 to 287 MB at most | 900 MB on a weak PC |
| Self-test, three sessions | 5.7 s in the background, 4.1 s of processor time | |
| Release folder | 28.0 MB, before 33.0 MB | 35 MB |

- The weak PC was not simulated for the hook. Its budget is 150 ms.
- Memory was measured with a stand-in for the model. Long conversations need more.
- Programs are now built for size, except what draws every frame, the database and the
  terminal. The orb still needs 0.3 ms of the processor for each picture.

## Phase 3, 2026-12-25: memory

A generated vault of 5,000 notes on the main PC, a release build without link-time
optimisation. Repeat with `cargo test --release -p crafter-memory -- --ignored --nocapture`.

| Measure | Time | Budget |
|---------|------|--------|
| First index | 844 ms | |
| Nothing has changed | 21 ms | |
| Preflight | 10 to 13 ms | 50 ms |
| Search | 0.7 ms | |
| Opening a folder of 1,000 notes | 0.7 ms | |
| Saving a note | 25 ms | |

## Phase 2, 2026-12-25

| Measure | Main PC | Budget | Weak PC, simulated | Budget |
|---------|---------|--------|--------------------|--------|
| Release programs | 27.2 MB | 35 MB | same | 35 MB |
| Start to visible window, five times | 0.53 to 0.60 s, the first 0.92 s | 1.0 s | 0.28 to 0.31 s | 2.0 s |
| Memory, moving orb (working set) | 105 MB | 120 MB | 34 MB | 90 MB |
| Processor, nothing running, moving orb | 1.8 to 2.8 % of one core | 3 % | 4.4 to 7 % | 5 % |
| Processor, nothing running, still orb | 0 % | | 0 % | |
| Processor, minimised, or covered by other windows | 0 % | about 0 % | 0 % | about 0 % |
| Processor, only the floating orb showing | 0.5 % | | not measured | |
| Processor, 100 events a second | 4.7 % | | 10.2 % | |
| Longest update of the window | 0.4 ms | 4 ms | 0.4 ms | 8 ms |
| One frame of the orb | 0.3 to 0.4 ms of the graphics card | 6 ms | 1.1 to 1.4 ms (Lite) | 6 ms |

- The main PC is measured at **Balanced**, the finest orb its profile allows by default. At
  High the window uses about 6 %.
- **The simulated weak PC is at the edge of its processor budget**: 4.4 % on a quiet PC, up
  to 7 % in other runs. A real weak PC is slower, so expect a miss there. Still needs nothing.
- All ten orb states were drawn in Ultra, High, Balanced, Lite and with 8-bit buffers
  (`cargo run --release -p crafter-ui --example orbs -- target/orbs`).
- With the window's thread kept busy for ten seconds the orb went from High to Balanced to
  Lite, and came back to Balanced a minute later (`demo auto-orb load`).

## Phase 1, 2026-12-25

| Measure | Main PC | Budget | Weak PC, simulated | Budget |
|---------|---------|--------|--------------------|--------|
| Release folder | 24.4 MB | 35 MB | same | 35 MB |
| Start to visible window, five times | 0.49 to 0.84 s, the first 1.01 s | 1.0 s | 0.20 to 0.25 s | 2.0 s |
| Memory, moving orb (working set) | 103 MB | 120 MB | 33 MB | 90 MB |
| Processor, nothing running, moving orb | **4.1 % of one core** | 3 % | **6.1 %** | 5 % |
| Processor, nothing running, still orb | 0 % | | 0 % | |
| Processor, minimised | 0 % | about 0 % | 0 % | about 0 % |
| Processor, 100 events a second | 5.5 % | | 6.7 % | |
| Longest update of the window | 0.4 ms | 4 ms | 0.6 ms | 8 ms |
| One frame of the Lite orb | 1.0 ms | 6 ms | 1.0 ms | 6 ms |

- **Missed: processor with the moving orb** (decision D48). It was 8 to 9 % at first.
  Phase 2 brought the graphics-card orb and a slower rate while the window is not in front.
- The first start after a build takes a second, the limit. A start right after Windows
  itself has started was not measured.
- "Longest update" is the time to take in new events and change the window. Drawing time is
  only part of the processor numbers.
- Without the graphics card the window needs 70 MB less memory. The graphics driver uses it.

## Phases 6 to 11, 2026-12-25

With the real Claude Code and a stand-in for the model, so without the time a model takes:
Herald's first answer 0.8 to 1.6 s, the next ones 0.03 to 0.05 s; a run with Scout, Builder
and Reviewer 3 to 4.5 s; a morning brief 0.6 s.

## Phase 0, 2026-12-25

Release programs: 3.75 MB.

## Computers

**Main PC:** i7-8700K, 16 GB RAM, GTX 1650.

**Weak PC target:** Core i5, 8 GB RAM. Windows uses up to 5.5 GB of it, so Crafter and all
its sessions together must stay under 2 GB. No such PC is available for testing yet, so
Featherweight numbers will be simulated on the main PC and labelled as simulated.
