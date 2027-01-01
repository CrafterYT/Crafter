# Crafter Hive GUI: Native Specification (Rust + Slint)

> This is the GUI half of Crafter Hive. Give it to Claude Code together with `CRAFTER_HIVE_BUILD_PROMPT.md` (the system specification, which wins on architecture and behaviour) and `crafter-hive-dashboard.html` (the visual and interaction reference, which wins on look and feel).
> **Version 6.** It replaces the v5 PySide6 dashboard prompt. **Do not build an HTML application and do not embed a WebView. Build the GUI in Slint, driven from Rust.**

---

## 1. The job

Build the Crafter desktop GUI in **Slint**: a sleek, calm, professional workspace with its own identity. It should feel as polished as the best AI chat apps, but warmer and more alive: bright **cherry red** with deep **wine**, near-black or warm-white surfaces, generous spacing, and one memorable element, the **particle orb**, which shows what the hive is doing.

The GUI has three surfaces:

1. **The main window**: a slim **icon sidebar** for pages, a **top bar** for status and global controls, and the page area.
2. **The floating orb**: a small always-on-top orb on the desktop that opens the quick bar.
3. **The quick bar**: a one-line command window opened by a global hotkey or by clicking the floating orb.

The window is the user's primary observation and control surface. It must stay smooth while agents run, the vault indexes and the orb animates, on the main PC **and on weak laptops**.

### 1.1 How to use the HTML reference

`crafter-hive-dashboard.html` is a working, self-contained prototype of this interface, driven by a scripted demo engine, with OpenUltron's orb renderer bundled in (WebGL2, with the classic canvas sphere as the Lite tier and a still frame as the Still tier).

1. Open it in a browser at 1440 × 900, 1280 × 800 and 1366 × 768 (a common laptop size), in dark and light themes. Take reference screenshots of: Home idle; Home with a brief and waiting items; the chat with the orb faded behind it during a run; a run group with plan, approval and checkpoint cards; the red request card with a challenge; the error card; the Hive page; Inbox with proposals; You; Playbooks with a start card; Schedule; Journal; Vault with a note open; Zones with the inspector; Settings (Appearance, Performance, Connections); the quick bar; Stop all with the halt banner.
2. Read its CSS for **exact** tokens, sizes, radii, spacing and states, and its JavaScript `apply(event)` and the render functions for card anatomy and event semantics. `window.__hive` exposes `S` (state), `apply`, `run` (the demo engine), `orb` (tier and state controls) and `presence`.
3. Recreate everything in `.slint` files. Compare screenshots side by side at each build step.
4. Do not embed the HTML, ship it, or depend on any browser runtime. Keep it in `reference/`.

Where exact replication is impractical in Slint, preserve the design language, hierarchy, proportions, spacing and behaviour, and note the deviation in `docs/ui-deviations.md`.

### 1.2 Hard constraints

- **Slint only** for UI, Rust for logic. Renderer: **femtovg (OpenGL)** by default, Slint's **software renderer** as the automatic fallback when OpenGL 3.0+ is not available (remote desktop, very old drivers). Verify renderer selection APIs and record them.
- **No network, no web fonts, no external images.** Fonts: "Segoe UI Variable Text" for UI text and "Segoe UI Variable Display" for headings (falling back to "Segoe UI"), "Cascadia Mono" then Consolas for code and paths. Icons are SVG files compiled into the binary (`@image-url` with SVG), tinted with `colorize`. One icon set, 1.75 px strokes on a 24 px grid, rounded caps, matching the reference's inline SVG paths.
- **No business logic in `.slint` or callbacks** (system spec, section 27). Callbacks call `UiFacade`; views render the UI store.
- **No emoji. Sentence case** for every label. Plain words, no jargon.
- **Agent, note, web and connection text is untrusted.** Render it as plain text or through the Markdown renderer in section 7.3, which creates no links or images by itself and never loads anything.
- **Accessibility basics** (section 14) are required, not polish.
- Slint is used under its **Royalty-free license**: Settings → About shows the `AboutSlint` widget (verify the widget name in the docs).

---

## 2. Visual design

### 2.1 Character

Dark by default. Calm surfaces, one strong colour. **Cherry** is the voice of the app: the primary button, the focus ring, the active sidebar marker, Herald's identity and the orb's glow. **Wine** is its depth: selected backgrounds, the user's message bubble, chips, the orb's inner shadows. Everything else is neutral and warm. No gradients except the orb's glow, the Home backdrop's faint radial wash, and the cherry-to-wine sheen on the primary button's hover. No glassmorphism, no heavy shadows, no card-in-card-in-card.

### 2.2 Tokens

Define one `Theme` global in `ui/theme.slint` with two palettes; switching themes swaps one property. Nothing is hard-coded in components.

**Dark (default)**

```
bg        #0D0B0D   bg2     #120F12   panel   #171316   panel2  #1D181C   panel3 #262025
line      #2B2429   line2   #3A3138
text      #F3EEF0   muted   #A99EA5   faint   #7A6F76
cherry    #E3173E   cherry-hover #F03558   cherry-press #C70F33   cherry-text #FF4D6D
cherry-soft rgba(227,23,62,.14)          on-cherry #FFFFFF
wine      #6B1328   wine-soft rgba(107,19,40,.42)   wine-line #4A1220
green     #34C38A   yellow  #F0B941   red-zone #FF6A4D   (soft variants at .13 alpha)
violet    #A889FF   (the "creating" file state)
shadow    0 18px 50px rgba(0,0,0,.5)   (menus, dialogs, quick bar, composer only)
```

**Light**

```
bg        #FBF7F6   bg2     #F5EFEE   panel   #FFFFFF   panel2  #F9F4F3   panel3 #F1E9E8
line      #EADFDE   line2   #DACCCB
text      #1C1417   muted   #625459   faint   #8E8085
cherry    #E3173E   cherry-hover #D0102F   cherry-press #B40D29   cherry-text #C8102E
cherry-soft rgba(227,23,62,.10)          on-cherry #FFFFFF
wine      #6B1328   wine-soft rgba(107,19,40,.10)   wine-line #E2C5CC
green     #11875A   yellow  #9A6B00   red-zone #C23B1C   (soft variants at .10 alpha)
violet    #7A52E0
shadow    0 14px 40px rgba(60,20,30,.14)
```

Measured contrast (WCAG): body text about 17:1 on both themes; muted about 7:1; white on cherry 4.7:1; cherry-text on dark panels 5.7:1; cherry-text on white 5.9:1. Use `cherry-text`, not `cherry`, for cherry-coloured text. `faint` (about 3.8:1) is for meta text 12 px and larger only, never for anything the user must read to act.

