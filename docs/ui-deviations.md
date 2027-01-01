# Differences from the visual reference

The reference is `reference/crafter-hive-dashboard.html`. Compared on 2026-12-25 at
1440×900, 1280×800 and 1366×768, dark and light, with
`cargo test -p crafter-ui --lib pictures -- --ignored`.

| Where | Reference | Crafter | Why |
|-------|-----------|---------|-----|
| Cards that ask for something | The path stands inside the sentence | The path has its own line | Slint cannot mix the code font into a wrapped sentence without Markdown, and names must never be read as Markdown. |
| Report | Path of the report shown | Only the **Open report** button | The button does the same. |
| Files on the Hive page | A changed file flashes | No flash | Rows are made anew while scrolling, so files would flash without a change. |
| Settings | Drop-down lists for theme and orb quality | Buttons side by side | All choices are visible. Same look as other pickers. |
| Settings | Floating orb under Appearance | Under Background | It stands beside the tray icon and "keep running", which belong together. |
| Launch | "Add shortcut" has a dashed border | A solid border | Slint draws no dashed borders. |
| Launch | Playbooks among the choices of the form | Missing | There are no playbooks to choose from yet. |
| Page background, dark | `#0D0B0C` | `#0D0B0E` | NVIDIA's OpenGL shows exactly the reference's colour as pure black, which made black lines. |
| Terminal, long lines | Wrapped | One line each, scrolled sideways | Rows of one height keep 20,000 lines quick. Copy and Save have the whole line. |
| Drawing without a graphics card | | The orb looks coarser | Slint's own fallback does not smooth pictures it enlarges. |
| Demo bar | At the bottom | Missing | It belongs to the reference, not to the program. |

Pages other than Home, Chat, Hive, Launch, Vault, Zones and Settings are scaffolds: they show what the core sends
and an honest empty state.
