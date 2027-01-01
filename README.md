# Crafter

A personal AI workspace for Windows. The specification is in `build instructions/`.

**Status: Phase 2 of 13.** The window, the orb, the small windows, shortcuts and the Launch
page work. Nothing talks to Claude yet, so the other pages are empty. `docs/status.md` lists what really works.

## Develop

Needs Rust (pinned in `rust-toolchain.toml`), the Visual Studio C++ Build Tools with a
Windows SDK, and `cargo-deny`.

```powershell
.\scripts\check.ps1                    # Every check
cargo run -p crafter                   # The window
cargo run -p crafter-ui --example demo -- play  # The window with a pretend hive at work
.\scripts\package.ps1                  # Builds the portable zip in target\package
.\scripts\measure.ps1                  # Start time, memory and processor use
cargo run -p crafter-cli -- --version  # The `crafter` command
```

Debug builds started through cargo keep their settings and logs in `dev/data/` and use
the scratch vault. They never touch the real settings folder or a real vault.