**Status colours are never cherry.** The red zone, errors and the Stop all button use `red-zone` (a vermilion, clearly different from cherry) together with an icon (lock, alert, stop). Cherry means "Crafter" and "primary", never "danger".

**Role colours** (avatars, hive map, agent squares):

```
King #C98B5B (bronze)   Herald #E3173E (cherry)   Scout #2BB3A3 (teal)   Builder #5B8DEF (blue)
Reviewer #9A7BF0 (violet)   Steward #8DB36B (sage)   Hand #E07BC7 (orchid)   Pilot (reserved) #8E8085
```

Configured roles take a colour from `agents.toml`.

### 2.3 Type, spacing, shape, motion

- Type scale (logical pixels; Slint scales for DPI): body 13.5, chat prose 14.5 (line height 1.55), page titles 22 semibold (Display), section headings 15 semibold, meta 12, mono 12.5. Tabular figures for numbers.
- Spacing scale 4, 8, 12, 16, 20, 24, 32. Page padding 24 (16 below 1280 px wide).
- Radius scale 6, 8, 10, 12, 16, 20. Cards 12; composer 20; bubbles 18 with a 6 px tail corner; chips fully rounded; the sidebar's active marker is a 3 px cherry bar with 2 px radius.
- Borders 1 px `line`; hover `line2`; focus ring 2 px `cherry` with 2 px offset.
- Motion: 120 ms for hovers, 180 ms for panels and chips, 450 ms ease-out for the orb fading behind the chat, 220 ms for page changes (a 6 px rise and fade). Everything respects reduced motion (section 14).

---

## 3. Layout

```
┌──────┬──────────────────────────── top bar, 52 px ────────────────────────────────┐
│      │ page title · breadcrumb          [search]   presence · chips · ◐ · Stop all │
│ side ├──────────────────────────────────────────────────────────────────────────────┤
│ bar  │ [halt / health banner]                                                       │
│ 64px │                                                                              │
│      │ page                                                                         │
│ (220 │                                                                              │
│ when │                                                                              │
│ open)│                                                                              │
└──────┴──────────────────────────────────────────────────────────────────────────────┘
```

- Minimum window 960 × 600; must look right at 1366 × 768. Size, position, maximised state and sidebar state persist per monitor.
- Breakpoints: **≥ 1280** full layout; **1000–1279** page side panels narrow; **< 1000** side panels become drawers opened from the top bar, and the sidebar stays collapsed.

### 3.1 Sidebar

- **Collapsed** (64 px): icons only, tooltips on hover, a 3 px cherry marker beside the active page, numeric badges (cherry dot with count, max "9+"). **Expanded** (220 px): icon plus label, badges right-aligned. Toggle with the button at the bottom, `Ctrl+B`, or by hovering for 600 ms when "expand on hover" is on (default off). The state persists.
- Top: the Crafter mark (a small hexagon with a cherry core; it shows the presence state as a faint ring colour) and, when expanded, **Crafter** (semibold) and **Hive** (muted).
- Groups:

| Group | Pages |
|-------|-------|
| Work | **Home**, **Chat**, **Hive**, **Inbox** |
| Tools | **Launch**, **Other agents** |
| You | **You**, **Playbooks**, **Schedule**, **Journal** |
| Knowledge and safety | **Vault**, **Zones** |
| Bottom | **Settings**, collapse toggle |

- Group labels show only when expanded (11 px, `faint`, letter-spaced). Keyboard: `Ctrl+1`…`Ctrl+0` jump to the ten pages listed in section 10 (Launch and Other agents have their own shortcuts); the page list scrolls when the window is short, with Settings always visible; arrow keys move within the sidebar when it has focus.

### 3.2 Top bar (left to right)

1. **Page title** (Display 17 semibold) and, where it applies, a breadcrumb (Vault folder path, Playbook area, run title).
2. Spacer.
3. **Search** field (260 px; 180 px below 1280) "Search or run a command" with `Ctrl+K`: opens the **command palette**: pages, notes (index search), playbooks, agents, settings, and `/commands`. Results arrive from the core; typing never blocks.
4. **Presence pill**: a 10 px dot in the presence colour (idle `faint`, thinking and working `cherry`, attention `yellow`, error `red-zone`, done `green`) plus a short caption from the core ("Builder-1 is editing indexer.rs", "Herald is thinking", "2 waiting for you"). Click opens Hive (or Chat if Herald is active).
5. **Waiting chip** (yellow): "N waiting for you"; hidden when 0; click jumps to the oldest pending card.
6. **Runtime chip**: "Claude Code" with a dot (green ready, yellow not signed in or partial self-test, red missing or failed) and the lock badge word ("Partial lock"). Click opens Settings → Claude Code.
7. **Private** chip (wine) when private mode is on; **Journal paused** chip when paused.
8. Theme toggle (sun / moon).
9. **Stop all** (outlined in `red-zone` with a stop icon). Confirm dialog "Stop every agent?" / "All running agents stop where they are and nothing new starts. Files already written stay as they are. Herald stays available to talk. You can resume at any time." / Cancel, **Stop all**. While halted it reads **Resume** (green).

Under the top bar: the **halt banner** (red-zone soft, "All agents are halted. Nothing runs until you resume." **Resume**) and **health banners** (fail-closed permissions, Claude Code missing, low memory) when the core reports them.

---

## 4. The particle orb

### 4.1 Origin and port

The orb is a port of OpenUltron's v3 neural orb (`neuralOrb.ts`, `orbStates.ts`, Apache 2.0): a dust cloud of grains placed in a vertex shader and summed additively into a float buffer (density, synapse heat, rim, energy), blurred at half and quarter size for glow, then tone-mapped through a colour ramp; plus a web of about 230 neurons and firing synapses built on the CPU each frame. Keep its Apache 2.0 notice in `NOTICE`.

Port it to Rust in `crafter-ui/src/orb/`:

