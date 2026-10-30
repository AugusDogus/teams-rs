# The rune window

2026-10-30. How the rune window (`ui-rune/`, package `teams-rune`) looks, moves and takes the keyboard in rune-kit's look, and what it stands in for where rune-kit falls short. Modelled on deadbolt's `docs/app.md`. The plan is `~/work/teams-rune-notes/kit-plan.md`; where its "Decisions (2026-10-30)" section and this file differ from its earlier sections, they win. Lanes A to D fill in their rows and keep this file current: a row says what the window does now, not what was planned.

## Look

- **Theme** (`src/look.rs`). OpenCode's (`rune_theme_opencode::kit(dark)`, as hokum and deadbolt draw with it) is the default and is taken exactly. T3 Code's palettes and the themes imported from VS Code, chosen in the `prefs.json` the window shares with the GPUI app, recolour it: their colours become the Kit's tokens and the Kit keeps OpenCode's type, radii, glyphs, shadows and motion. `Look` keeps the field names the views read since the first build, each now a Kit token; `Look.kit` is the Kit; `accent_text` is the accent as ink. Contrast reshapes the text and borders of any theme. Glass (frosted floating surfaces) is a switch of its own (`prefs.glass`, this window's field, written only once chosen): off for OpenCode, on for a palette until chosen otherwise.
- **The shared prefs.json.** Every theme field the GPUI app writes is kept and written back as it was (`tests/app/m11_settings.rs`, the live copy's round trip). Choosing OpenCode saves no choice (`None`), as Waku's own palette is no choice to the GPUI app; `teams_model::theme::OPENCODE` names the id, which the GPUI app draws as its own palette. An observer or offline window writes nothing.
- **Type** (`look.rs` constants): OpenCode's `Type` under the names the views use (a unit test pins each). Fonts: Inter and IBM Plex Mono from `rune_theme_opencode::FONTS`, the UI and code fonts chosen in Settings in front of them, Noto Color Emoji after each (`src/fonts.rs`).
- **Chrome** (`src/chrome.rs`). Kit components for buttons, icon buttons, switches, text fields, segmented controls, selects, comboboxes, keybinds, rolling text, progress and the window shell. Menus, dialogs and notices stay ours on Kit tokens, drawn as the kit draws its own, each a stand-in listed under Rune gaps: `chrome::menu*`, `chrome::Dialog`, `chrome::notice_pill`. Content (rows, transcript, composer box, call stage, calendar grid, palette card) stays ours on Kit tokens.
- **Overlays.** Kit overlays (a Select's or Combobox's list, a PopupList) build into a `floating: &mut Vec<El>` the caller hands down, mounted last over the window (`view::root`, `call::window::root`). It runs through `threads::chat_area`, `transcript::view` and `composer::view`, through `topbar::view` to `calendar::toolbar::trail`, and into `call::view::view`. A layer (`layers.rs`) is one full-window El; its own kit overlays go in as that El's last children (`Dialog::floating`).
- **Focus.** A kit button the composer's tools, the hover bar, jump to latest or the call bar sit on is built `chrome::keeps_focus(..)`: out of the Tab order, a press leaving the focused field focused, so Space never presses it after a click. Rows stay out of the Tab order.

## Screens

| Screen | Now | Lane |
|---|---|---|
| Window shell | Our sidebar slot and top bar on Kit tokens; sidebar folds on the Panel animations setting | A: `SplitView`, `PaneState`, `Toolbar`; "Teams" and the Loader in `sidebar_header` (critique 5); Settings keeps the chat sidebar mounted, inert, under its own nav (critique 4); `PaneState::new(SIDEBAR_W).with_width(prefs.sidebar_w)`, saved whenever it differs (critique 11) |
| Sidebar rows, sections, drag | Ours, recoloured | A: Kit hover, selection and type (§4.2) |
| Top bar | Ours | A: kit IconButtons and Buttons with `.help()` texts kept (critique 14) |
| Menus (row, channel, team, snooze, presence, members, field) | Ours on the Kit's floating surface | A, D: `chrome::menu*`; each closes through its own close (critique 2) |
| Dialogs (rename, new section, add member, duration, org) | Ours on the Kit's overlay surface | A: `chrome::Dialog` |
| Notice | Ours on the floating surface | A: `chrome::notice_pill` |
| Palette | Ours on the overlay surface | A: Kit tokens, Keybinds |
| MCP approval card | Ours, hex Deny and Allow | D: Kit tokens; Allow out of initial focus and Tab reach (critique 8) |
| Transcript, bubbles, receipts | Ours, recoloured | B |
| Composer | Ours (glass from the theme while glass is on) | B: kit frame, Send IconButton, tools `keeps_focus`, PopupList for mentions into `floating` |
| Drop zone, upload card | Ours | B: Kit tokens, Progress for the upload |
| Emoji, GIF pickers, who reacted, Seen by | Ours on the floating surface | B: `chrome::raised` / `raised_in` |
| New custom emoji dialog | Ours | B: `chrome::Dialog` with its own close (keeps its "not while on its way" refusal) |
| Call surface, bar, pre-join, incoming | Ours | C: IconButtons `keeps_focus`; Leave and Decline `chrome::filled(Danger)`, Accept `filled(Success)` |
| Meeting window | Ours | C: inspector with a per-window `PaneState` synced in poll (critique 7) |
| Recordings, recap, video | Ours | C |
| Matting setup (offer, downloading, failed) | Ours | C: `chrome::Dialog`, Progress |
| Calendar, event flyout and dialog, New event | Ours, recoloured | D |
| Settings | Ours; Appearance lists OpenCode first, the Glass switch, both font pickers | D: hokum's sections, kit Switches and SegmentedControl |
| Viewers, Files | Ours | D |

## Keyboard

Window keys go through `shell::on_key`, so they work with focus on a button or nowhere. Overlays take keys first; each closes through its own close. Focus set from state lands a frame late: tests run a frame between the key that moves focus and typing.

| Key | Does | New with the kit look |
|---|---|---|
| typing | into the composer, or the filter when it has focus | |
| Enter, Shift+Enter (composer) | send; new line | |
| Up (empty composer) | edit our last message | |
| Ctrl+B, Ctrl+I, Ctrl+U, Ctrl+Shift+S (composer) | bold, italic, underline, strike | |
| Up, Down, Enter, Tab, Escape (mention list) | move, pick, close | |
| Alt+Up, Alt+Down | the chat above or below | |
| Ctrl+E | focus the filter, reopening a folded sidebar | |
| Up, Down, Enter, Escape (filter) | walk matches, open one, clear then leave | |
| Ctrl+K, Ctrl+N | search palette; new chat | |
| Ctrl+1, Ctrl+2, Ctrl+4, Ctrl+, | Activity, chat, calendar, Settings | |
| Ctrl+Shift+B | fold or unfold the sidebar | yes (Lane A) |
| Escape | one thing closes, in `escape.rs`'s order | |
| Space (no field focused) | play or pause the last video; never a call-bar button pressed by the pointer (`keeps_focus`) | guarded (critique 6) |
| Tab, Shift+Tab | walk the kit controls (top bar, dialog fields and buttons) | yes |
| Up, Down, Home, End, Enter (our menus) | as now | |
| Left, Right (segmented control focused) | change tab or view | yes |
| Shift+F10, Menu key | the focused element's context menu | yes |
| Ctrl+Shift+M, Ctrl+Shift+O, Ctrl+Shift+H (in a call) | mute, camera, hang up; shown in the buttons' tooltips | tooltips |
| Enter (pre-join) | join | |

## Motion

Rules (deadbolt's): what the hand does at speed is instant; motion only where something moves; no hover fades or pointer cursors on rows and buttons; overlays use the kit's motion; under reduced motion rune keeps only fades.

| Change | Who causes it | Motion |
|---|---|---|
| Open a chat, switch view or settings page, filter | user | instant |
| A chat moves to the top on a new message | agent | slides from where it was drawn (rune 9802277, since the 8ea2c07 bump) |
| Sidebar fold | user | the Panel animations setting's ease-out now; Lane A: SplitView's disclosure spring, and the setting goes with both its readers |
| Thread panel opens | user | the Panel animations setting now; Lane A moves it to `k.motion.disclosure` with the sidebar's (critique 10) |
| Menus | user | ours: arrive from their trigger (`motion::pop_in`), go at once; lanes: the kit's (next frame, fade out 0.25 s) |
| Raised popovers (pickers, profile, flyout) | user, pointer | `chrome::raised_in`: fade and 0.96 scale from the anchor on `k.motion.overlay` |
| Dialogs | user | `chrome::Dialog`: scrim and panel fade on `k.motion.overlay`, no rise |
| Notice | app, agent | `chrome::notice_pill`: rises 12 pt with a fade, leaves the way it came |
| Exits | any | `Spring::NONE` (`motion::EXIT`), instant under reduced motion too |
| Jump flash | user | lit at once, fades linearly over 1.6 s (`Transition::none`) |
| Theme or appearance change | user | instant, the whole window in one frame |
| Spinner | app | turns; breathes under reduced motion (rune stills loops) |

## Rune gaps

Each stand-in names what rune-kit lacks and the upstream ask. At every bump this list is reread, and a stand-in the kit now covers is swapped for the kit component in its own commit. rune and rune-kit are not patched here (vendor or fork is the user's call).

| Stand-in | What rune-kit lacks | Upstream ask |
|---|---|---|
| `chrome::menu`, `menu_row`, `menu_item`, `menu_check`, `menu_separator`, `menu_heading` (all our menus) | `MenuItem` takes no app key (positional, G1); no destructive item (G2); submenus open only from state, no hover or Right arrow (G3); the scrim closes on a primary press only (G4); no custom row (reaction strip, presence header, status field) (G5) | Key setters, `MenuItem::danger`, hover-open submenus, secondary-press dismissal, `MenuEntry::Custom(El)` |
| `chrome::Dialog` (every dialog) | No header slots or footer, no height cap with a scrolling body (G14); builds nothing until `.open(true)` and without `on_close` | Header and footer slots, `max_h` with a scroll body |
| `chrome::notice_pill` (notices, the composer toast) | `Toast` has no timer or placement but bottom-right, its title truncates, its actions are unkeyed and its close unfocusable (G15) | Placement, keyed actions |
| `chrome::raised`, `raised_in` (emoji, GIF pickers, profile card, flyout, Seen by, who reacted) | Popover and HoverCard clamp to 200 to 320 pt and anchor only to a trigger they wrap, with no hover hooks (G6); `raised` and `anchor_at` are crate-private (G7) | `anchor(key)`, `max_width`, hover hooks; make them public |
| `chrome::filled` (call Leave, Decline, Accept) | No filled danger or success Button, no danger IconButton (G13) | Variants |
| `chrome::keeps_focus` | Button and IconButton focus on a pointer press; `preserve_focus_on_press` covers only unfocusable targets | A builder option for buttons that never take focus |
| Glass (`chrome::floating`, `overlay`, `menu::modal`'s backdrop) | No glass token in the Kit | None: glass is ours by the user's decision |
| `scrollbar.rs` overlay scrollbars, `autoscroll.rs` | No scrollbar or middle-click autoscroll (G12) | An overlay scrollbar |
| Sliders (glass opacity, contrast, video scrub and volume), date picker | No Slider or date picker (G12) | Slider, then date picker |
| Composer `text_input` in our box | TextArea has no paste hook or strike decoration (G8) | `on_paste`, strike spans |
| Our sidebar rows | `SidebarRow`'s avatar is 16 pt and its subtitle a String; `Sidebar::virtual_rows` hides `virtual_rows_version` and `on_visible_rows` (G9) | A sized avatar slot, an El subtitle |
| `sidebar_drag.rs` | `Reorder` handles one equal-height list by index (G10) | Not asked |
| Width saved by watching `is_resizing()` (Lane A) | No resize-end callback on `PaneState` (G11) | `on_resize_end` |
| `motion::breath` | Loader and Spinner stand still under reduced motion (G17) | Reduced-motion breathing |
| Names in kit labels scrambled, not blurred | Kit labels are Strings (G16) | El labels on MenuItem and Dialog |
| Device Select by label | `Select` chooses by label (G19) | Option ids |
| Toolbar band under the system frame | `Chrome` and `titlebar_inset` do nothing off macOS (G20) | rune patch S6 |
| `TextInput`'s focus ring | Can't be quietened (G21) | |

Earlier rune gaps (client-drawn frame, secondary press-down, inline images, Wayland file drop, the quit crash on the video-completion thread) are in `plan.md` §1.2 and the parity reports.

## Rune bumps

At 8ea2c07 (from 27e9745, 156 commits; `rune`, `rune-kit`, and `rune-theme-opencode` added at the same rev in the theme commit): nothing to adapt in the source, and every still renders the same pixels but three kinds the CHANGELOG's dev entries name: a link's underline ends on a whole device pixel, one pixel further at the link's end (underlines on whole device pixels: pictures, showcase, showcase-top, streamer, reactions, event-modal, streamer-event); the disabled device pickers in Settings > Calls fade as CSS opacity does, their shadow no longer showing through (settings-calls, at most 8/255); a dozen pixels of the who-reacted list's frosted backdrop (reactions). One test changed: a chat moved to the top of Recent is read where it draws once it has slid there (reordered rows slide from where they were drawn). Adopted there: `Spring::NONE` and `Transition::none` (theme commit). Also new at this rev: Linux windows read the desktop's colour scheme over the XDG portal, so a windowed run on a private bus starts a portal there (give `dbus-run-session` the test display, `DISPLAY=:98`, and send its output to a file); debug builds warn on stderr about slow patterns (`RUNE_PERF_WARN=0`), none seen in the tests.

## Run, test and snapshot

Never run cargo on the desktop: builds and tests run on the build machine through `scripts/remote-build.sh` (`.remote-build.env`).

```sh
scripts/remote-build.sh --rune test                          # every test, calls on
scripts/remote-build.sh --rune test --no-default-features    # without calls
scripts/remote-build.sh --rune test chrome::                 # one module of tests/app
scripts/remote-build.sh --rune --release                     # the release binary, fetched to ui-rune/target/release
scripts/remote-build.sh test --no-fail-fast                  # the root workspace (teams-model, the GPUI app)
```

The integration tests are one binary, `tests/app/main.rs`, each file a module of it: a new file is one `mod` line there. `testing::find_label(rt, role, label)` and `tap_label` reach a control by its role and label (kit parts' keys are the kit's and positional); `testing::runtime_of(state, view)` draws a view of the test's own in the window's fonts.

Stills, from the release binary last built remotely, into the git-ignored `ui-rune/snaps/LABEL/{dark,light}/` (meeting-window scenes as `w-NAME.png`, each with its element tree and stderr):

```sh
scripts/rune-snap-all.sh LABEL                                # every scene, dark and light
scripts/rune-snap-all.sh LABEL chat palette                  # only these
scripts/rune-snap-all.sh --prefs ui-rune/tests/fixtures/themes/t3-chat.json LABEL     # under a theme
scripts/rune-snap-all.sh --prefs ui-rune/tests/fixtures/themes/imported.json LABEL    # an invented imported theme
scripts/rune-snap-all.sh --compare A B                       # which stills differ, and where
scripts/rune-snap.sh --remote out.png --scene chat --theme light   # one still
```

A set's own noise, which differs between two runs of the same binary: a staged picture's made-up name (`composer`, `composer-plain`), a failed send's clock time (`composer-failed`, `upload`) and a playing video's frame (`call-video`). The reference sets for the lanes are `post-theme` (OpenCode), `post-theme-t3` (T3 Chat) and `post-theme-imported` (the invented imported theme), taken by Lane 0.

A window on the desktop, offline on the real cache and only on your own display and private bus:

```sh
env -u WAYLAND_DISPLAY DISPLAY=:98 dbus-run-session -- env RUNE_XDISPLAY=:98 scripts/rune-xshot.sh /tmp/x/shot.png 8 >/tmp/x/run.log 2>&1
```

Every process that could touch the shared files runs with `TEAMS_NO_PERSIST=1` (the scripts set it); networked runs take `/tmp/teams-live-run.lock` (rune-xshot does).