- **GL path** (`gl.rs`): GLSL `#version 300 es` / `330 core` shaders ported from the reference, issued with `glow` inside Slint's **rendering notifier** (setup and `BeforeRendering` phases). Render into an RGBA texture each frame and show it through a Slint `Image` created from the borrowed texture (`BorrowedOpenGLTextureBuilder`, per Slint's `opengl_texture` example). Because it is an ordinary `Image` element, Slint can fade, scale and position it like anything else. Verify the API in the current Slint docs and record it in `docs/interfaces.md`. Float render targets are required for the High and Ultra tiers; without them, Balanced uses 8-bit targets with adjusted gain.
- **CPU path** (`cpu.rs`): the Lite tier, a port of OpenUltron's classic canvas sphere (`neuralSphere.ts`): about 920 nodes and their links rotated and projected, sparks along links, additive splats of a pre-baked glow sprite into a 256 px `SharedPixelBuffer<Rgba8Pixel>`, shown through an `Image`. Hot loops are simple, allocation-free and SIMD-friendly.
- **Still** (`still.rs`): one frame per state rendered once by the CPU path at start-up (or cached in the app data folder), cross-faded in Slint on state change.
- **States and easing** (`states.rs`): the reference's table of ten states × 16 parameters, eased toward the target with a 0.32 s time constant, exactly as in the reference.
- **Governor** (`governor.rs`): system spec section 32.3 (tiers, auto-selection, step-down and step-up with hysteresis, frame-rate rules, battery, reduced motion).

### 4.2 Presence → orb state

The core emits `presence` (system spec, section 28). The UI maps it (pure presentation, unit-tested):

| `presence.phase` | Orb state | Notes |
|------------------|-----------|-------|
| `idle` | `idle` | Slow kneading |
| `typing` (the user is typing in a composer or the quick bar) | `listen` | Ripple strength follows typing speed, not volume |
| `thinking` | `easy` / `normal` / `hard` from `presence.effort` (Low–Mid → easy, High → normal, Extra High–Max → hard) | |
| `working` (tools running) | `tool` | Two counter-rotating rings |
| `speaking` (Herald or King streaming text) | `speak` | Amplitude follows the streaming rate (characters per second, smoothed) |
| `attention` (an approval, request or reminder needs the user) | `wake` beat, then `idle` with the amber flush pulsing every 4 s | |
| `done` | `success` for 1.8 s | |
| `error` | `error` for 2.6 s | |

### 4.3 Colour and themes

- Dark theme: the reference's red ramp, hue-turned to **cherry** (`#E3173E`), with **wine** for the deep core and dust; the amber energy swirl stays amber (it reads as "energy"). Additive over the page background.
- Light theme ("lens" mode): the orb keeps its glow and is drawn inside a soft **wine lens**, a radial gradient from near-black wine (`#1B0A10`) at the centre through `#240C14` to transparent at about 66 % of the radius, so the orb reads as a window into the dark on the warm-white page. Draw the lens once per size change (a cached `Image`), not per frame. The reference's CSS shows the exact gradient stops. (An inverted "ink" rendering was tried and rejected: the hot core turns into black specks.)
- The orb never uses the `red-zone` colour; errors show as the orb's own error state plus the error card.

### 4.4 Where the orb lives

| Place | Size | Behaviour |
|-------|------|-----------|
| **Home** | `min(52 % of page height, 520 px)`, centred above the quick composer | Full motion at the governed tier. A one-line caption under it (presence caption) in muted text. |
| **Chat backdrop** | 140 % of the thread column width, centred behind the thread | When the user sends a message from Home, or opens Chat, the orb moves from its Home position to behind the chat in 450 ms (scale up, fade to `orb.behind_opacity`, default 16 % dark and 12 % light) and **keeps animating**: at most 30 fps and half resolution. It never sits above text; the thread's surfaces are opaque enough that text contrast stays above 4.5:1 (tested by sampling). Setting: "Orb behind the chat" 0–30 %. |
| **Floating orb** | 88 px (72, 88 or 112 in Settings) | Separate frameless, transparent, always-on-top window. Section 10. |
| **Elsewhere** | none | Other pages show only the presence pill and the sidebar mark. No second animated orb inside the main window. |

When the main window is focused and visible, the floating orb hides by default ("Hide the floating orb while Crafter is in front", on), so only one orb renders at a time.

---

## 5. Pages

Every page has an empty state (an icon, one sentence, and one action) and a loading state (skeleton rows, no spinners longer than 300 ms).

### 5.1 Home

A calm landing page that answers "what's going on and what do you need from me?"

- **Orb** with the presence caption.
- **Quick composer** under the orb (max 680 px): placeholder "Talk to Herald, or give the hive a task"; a small target switch **Herald** | **Hive**; Enter sends. Sending from Home moves to Chat with the orb fading behind it.
- **Recent folders**: up to six chips under the composer. Click opens the folder (system spec, section 45.1).
- **Cards row** (three columns at ≥ 1280, two below, one below 1000), each a card with a header and at most five rows:
  - **Today**: the morning brief summary (from the latest brief note) with **Open brief**; if not prepared, **Prepare now**.
  - **Waiting for you**: approvals, requests, held actions and connection sign-ins, oldest first, each with a one-line description and a jump link.
  - **Working now**: running agents (avatar, name, task, progress bar).
  - **Coming up**: next reminders and scheduled jobs.
  - **Inbox**: count of captures and proposals with **Review**.
  - **Yesterday**: a three-line journal summary with **Open journal**.
- Cards with nothing to show collapse to a single quiet line ("Nothing waiting. Nice.").

### 5.2 Chat

The conversation with Herald, with a **Chat | Terminal** switch centred at the top (segmented control, `Ctrl+T`). The choice persists. Behaviour: system spec, section 42.

**Chat view** (default): answers, not process.

- A run is one line: progress ring, live sentence, faint title, "2 of 5 steps", state pill, chevron. Click expands the cards described below.
- Collapsed, only pending approvals, requests, held actions and errors needing a decision show under it. A "Run N continues" segment with nothing pending is hidden.
- Herald gives the result as a normal message with an **Open report** chip. Where a rule below differs, this one wins.

**Terminal view**: replaces the thread with a dark panel (`#120D10` in both themes, radius 12, Cascadia Mono 12.5 px). The orb is hidden and stops rendering.

- Tab strip: **Crafter output**, one tab per shell, **+** (menu of installed shells). Right side: agent filter, search, **Follow**, **Raw**, **Copy** on the output tab; the zone note on shell tabs.
- Output rows: time (faint), agent name in its role colour, text. Commands white and bold, success green, errors orange-red, held items yellow. Colour is never the only sign: held rows say `HELD`, denied rows say `denied`.
- A pending item shows as a bar at the bottom of the panel: sentence, **Approve once**, **Deny**, **Show details**. Two waiting items show one after the other.
- The composer stays under the output tab and hides on shell tabs. Shell tabs take the keyboard as soon as they open.
- The output list is virtualised. The terminal element draws only changed rows, at most 60 fps, and not at all while hidden.

The composer has a **folder chip** (project name, full path in the tooltip) in both views; click changes the folder.

- **Thread**: centred column, max 780 px, over the orb backdrop. Implement with a `ListView` over a messages model (Slint virtualises rows); patch rows in place; never rebuild. Bound the model to the last 400 messages with "Show earlier" loading older ones from the conversation note.
- **Auto-scroll** to the bottom on new messages unless the user scrolled up more than 220 px; then show a "Jump to latest" pill.
- **User messages**: right-aligned bubble on `wine-soft` with `wine-line` border (dark) or `cherry-soft` (light), max 78 % width, radius 18/18/6/18. A hover menu: **Copy**, **Remember this**, **Mark private**.
- **Herald messages**: a 28 px cherry hex avatar with a tiny live orb glyph (static in Lite/Still), "Herald" in 12.5 px muted, then prose without a bubble. Streaming text appends in place (throttled to the UI event rate). Under a reply: **action chips** (rounded, `panel2` with a 1 px `line2` border, icon plus label; hover turns the border cherry): "Start 'Assignment report'", "Remind me at 17:00", "Open Self/style.md", "Send to King". Chips are disabled after use and show "Done" or "Sent".
- **Run groups**: when King starts a run, a **run group header** appears in the thread ("Run 0142 · Add search and a test · 3 agents · 2 of 6 steps") with a progress ring and a chevron. King's and the agents' cards render inside it, indented 12 px with a 2 px `line2` rail on the left. The group starts collapsed and expands only when clicked; Herald's wrap-up message follows at the top level. Herald's and the user's messages always stay at the top level. **Time order is kept**: when a top-level message arrives while a run is active, the run's next cards go into a new **continuation segment** at the bottom of the thread (a slim header "Run 0142 continues · title" with the same rail), never back into the earlier segment above. Collapsing the group header collapses all its segments; each continuation header can also be toggled alone.
- **Card kinds**: section 7. Approvals, requests and held actions are always shown expanded even inside a collapsed group, and the waiting chip links to them.

**Composer** (bottom, max 780 px, radius 20, `line2` border turning cherry on focus, soft shadow, `panel` background so it stays readable over the orb):

- Auto-growing text area up to 200 px. Placeholder: "Message Herald" (target Herald) or "Give the hive a task" (target Hive). While a run is active and the target is Hive: "The hive is working. Talk to Herald any time."
- **Target switch** at the left of the footer: segmented **Herald** | **Hive** (`Ctrl+.` toggles). Herald is the default.
- **/ commands**: typing `/` at the start opens a command menu above the composer (instant commands, system spec section 7.3), filterable, arrow keys plus Enter.
- Footer right: attach (opens a file picker; attachments are passed as paths and go through zones; a non-green file asks), **Memory first** chip (Hive target only; on by default), send button (round, cherry; while a Hive run is active and the target is Hive it becomes a red-zone stop square that aborts the run, with confirmation).
- Enter sends, Shift+Enter adds a line.

**Model and effort row** directly under the composer (same column, 8 px gap):

- **Model picker** for the current target (Hive default or Herald), a combo with a small spark icon listing models from the registry. There is **no "Local models" entry**.
- **Effort control**: a segmented control labelled "Effort" with exactly **Low | Mid | High | Extra High | Max**. Arrow keys move it. Levels the selected model marks unavailable are dimmed and struck through but focusable, with a tooltip; approximated levels show the mapping in the tooltip.
- **Note** at the right (faint, 11.5 px): from the core's `model.changed` event, never computed in the UI ("King and agents without an override use this." / "Herald uses this." / "Extra High is not offered by this model. High will be used." in yellow).

### 5.3 Hive

The live work board (v5's three-column dashboard, refined):

```
┌ Agents 300 px ┬──────────── Run 380–∞ ─────────────┬ Files 320 px ┐
│ hive map      │ run header, plan steps, timeline   │ filters      │
│ agent cards   │ (cards of the selected run)        │ file rows    │
│ runtime rows  │                                    │ vault writes │
└───────────────┴────────────────────────────────────┴──────────────┘
```

- **Hive map**: a honeycomb of seven pointy-top hexes (centre plus six), height 118 px: King in the centre; agents around it in role colours with two-letter initials. Working: solid fill with a slow pulse (2.6 s). Waiting: yellow 3 px stroke. Paused: dim. Stopped: red-zone stroke. Selected: 3 px cherry outline. Empty: faint dashed hex. Herald is **not** in the map (it has its own lane); a small cherry Herald chip sits under the map showing Herald's state.
- **Agent cards**: avatar, name, "Role · Model (source)" where source is default, King's pick or set by you; state pill (Working cherry, Needs you yellow, Idle neutral, Paused neutral, Stopped red-zone, Error red-zone, Queued outline); task (two lines); 4 px progress bar (cherry, sheen while working; yellow waiting; red-zone stopped); meta row: elapsed, tokens (tooltip says estimated when it is), lock badge (Hard lock green shield, Partial lock yellow, Advisory grey). A "looping?" yellow note when the loop guard warns. Click expands: model override combo ("Let King choose" plus models), last four log lines, **Pause/Resume**, **Stop**, **Show its files**.
- **Run column**: run picker (active runs first, then today's), the plan with step markers, a compact timeline (time, agent square, event), and the run's cards (same components as Chat).
- **Files column**: filter segments with counts (All, In use, Creating, Planned, Needs you, Done), a filter field, an agent filter chip; a virtualised list: extension badge (rs `#DE7A4A`, py `#3F7FBF`, md `#8E8085`, js `#C9A81F`, ts `#3178C6`, json `#5E9A6B`, docx `#2F6BB8`, cpp `#5B8DEF`, html `#D0663A`, css `#A05AB5`, others neutral), name, folder (faint mono, elided from the left), zone dot, state badge, "Agent · operation"; a 1.4 s cherry-soft flash on change; expand for full path, zone and rule, **Show in Zones**. Footer: **Written to the vault** (last 12 writes).
- Below 1280 px the files column becomes a drawer ("Files" button in the run header); below 1000 px the agents column becomes a drawer too.

### 5.4 Inbox

Everything waiting for a decision that is not urgent.

- Tabs: **Proposals** (facts about you, playbooks, skills, standing rules), **Captures** (quick notes), **Held drafts** (outbound drafts that need sending decisions are not here; those are urgent cards in Chat).
- A proposal row: type chip (Fact, Playbook, Skill, Rule), title, one-line "why", source (link), age; expand to see the full proposal and evidence quotes; actions **Accept**, **Edit and accept**, **Reject** (with an optional reason that becomes a lesson for the proposer). Quarantined proposals show a yellow "Quarantined" chip with the reason and only **Reject** or **Show source**.
- Captures: text, time, suggested destination (from inbox triage), **Move**, **Make task**, **Delete** (to trash).

### 5.5 You

The digital blueprint, readable and editable.

- **Profile**: sections from `Self/` (Profile, Style, Routines, Setup, Areas) as cards of fact bullets, each with its source link and a hover **Edit** and **Forget**. **Add a fact** opens a small form (saved as accepted, source "added by you in Crafter"). **Open in Obsidian** link per note.
- **What Crafter has learned**: counts and recent items: lessons (with seen counts), playbooks (with uses), standing rules, remembered decisions.
- **Insights**: time by app (top 8 bars, from the journal), time by area, runs per project with outcomes, approvals asked and how answered, usage today and this week against budgets (estimated where so), and the latest weekly review summary. Charts are simple horizontal bars and sparklines drawn with Slint `Path` and `Rectangle`; no chart library.
- A small toggle row: **Private mode**, **Pause journal**, **Fact proposals on/off**.

### 5.6 Playbooks

- Left (300 px): playbooks grouped by area, search, **New playbook**. Invalid ones show a red-zone dot and their parse error.
- Right: the selected playbook rendered (When to use, Parameters, Steps with role avatars and dependencies drawn as a vertical step list, Rules), version, last runs, **Run**, **Edit** (opens the note in Obsidian or an in-app editor with a live parse check), **Duplicate**, **Archive**.
- **Start card** (also used in Chat): parameter fields (validated by the core, folder fields with a zone dot and a picker), the planned steps, **Start** (cherry) and **Cancel**.

### 5.7 Schedule

- **Upcoming** timeline for the next 7 days: jobs and reminders on a day-grouped list.
- **Jobs** table: name, kind (cron, interval, once), next run, last run result, background budget use, a switch, **Run now**, **Edit**. Built-in jobs are labelled; user jobs can be deleted.
- **Reminders**: list with due time, **Snooze**, **Done**, **Edit**; **New reminder** form (text, when; natural phrases parsed by the core with the resolved time shown before saving).
- **Briefs**: the latest morning and evening briefs, rendered.
- A line at the top: "Scheduled work prepares, never acts." with an info tooltip.

### 5.8 Journal

- A date strip (last 14 days, today selected) and a calendar popover.
- The day's journal note rendered: Summary, Time by app (bars), Work, Notes touched, Commits, Conversations.
- A privacy row: **Pause journal**, **Excluded apps…**, "Only app names and times are recorded. Never titles, keystrokes or screenshots."

### 5.9 Vault

As v5, restyled:

- Left (340 px): search "Search memory" (results replace the tree with a timing line), status ("1,204 notes indexed"), and a lazy folder tree of the owned subtree (children fetched on expand from the index; folder chevrons, note counts, type dots: system grey, fact blue `#5B8DEF`, lesson yellow, decision violet, self cherry, playbook orchid, journal sage, conversation teal, task and checkpoint green, run teal, review violet, report green).
- Right: breadcrumb chips; title (Display 24 semibold); frontmatter panel (type, status, summary, tags as chips, path in mono); the body through the Markdown renderer (section 7.3); wikilinks in cherry-text open the linked note; proposal files show a banner "Crafter wanted to change this note but you edited it. Review the proposal."

### 5.10 Zones

As v5, restyled, plus remembered decisions:

- Left: "Where agents can go", the pinned **Everything not listed** row (red-zone chip "Unlisted paths are locked"), and the folder tree with three zone dots per row (green, yellow, red-zone; explicit rules larger with a soft ring), source notes ("follows D:\Vault", "default: locked"), reset icons. Always-red locations show a lock and cannot change.
- Right inspector: path, three zone cards (Green "Full go", Yellow "Ask first", Red "Locked") with the effective one highlighted, the **What this folder allows** matrix, **Rules for all zones** switches and **Red grant lasts**, **Active grants** with **Revoke**, **Remembered** (yellow-only remembered decisions with **Forget**), **Test a path** (result from `UiFacade::test_path`), and **What the hive enforces** (rules JSON preview with Copy, and the lock badge with a link to self-test results).
- Safety confirmations for drive roots, system folders and the profile root; credential-file warnings.

### 5.11 Launch

- Header: **Open a folder**, **Add**. Sections: Workspaces, Apps, Folders, Files, Websites, Commands, Playbooks; empty sections are hidden.
- Tiles (min 270 px, wrap): icon, name, target (elided), shortcut button ("Add shortcut" if none), remove. Workspaces use `wine-soft`. Click runs it; right-click: Edit, Duplicate, Remove.
- Shortcut button: "Press keys…", a **Works anywhere in Windows** switch, and a named clash message.
- **Add** opens an inline form: type, name, target with a file or folder picker. A workspace picks from existing items and sets their order.

### 5.12 Other agents

- Left: the supported agents with a state tag (Not set up, On, Needs sign-in, Not supported yet). Right: the setup steps, the sessions table, or an empty state: "Pick one when you want to use it. Crafter works fine without them."
- Setup: four step pills, one step at a time, **Next**, **Cancel**. Step 3 shows two choice cards: **Watch only**, **Watch and control**.
- Sessions table: agent, project, task, state, last activity, tokens, action (**Stop**, **Continue here** or "Watching"). Sessions Crafter started carry the **Not locked** badge.

### 5.13 Settings

A page (not a dialog) with a section list on the left (220 px) and content on the right; every change goes through `UiFacade`.

| Section | Contents |
|---------|----------|
| Appearance | Theme (Dark, Light, Follow Windows), sidebar (expand on hover), density (Comfortable, Compact), orb: tier (Auto, Ultra, High, Balanced, Lite, Still) with the current auto pick and measured frame time, "Orb behind the chat" opacity, floating orb (on/off, size, hide while Crafter is in front), reduced motion |
| Models and effort | Hive default model and effort; Herald model and effort; Steward model; per-agent overrides; what King may pick; the effort support table |
| Herald | Keep-warm (with the profile's default), web reading on/off, which connections Herald may read, private mode |
| Model route | **Claude** (default) or **OmniRoute**; address, model, key; **Test connection**; what is withheld on OmniRoute. Switching to OmniRoute asks for confirmation and names the privacy risk. While active the runtime chip reads "Claude Code · OmniRoute (free)" in the warning colour. |
| Claude Code | Path and version, sign-in status, mode (Native Windows or WSL2 with honest lock levels, **Change**), self-test results with **Run self-test** |
| Keybinds | Every action with its shortcut button, reset, search |
| Folders and Windows | Open with Crafter, `crafter` command, desktop shortcut, recent folders and jump list, reopen last time, backup and restore, **Repair**, check for updates |
| Vault | Path, owned subtree, **Change**, index status, **Rebuild index** |
| Zones | Shortcut to Zones, import and export of rules |
| Connections | Each connection: status, **Sign in** steps, tools grouped by class with a class picker per tool, which roles may use it, **Add connection** (command or URL, arguments, environment variable names, secret entries stored in Credential Manager) |
| PC and browser | Hand on/off, app aliases, risky words list, the Stop hotkey, browser server and its profile folder, allowed domains |
| Schedule and budget | Steward daily runs and tokens, heavy jobs on battery, missed-run policies |
| Journal | On/off, sample interval, idle threshold, excluded apps, raw retention |
| Performance | Device profile (Featherweight, Balanced, Performance) with each limit and its reason, live resource use, measured budgets |
| Background | Keep running in the tray, start with Windows, global hotkeys (quick bar, Stop Hand) |
| Claude extensions | Plugins and skills per scope with provenance; install, remove, enable, disable with diff preview |
| Screen agent | **Later**: one sentence explaining the reserved slot. No controls. |
| Logs and diagnostics | Log view, Debug mode, **Copy diagnostics** |
| About | Versions (Crafter, Slint, Claude Code), licences, `AboutSlint`, data folders, status page summary |

---

## 6. Behaviour rules

- **One UI store, one reducer.** Every change arrives as an event and goes through `UiStore::apply(event)` (mirroring the reference's `apply`). Slint models are updated from the store (row set or notify), never rebuilt. Callbacks call `UiFacade`; they never mutate the store directly, except purely visual state (expanded rows, selection, scroll position, filters, sidebar).
- **No invented state.** The UI shows what the core confirmed. Brief button spinners are fine; outcomes come from events.
- **Efficient updates**: ticker values (elapsed time, progress, tokens) at most once per second; no timers when nothing is running; never steal focus from inputs during updates.
- **Toasts**: bottom-centre, auto-dismiss after 3 s, kinds ok / err / info, announced to screen readers.
- **Dialogs**: one reusable `ConfirmDialog` (title, body, Cancel, confirm; danger variant uses red-zone), Escape cancels, focus returns to the invoking control.
- **Window title**: "Crafter", or "(N) Crafter" when items are waiting; taskbar overlay badge when waiting and not focused.

---

## 7. Cards and message kinds

### 7.1 Shared anatomy

A card: `panel` background, 1 px `line` border, radius 12, padding 14; a header row (16 px icon, bold title 13.5, right-aligned meta 12 faint); body; an optional actions row (primary cherry button, secondary outlined buttons). After a decision, actions collapse to one resolved line. Cards that need the user have a 3 px left border in their colour (yellow approval, red-zone request, red-zone error) and a soft tint.

### 7.2 Kinds and fields

| `kind` | Fields | Notes |
|--------|--------|-------|
| `user` | `id, text, private?` | |
| `typing` | `agent` | Three dots; static in reduced motion |
| `text` | `id, agent, text` | Grows with `chat.append` |
| `chips` | `id, items[{id, label, icon, kind, state}]` | Herald action chips |
| `handoff` | `id, title, goal, playbook?, project?, status (pending, undo, sent, cancelled), undoUntil?` | "Herald is handing this to King" with a 3 s undo bar, or **Send to King / Edit / Not now** |
| `rungroup` | `id, run, title, agents, done, total, status, collapsed` | Container header |
| `memory` | `agent, query, hits[{p, summary, score}], ms, scanned, saved` | "Memory check before starting"; hits open notes; "about N tokens saved" (estimate) |
| `plan` | `steps[{t, state, role}]` | Step markers: empty, half ring (doing), cherry check (done) |
| `delegate` | `items[{agent, task}]` | "Handed to the hive" |
| `checkpoint` | `n, title, summary, path, files, tokens` | Green left border; "Saved to vault" pill |
| `approval` | `id, agent, action, path, reason, status, choice` | Yellow. **Approve once** (primary), **Allow for this run**, **Always allow this**, **Deny**. Resolved: "Approved once", "Allowed for this run", "Always allowed (Zones → Remembered)", "Denied", "Cancelled" |
| `access` | `id, agent, action, path, justification, status, grant, rounds[{q, a}]` | Red-zone. Challenge input that survives patches; **Grant read-only, 15 minutes** (from policy), **Grant once**, **Keep locked** |
| `action` | `id, agent, tool, target, detail, preview, class, status` | Held PC, browser or outbound action. Shows exactly what will happen ("Send email to sana@… subject … body …", "Click 'Delete' in Outlook"). **Allow once**, **Deny**; outbound shows the full content in a scrollable mono box |
| `error` | `id, agent, title, errorClass, detail, affected, status, resolution, checkpoint` | States recovering, needs-you (**Retry from checkpoint N**, **Skip this step**, **Stop the task**), resolved |
| `recovery` | `id, run, checkpoint, checkpointPath, remaining[], filesSince[], status` | **Resume from checkpoint N**, **Review changes first**, **Abandon run** |
| `lesson` | `agent, path, symptom, cause, fix, verified` | "Lesson saved" |
| `report` | `title, bullets[], stats[[value, label]], path, playbookable` | **Save as playbook** when `playbookable` |
| `brief` | `title, sections[{h, items[]}], path` | Morning or evening brief |
| `reminder` | `id, text, due, status` | **Snooze**, **Done** |
| `proposal` | `id, type, title, why, source, status, quarantined?` | Inline version of an Inbox row |
| `connect` | `id, connection, steps[], status` | Sign-in needed; **I've signed in** re-probes |
| `status` | `snapshot` | From `/status` |

### 7.3 Markdown renderer (notes, briefs, Herald prose)

Slint has no HTML. Write a small renderer (`crafter-ui::markdown`) that turns `pulldown-cmark` events into a list of typed blocks (heading, paragraph runs with bold, italic, code and link spans, list items, code block, quote, rule, table rows) shown by Slint components. Links and wikilinks are spans with a click callback that the Rust side validates (wikilinks open notes; external links open the default browser only after a click and only for `http`/`https`). Images are not rendered (a "[image: name]" chip opens it in the system viewer on click). Raw HTML is shown as text. Test with hostile input.

---

## 8. Floating orb, quick bar, tray, notifications

### 8.1 Floating orb window

- Frameless, transparent, always-on-top, no taskbar entry, 88 px by default, starts at the bottom-right above the taskbar; drag to move (position persists per monitor; snaps to screen edges within 16 px).
- Shows the orb at the governed tier (capped at Balanced on the GL path, 30 fps), a cherry badge with the waiting count, and a tiny state ring.
- **Click**: opens the quick bar anchored to the orb. **Double-click**: shows the main window. **Right-click** menu: Show Crafter, Quick bar, Pause journal, Private mode, Stop all / Resume, Hide floating orb, Exit.
- Hides automatically when a full-screen app is in front and (by default) while the main window is focused.
- While Hand is acting, the orb shows the tool state and a red-zone outline; clicking it shows **Stop Hand**.

### 8.2 Quick bar

- Frameless window, 560 × 56 px (grows to show up to 6 results or a short Herald reply), centred on the active monitor (or anchored to the floating orb), `shadow`, radius 16.
- One line: "Ask Herald, capture a note, or type / for commands". Enter sends to Herald; `Ctrl+Enter` sends to the hive (after the same confirmation rules as the main composer); `Alt+Enter` captures to the inbox. Escape closes. A short Herald reply streams into the bar with **Open in Chat**.
- Opened by the global hotkey (default `Ctrl+Alt+Space`; Settings shows conflicts) or the floating orb.

### 8.3 Tray and notifications

- Tray icon (state: normal, waiting, halted, journal paused) and menu (system spec, section 27.6).
- Windows notifications for new approvals, red requests, held actions, errors needing the user, reminders and run completion, only when the main window is not focused; clicking one opens the right card. Respect Focus Assist.
- Closing the window: if "keep running in the tray" is on, hide with a one-time toast; otherwise, when a run is active, ask "Stop the run and exit?". **Exit** always fully exits.

---

## 9. Event contract (from the core; identical names to the reference)

The GUI consumes the events in system spec section 28 through the coalescing bridge and applies them to the UI store. Commands go through `UiFacade` (system spec section 27.1); each returns a receiver the UI awaits with a callback scheduled back onto the event loop, showing a toast on failure. Message kinds and fields: section 7.2.

---

## 10. Keyboard

| Keys | Action |
|------|--------|
| Enter / Shift+Enter | Send / new line |
| `Ctrl+K` | Command palette |
| `Ctrl+B` | Expand or collapse the sidebar |
| `Ctrl+1` … `Ctrl+0` | Home, Chat, Hive, Inbox, You, Playbooks, Schedule, Journal, Vault, Zones |
| `Ctrl+T` | Chat / Terminal |
| `Ctrl+Shift+T` | New terminal tab |
| `Ctrl+Shift+L` | Launch |
| `Ctrl+Shift+G` | Other agents |
| `Ctrl+O` | Open a folder |
| `Ctrl+,` | Settings |
| `Ctrl+L` | Focus the composer |
| `Ctrl+.` | Toggle the composer target (Herald / Hive) |
| `/` (at the start of the composer) | Command menu |
| `Ctrl+Shift+A` | Jump to the oldest waiting card |
| `Ctrl+Shift+Backspace` | Stop all (always confirms) |
| `Ctrl+Alt+Space` (global) | Quick bar |
| `Ctrl+Alt+Esc` (global) | Stop Hand immediately |
| Arrow keys | Effort control, sidebar, trees, lists, menus |
| Escape | Close dialog, menu, quick bar; collapse an expanded card |

All shortcuts can be changed in Settings → Keybinds (system spec, section 43.1). Tab order follows the visual order: sidebar, top bar, page content, composer, model row. Every interactive element is reachable with the keyboard.

---

## 11. UI module structure

```
crates/crafter-ui/
  ui/
    theme.slint                # Theme global: palettes, type, spacing, radii, motion
    icons/*.svg
    components/                # Button, IconButton, Chip, Pill, Badge, Switch, Segmented, Combo,
                               # Card, HexAvatar, ProgressBar, ZoneDots, Toast, ConfirmDialog,
                               # TextArea, SearchField, Skeleton, EmptyState, Markdown blocks
    shell/  sidebar.slint  topbar.slint  banners.slint  palette.slint
    orb/    orb-view.slint      # Image fed by Rust; fade and position states
    pages/  home.slint chat.slint hive.slint inbox.slint you.slint playbooks.slint
            schedule.slint journal.slint vault.slint zones.slint launch.slint
            agents.slint settings/*.slint
    terminal/ terminal-view.slint output-log.slint
    chat/   thread.slint composer.slint model-row.slint cards/*.slint
    floating/ floating-orb.slint quick-bar.slint
    first-run/ wizard.slint pages/*.slint
    main.slint                 # MainWindow
  src/
    lib.rs  bridge.rs  store.rs  models/*.rs  markdown.rs  theme.rs
    orb/ mod.rs gl.rs cpu.rs still.rs states.rs governor.rs presence.rs
    windows/ floating.rs quick_bar.rs tray.rs hotkeys.rs
```

Components receive data through properties and models and raise callbacks; Rust adapters connect callbacks to `UiFacade`. Any component can be shown alone in a test with a fake store and a fake facade.

---

## 12. Build order

1. `theme.slint`, icons, base components; the shell (sidebar, top bar, banners); empty pages; theme switching; sidebar collapse; responsive breakpoints.
2. UI store, `apply`, bridge with coalescing, a fake event source replaying the reference's demo scenario, toasts, `ConfirmDialog`, command palette.
3. Orb CPU path (Lite) and Still; presence mapping; Home page with the orb and quick composer.
4. Chat: thread, Herald messages, chips, handoff, run groups, every card kind, composer with target switch and `/` menu, model and effort row; orb fade behind the chat.
5. Orb GL path, tiers, governor, benchmark, light-theme lens mode.
6. Hive page: hive map, agent cards, run column, files column.
7. Vault (lazy tree, search, Markdown renderer), Zones (tree, inspector, remembered, test-a-path).
8. Inbox, You (profile, insights charts), Playbooks (view, start card), Schedule, Journal.
9. Launch, Terminal view (output log, then shells after the Phase 5 spike), Other agents, Settings page and first-run wizard.
10. Floating orb window, quick bar, tray, notifications, global hotkeys.
11. Wire to the real `UiFacade` as each backend phase lands (system spec, section 36).
12. Polish: empty states, elision, narrow widths, focus rings, light theme pass, screen-reader pass, performance pass on Featherweight, side-by-side comparison with the reference.

Checkpoint after each step.

---

## 13. Performance requirements

- Main window visible in ≤ 1.0 s on the main PC and ≤ 2.0 s on Featherweight; pages populate progressively.
- UI thread work per frame ≤ 4 ms on the main PC (≤ 8 ms Featherweight), excluding the orb's GPU time; instrument callbacks and store updates in debug builds; a test asserts it under a 100 events/s fake stream.
- Lists are virtualised (`ListView`); the files list scrolls smoothly with 5,000 rows; the chat thread with 400 messages.
- Vault tree: lazy children; opening a folder with 1,000 notes under 100 ms.
- Orb: frame-time budgets per tier (Ultra and High ≤ 6 ms GPU at 520 px on the GTX 1650; Balanced ≤ 8 ms on Intel UHD 620-class graphics; Lite ≤ 6 ms CPU per frame at 256 px). The governor enforces them (system spec 32.3).
- Idle: no timers when nothing is running and the orb is not visible; with the orb visible, CPU within the budgets of system spec 32.2.
- Memory: avoid per-frame allocation in the orb and the bridge; reuse buffers.

---

## 14. Accessibility

- Every icon-only button has an accessible label and a tooltip ("Stop all", "Switch theme", "Collapse sidebar"…). Set Slint's accessibility properties (`accessible-role`, `accessible-label`, `accessible-description`, values for progress and switches) and verify with Windows Narrator.
- Visible focus ring on every focusable control.
- Colour is never the only signal: zone dots, state pills, lock badges and presence all have words (in labels or tooltips).
- New waiting items and errors are announced through a live-region equivalent (the toast area's accessible text).
- High-DPI and Windows text scaling: test at 100 %, 125 % and 150 %; nothing clips at 1366 × 768 and 125 %.
- **Reduced motion** (Windows "Show animations" off, or the app setting): no pulses, sheens, bouncing dots or spinners (static markers instead), page transitions instant, and the orb in **Still**.
- The orb is decorative: it has an accessible description of the current presence caption, and nothing is communicated only through it.

---

## 15. Acceptance tests

Use Slint's testing backend with the fake event source and a fake facade, at 1440 × 900, 1280 × 800 and 1366 × 768, in both themes.

1. Startup shows the sidebar, top bar and Home with the orb (Lite in tests) and the quick composer; no warnings in the log.
2. Side-by-side screenshots against the reference look equivalent in both themes (manual checklist in `docs/ui-deviations.md`).
3. Sidebar: collapse and expand; badges update from `nav.badges`; `Ctrl+1…0` navigate; tooltips present when collapsed.
4. Sending from Home switches to Chat and moves the orb behind the thread at the configured opacity; it keeps receiving frames (frame counter increases) at ≤ 30 fps; text contrast sampled over the orb stays ≥ 4.5:1.
5. Replaying the reference scenario with the run line **expanded** (collapsed, only pending items may show): Herald answers while a run group fills with memory, plan, delegate, checkpoint cards; the yellow approval waits; **Approve once** calls the facade and resolves only when the patch event arrives; **Always allow this** shows the remembered note; the error card moves from recovering to resolved; the lesson card appears; the red request waits; a challenge adds a round and typed text survives a patch; the held outbound action shows the exact content; the report card offers **Save as playbook**; the run group is collapsed again at the end.
6. Herald chips trigger nothing until clicked; the handoff card's undo cancels within 3 s.
7. Composer: target switch, `/` menu, model picker (no local models entry), effort control with exactly Low, Mid, High, Extra High, Max; an approximated or unavailable level shows the dimmed style and the note text from the event.
8. Orb: every presence phase maps to the right state; the governor steps down under an artificial frame-time load and back up after headroom; minimising the window stops frames; reduced motion selects Still; light theme uses lens mode.
9. Hive: agent override shows "(set by you)"; files filter and drawer behaviour below 1280 px.
10. Vault: folders expand to at least 6 levels; search shows timing; wikilinks open notes; hostile Markdown renders as text.
11. Zones: dot clicks call `save_zones`; greening `C:\` asks; Test a path returns red for `D:\VaultBackup\x`, green for `D:\Vault\Hive\Tasks\a.md` (fake facade implementing the engine's rules); Remembered lists and forgets.
12. Inbox: accept, edit-and-accept and reject call the facade; quarantined proposals cannot be accepted.
13. Stop all asks, shows the halt banner, sets agents to stopped, cancels pending cards; Herald input stays enabled; Resume restores.
14. Floating orb and quick bar: hotkey opens the bar; Enter sends to Herald; Escape closes; the floating orb hides while the main window is focused (default) and shows the waiting badge.
15. Escaping: a file named `<img src=x onerror=alert(1)>.md` and an agent task containing `<b>` render as literal text.
16. Keyboard: every control reachable; shortcuts work; Escape closes overlays.
17. No local-model UI, no voice UI exists anywhere; no other-agent control appears outside the Other agents page and its approval cards.
18. Chat | Terminal: switching mid-run keeps the run, draft text and scroll position; approving in either view resolves both; hiding the Terminal view stops its drawing.
19. Keybinds: recording, Escape, a clash, reset; a changed shortcut works at once.
20. Launch and Other agents: empty, filled and narrow (1000 × 640) layouts; setup can be cancelled at every step and leaves nothing behind.

---

## 16. Things that go wrong in Slint (avoid these)

- Touching Slint objects from tokio threads. Only `invoke_from_event_loop` crosses into the UI thread; hold `Weak` handles.
- Rebuilding a `VecModel` on every event: resets scroll and loses input text. Update rows in place.
- Strong reference cycles between callbacks and components (use `as_weak()`).
- Doing GL work outside the rendering notifier, or using a texture from a different GL context (the floating orb window has its own context and its own renderer instance).
- Forgetting to request a redraw for the orb only when needed: drive it from a timer that the governor starts and stops, never a permanent animation.
- Heavy `if` trees in `.slint` for many card kinds: use one component per kind and a small dispatcher.
- Text elision: set `overflow: elide` and test long paths; left-elide folder paths in Rust before handing them to Slint.
- Assuming a window property exists (`always-on-top`, transparency, no-frame) without checking the backend: verify on the winit backend on Windows 10 and 11 and record it.
- Colour hard-coded in a component instead of `Theme`.
- Agent or note text bound to anything that could interpret markup.
