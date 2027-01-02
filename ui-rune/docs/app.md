# The rune window

2026-10-30. How the rune window (`ui-rune/`, package `teams-rune`, executable `teams`) looks, moves and takes the keyboard in rune-kit's look, and what it stands in for where rune-kit falls short. Modelled on deadbolt's `docs/app.md`. The plan was `~/work/teams-rune-notes/kit-plan.md` (its "Decisions (2026-10-30)" section won over its earlier ones); this file says what the window does now. A change to the window's look, motion or keys updates its row here, and a new stand-in gets a Rune gaps row.

Rune is the desktop client. References to GPUI and its old root `src/`
paths below record behavior carried over from that implementation. For
the original source, use `git show 5c42e3d5:src/ui/app.rs`.

## Desktop profile

Resolve the profile once with Rune [AppDirs](https://github.com/anomalyco/rune/blob/4e62763f9731decf3f09a1fcb73ad3b3d2b53f70/crates/rune-core/src/dirs.rs), before reading fonts or starting the window.
The app ID stays `teams-client`. See [profile paths](../src/services/paths.rs).

- Preferences use config. Unsent messages, reply targets, suggestion bookkeeping, the stash and its attachments use data. On Linux these default to `~/.config/teams-client` and `~/.local/share/teams-client`.
- The live lock owner imports each old file once without replacing newer data. It copies the attachments before their index, then writes `.cache-import-v1`. Keep the marker even after sending or discarding every draft. The old files remain available for rollback and can contain private data.
- Observer windows can read the old location before import. Offline scenes use memory. An absolute `RUNE_DIRS_ROOT` relocates the account, login browser, feed files, lock, UI state, logs, downloads, media and recordings together. A rooted package needs an explicit `TEAMS_RUNE_LIVE=1` for Live. It skips the production desktop entry, notifications, updater, badge and MCP server. The supervised canary still shares the real session and lock and uses its own scratch setting instead.

Rooted profiles read the draft feed only from their own config folder.
The normal profile still accepts the test environment overrides. Rune
routes subsequent launches and Teams links to the live window for that
profile. Reopening it during a call keeps it open after the call ends.

The main window saves `window.json` in data through the ordered writer.
Only the same tenant and account resume the last chat. Explicit launch
links, views and chat requests take priority. A reader at the bottom
keeps following new messages. Otherwise Rune's row key and viewport
offset restore the reading position, without a highlight. A wheel gesture
or Jump to latest cancels a pending restore. A selection applies only
to the unchanged draft. The window file contains no message text.
Rune discards positions outside the connected displays. Wayland decides
the position and the client restores the size and maximized state.

Teams keeps its typed JSON document and ordered writer. Rune's key store moves malformed files aside and starts empty. Teams preserves an unreadable file in place and warns before accepting temporary changes.

| Storage pattern | Examples from Anomaly |
| --- | --- |
| Rune preferences in the config folder | [Crypt](https://github.com/anomalyco/crypt/blob/16643975afb67537a38a413829c92cdc1ccc5e37/apps/desktop/src/store.rs), [Furiten](https://github.com/anomalyco/furiten/blob/d9e257a8ff3fb8edfec80cf804f32461bdae3c4e/apps/desktop/src/app.rs) |
| Separate configuration and runtime state | [Deadbolt](https://github.com/anomalyco/deadbolt/blob/65d57e5f84bf799c1d5aa1cfc95f91c20f48af3e/crates/client/src/paths.rs), [Hokum](https://github.com/anomalyco/hokum/blob/e2e31b146792da21b9c6c691703433a6d2d72bbe/src/style.rs) |
| Durable drafts and isolated development profiles | [OpenCode](https://github.com/anomalyco/opencode/blob/4bcb68cd0f42825cc51dd56912a3c237986069d0/packages/desktop/apps/desktop/src/workspace/system/dirs.rs), [OpenCode Rune](https://github.com/anomalyco/opencode-rune/blob/2f3114d433a17e55a5221431f8d2b3cc1d746713/apps/desktop/src/workspace/system/dirs.rs) |
| Mark completed migrations | [Hex](https://github.com/anomalyco/hex/blob/f1d2f3ac3631336e9aab2227f9ec36ac2997c620/src/app_settings.rs), [Clip](https://github.com/anomalyco/clip/blob/c7e1d9b1bddf02ac96e90314bbca7b2dddc67ec0/src/settings.rs) |
| Atomic, owner-only writes | [Spaceman](https://github.com/anomalyco/spaceman/blob/39e01d1fe66034703e83c83e506f9f2cd1d09543/src/state_file.rs), [Totem](https://github.com/anomalyco/totem/blob/d03311f0b789fad3bdfbfa590a0593712f5fcd33/apps/totem-ui/src/store.rs) |
| Long-lived JSON in application data | [Grim](https://github.com/anomalyco/grim/blob/9a18ccea8047e17abbec687251123eb7955134a8/native/crates/app/src/workspaces.rs), [Graft](https://github.com/anomalyco/graft/blob/b4514343d61c1306d5278b4e62f929b6dcb92668/crates/git-core/src/persist.rs), [Flicks](https://github.com/anomalyco/flicks/blob/91f9b0f8ce67679dfa90f90aa32fd2dd97019572/apps/apple/Flicks/Model/Storage.swift) |
| Atomic composer saves | [OpenCode Mobile](https://github.com/anomalyco/opencode-mobile/blob/acb37b69462152c842d736695c1f8b36c96f13cf/ios/OpenCode/Composer/ComposerPersistenceStorage.swift) |

## Native desktop builds

See [macOS and Windows](platforms.md) for packaging, offline checks, permissions,
and current limits. On these desktops Rune keeps the system window frame.
Keyboard commands use Command on macOS and Ctrl on Windows and Linux. The
calendar help uses the same shortcut labels as the rest of the window.
The Microsoft sign-in browser and system screen picker use native APIs
because they require the platform's browser profile and sharing consent.

## Offline site demo

`ui-rune/web` builds the same window with fixture data and its own lockfile.
Keep its Rune revision aligned with `ui-rune/Cargo.toml`. Rune's `media`
feature supplies the surface types used by the shared views. The browser
camera preview uses local pixels. The demo has no sign-in or disk writer.

On the build host, install the pinned toolchain's `wasm32-unknown-unknown`
target and `wasm-bindgen-cli` 0.2.129. Run `ui-rune/web/build.sh target/web`
from the repository root. Copy the entire `ui-rune/web/target/web` directory
back, including the generated snippets. Run `bun ui-rune/web/package.js
ui-rune/web/target/web` to rebuild `site/teams-demo.js` and
`site/teams-demo.wasm`. The separate `site/camera-effects.js` bundle changes
only with the effect or its runtime.

Open `site/index.html` offline in a headless browser. Check that the demo
canvas stays mounted once `#sandbox` clears `aria-busy`, then exercise the
examples, theme switcher and fullscreen controls. In Design review, the
members button should sit at the toolbar’s right inset. Expand the demo
and check that the button moves clear of Exit fullscreen. After exiting,
the divider and reserved space should disappear, including on phones.
Switch from Suggested edit to Stash and back to Chat before the highlight
fades. Chat should stay selected.
Choose Recordings from the sidebar or Explore demo. Grid and List mix
three local examples with three Teams recaps. Opening a player or downloading
a video loads that clip from `site/stories`. The covers and cue points are bundled.
Launch planning, Search incident review and Field guide colors show
attendees, people seen in the call and transcript speakers respectively.
Check the names on hover, recap search, WebVTT and video downloads, and Play
here. Playback stays inside the demo. The generated conversations and
participant lists come from `web/src/recording_catalog.rs`.
Design review and Mobile walkthrough have video and timed transcripts.
Ops standup is audio only. Transcribe reveals its prepared transcript for the
session. The demo runs no speech model, meeting service or disk scan.
Pick a speaker or timestamp, scrub, change speed and hold for 2×.
Full screen uses the demo viewport directly. Exit or Escape restores the
same recording at the prior window size and speed. Back returns to the
library. Leaving Recordings stops playback. Run
`bun ui-rune/web/check-recordings.mjs` against the packaged site.
In Schedule a meeting, add Clara, try a suggested time in Scheduler and
save. Reopen the meeting from the week grid. Series creates twelve occurrences
in local wall time. Changes to an occurrence, responses and calendar visibility
stay in this tab. In Channel files, check both workbook tabs and download a
runbook. Switch to Builds for its own set of files. In Sample screen share,
zoom and pan the bundled slide, stop sharing, then share again. None of
these actions should contact Microsoft or request capture permissions.

Run `bun ui-rune/web/check-workspace.mjs` against the packaged site for CPU
rendering. With a WebGPU adapter, repeat with `--webgpu`. Each run checks
the actual canvas context and samples avatar pixels before, during and
after Streamer mode. The demo asks the browser for an adapter at startup
and uses Rune's CPU renderer when the browser returns none.
The sample directory, messages, replies, files and calendar use one cast.
Follow the planning invite from Activity to the chat and play its recap.
Activity comes from the sample messages, reactions and pending invitations.
Posting or replying follows a thread unless you explicitly unfollowed it.
Under Engineering, “Staging deploy failing” ends with your reply and starts
read. Open the unread postmortem thread. Its dot and Felix’s reply in
Activity should clear together, leaving the reply in General unread.
Mark all read clears the remaining reply notifications and thread dots.
Send the suggested reply in Incidents and reopen it. The thread keeps its
title and stays read.
Search for “queue” to find a reply in Builds. Try the org chart, forwarding
to personal notes, creating a group, moving chats to sections, reviewing
a suggested reaction and sending a GIF. The GIF collection is bundled
and searched locally. Agent settings shows two sample approvals. Pause
access, remove one and review a waiting draft. The demo uses the bundled
feed without credential fields or a running MCP server.
Text and workbook attachments use the regular file
viewers. Downloads use only bundled files or files chosen in the tab.
The tab keeps up to 128 sent file attachments totaling 64 MB, oldest out
first. Reloading resets the sample workspace.

Run `bun ui-rune/web/check-emoji.mjs` with Playwright Chromium installed
(`bunx playwright@1.63.0 install chromium`). It checks desktop and phone
layouts. After Channel thread, Team call or Weekly calendar, choosing Emoji
picker from Explore demo should focus Search emoji immediately. Escape
should leave the draft intact and Enter should insert the first result.
Also scroll past the bundled reactions and send an emoji in the sample chat.
The demo keeps the Teams shortcut catalog and renders unbundled emoji
with the browser’s local emoji font on demand. Artwork and glyph coverage
vary by device.
With the demo script blocked, only the eight static examples should be
listed and Open Recordings should focus the audio sample.

Enable Rune's browser bindings and image codecs explicitly when building
without default features. Check for illustrated faces in chat and calls.
The fallback images in `site/shots` use the same canvas at 1280 × 800 and
432 × 504, both at 2×, encoded with Pillow as WebP at quality 89, method 6.

The desktop gallery includes `recordings-grid` and the separate meeting
window's `meeting-share` and `meeting-video`. Speaker rings start at the
microphone's current level before the first live update. The emoji picker
uses synthetic art for unbundled results. The GIF picker opens from its
composer button. Anomaly sheets blur the backdrop when glass is enabled.
Pre-join keeps a plain dim backdrop in the main window.

## Offline and observer windows

Offline windows use cached data or fixtures. Observers use the saved session
and can only change messages in the Notes chat. When a feature needs a live
copy or a build with calls enabled, its notice directs the user there.
Linux launchers request the live copy and register `msteams:` links through
`scripts/install-desktop.sh`. Existing launchers keep their installed paths.
App links (`msteams:/l/app/<id>` and the equivalent Teams HTTPS links)
open Microsoft's app details and installation dialog in Teams on the web.
The browser uses the link's tenant when supplied. The desktop client
does not install the app or switch accounts.

## Guarded live check

Use Rune's headless tests and `--script`, `--tree`, and `--snap` for UI
verification. UI tests run on fixtures without a desktop session. Reserve
account sign-in for the user and check authenticated behavior headlessly.

For a supervised sign-in, use a release built with `scripts/remote-build.sh --rune
--release --no-default-features --features canary`. Stage that binary at
`ui-rune/target/canary/teams` separately from the everyday release.
Close the live app, then run `python3 scripts/rune-live-check.py --sign-in` and finish
Microsoft sign-in in the window. Omit `--sign-in` to check session resumption.

The app opens Notes with a draft from a loopback feed. Verify the log says
`Canary` before typing. Press Tab to insert the marker and send it in Notes.
Confirm the terminal reports `done` to the local feed. Close the guarded
window before running `target/release/api-probe notes-canary '<exact marker>'`.
The probe edits, reacts to, and removes that marker in Notes through the same
client Rune uses. Build it on the build machine with
`scripts/remote-build.sh --release --locked -p teams-probes --bin api-probe`.
Exercise notification routing with the fake notifier in `m6_desktop`.

This run holds the real live lock and persists the real sign-in. The launcher
gives it a scratch cache and data directory. Calls, MCP, global presence
updates, and writes outside the approved chats are disabled.

## Look

Start with the styled Rune-kit component. Let the kit choose the layout, spacing, colours and interaction states. Adapt the surrounding form when that makes the component fit. Matching an older screenshot alone is insufficient reason to use a headless primitive. Record the specific limitation under Rune gaps if a styled control cannot meet a functional or accessibility need. This choice is independent of running the app headlessly for tests.

- **Theme** (`src/look.rs`). OpenCode's (`rune_theme_opencode::kit(dark)`, as hokum and deadbolt draw with it) is the default and is taken exactly. T3 Code's palettes and the themes imported from VS Code, chosen in `prefs.json`, recolour it: their colours become the Kit's tokens (their grounds as OpenCode's sit: the sidebar the deep ground under the shell and a call's tiles, cards the first layer and the raised surface, our bubbles the second, so a field, a segmented track or a menu is a step off what it is drawn on) and the Kit keeps OpenCode's type, radii, glyphs, shadows and motion. `Look` keeps the field names the views read since the first build, each now a Kit token; `Look.kit` is the Kit; `accent_text` is the accent as ink. A palette's focus rings (the Kit's `border_focus`) are its `ring`, T3 Code's `--ring`, where it names one (T3 Chat's dark rings in pink #db2777 over its crimson accent #a3004c, 3.2 to 4.3:1 on its grounds where the accent was 2.2:1 on its canvas), else its accent (`Theme::focus`, `m3_shell`); OpenCode keeps its own. What is ours or in focus without being focused (our reaction chips, the org view's person) is edged in the accent as the GPUI app edges it, never in the ring (`Look::accent_edge`: OpenCode's `border_focus`, as it always drew them, a palette's accent; `m3_shell`). Contrast reshapes the text and borders of any theme. Glass (frosted floating surfaces) is a switch of its own (`prefs.glass`, this window's field, written only once chosen): on under every theme until turned off, the Kit's own surfaces then. Until 2026-12-09 it started off under OpenCode, and the opaque toasts and menus read as the blur being broken.
- **Preferences.** Rune preserves older theme fields in `prefs.json` (`tests/app/m11_settings.rs`). Choosing OpenCode saves the default (`None`). Observer and offline windows leave the file alone.
- **Type** (`look.rs` constants): OpenCode's `Type` under the names the views use (a unit test pins each). Fonts: Inter and IBM Plex Mono from `rune_theme_opencode::FONTS`, the UI and code fonts chosen in Settings in front of them by name (rune loads an installed family through fontconfig, and passes over one that isn't installed), Noto Color Emoji after each (`src/fonts.rs`). A font chosen in Settings draws at once in both windows (`Tx::set_font_families`, asked for from the poll, `Teams::follow_fonts`); an observer's choice stays in its window, its prefs.json untouched (`m11_settings`). Until the 07c369b bump the chosen families' files were read and leaked at start and a change showed on the next start.
- **Chrome** Rune-kit owns the window shell (`SplitView`, `PaneState`, `Toolbar`), fields, menus, icon buttons, selects, switches and progress. Anomaly provides the settings shell and standard text actions. Use `anomaly_rune_ui::Button` for a label with an optional leading icon, including small inline actions. Apply `chrome::keeps_focus` where a press should leave the editor focused. Keep the call controls’ semantic colours and readable foregrounds in `Look`.
- **Glass.** The composer and floating panels use Rune’s `BackdropBlur` with the theme’s saturation before the surface tint. Kit `Menu` takes a blur radius and tint only. Keep the theme’s CSS shadow radius for Rune’s `Shadow::blur`. The retired GPUI renderer interpreted that number as the Gaussian standard deviation, producing a wider shadow.
- **No hex in views.** Colours come from `Look` (its fields and its `kit`), never written out in a view. `grep -rnE 'Color::(rgb|rgba|hex)|\bhex\(|0x[0-9a-fA-F]{6}' ui-rune/src` outside `look.rs` finds one: `html_view/render.rs`'s `<mark>` ground for a highlight that names no colour (yellow-200, as the GPUI app's renderer has it; content, as the message's own colour is). The presence dots, the scheduler's busy magenta, Outlook's category hues and the meeting avatar keep Teams' hues (`Rgba::hsla`, semantic; busy and out of office on a dark ground the official client's own #D13438 and #D161C4, by hex in `people.rs`, never the theme's danger); the inline player uses the dark kit over video and the attachment controls use kit surfaces, and white words and glyphs sit on the accent's fill (today's date, the palette's badge, the date picker's chosen day), as the GPUI app's do; on a status colour's fill they take `chrome::ink_on`'s white or black. Words in the accent are `accent_text`, never the accent's fill.
- **Overlays.** Kit overlays (a Select's or Combobox's list), the mention list and our menus over the call bar build into a `floating: &mut Vec<El>` the caller hands down, mounted over the window's own (`view::root`, `call::window::root`), under the ringing call card and the agent approval card, so an open list's press-off scrim never takes the press meant for Accept or Allow. A view's overlays go up only while it is seen: a pane covered by another view, the settings page, a Files tab, a thread taking the area or a call's surface drops its own (the mention list), and its box's list closes when a view, Settings or the palette opens over it. It runs through `threads::chat_area`, `transcript::view` and `composer::view`, through `topbar::view` to `calendar::toolbar::trail`, into `settings::page` and into `call::view::view`. Forward mounts composer overlays after the sheet. Camera setup mounts its menu inside the panel. Each overlay closes through its own close: `Teams::dismiss_top_layer` for a layer (the calendar's menus and New event's pickers among them), `close_field_menu`, `cancel_new_custom_emoji`, `close_call_popover`; the mention list and New event's attendee suggestions have no backdrop (`suggestions.rs`), as the GPUI app's: a press off them goes where it lands, and they close as their query does (Escape, a pick, the caret leaving the `@query`; the attendee field letting the keyboard go).
- **Focus.** The composer tools, hover bar, jump to latest and call bar use `chrome::keeps_focus(..)`: out of the Tab order, a press leaving the focused field focused, so Space never presses it after a click. `chrome::filled` buttons (Leave, Decline and Accept) are never focusable. The sidebar's and the transcript's rows stay out of the Tab order. Every menu is a `menu` focus group of focusable rows, the kit's and ours alike (`chrome::menu`, `menu_row`), lit by one highlight in the Kit's hover wash for the pointer and the keyboard (`focus_highlight`); a menu over the window is a modal (`menus::popover`'s and `kit_menu`'s backdrop), so the keyboard goes into it as it opens and back where it was as it closes. The call bar's menus aren't modal: their rows (`chrome::bar_menu_item`) are lit under the pointer whatever has the keyboard and draw the Kit's focus ring when the keyboard reaches them.

## Screens

| Screen | Now |
|---|---|
| teams.rs demo | The web build loads illustrated portraits by fixture ID through Rune's picture cache. Edit `web/avatars/faces.svg` and run `web/avatars/render.sh` before rebuilding. While WebAssembly loads, keep the window at its final height with a centered app mark and fade directly into the first live frame without waiting for offscreen portraits. If the canvas fails or scripting is off, the page shows static previews. Each thread opens from the channel's posts and replies. Changes to messages, follows and profile status last for the demo session. Only the expanded demo reserves toolbar space for Exit fullscreen. On narrow screens, search fits inside the window and the call toolbar holds People, Notes and Chat. Messages fade out above the composer as they scroll under it. |
| Window shell | Rune-kit SplitView keeps the sidebar resizing and folding. When docking would leave less than 320 pt for the main pane, the sidebar opens over the content. Selecting a chat, pressing Escape or clicking outside closes it. Widening the window restores the previous docked width and open state. The chat surface sits flush beside the 56 pt spaces rail and sidebar. Ghost buttons on the rail announce the active space, unread state and waiting count. The outlined search field and compose button sit at the top. One account bar spans both lists, with the avatar centered under the rail and Activity, Calendar, Recordings and Settings on the right. The footer uses 16 pt icons with 32 pt targets from 316 pt wide, 28 pt from 268 pt, and 24 pt below that. When an update is ready, its circled up arrow takes space from the profile label before Activity. The other buttons stay in place. The profile highlight sits 4 pt inside the bar on the left, top and bottom and stays visible while the status menu is open. Folding the sidebar gives the rail its full height. Observer status sits below the content. |
| Sidebar rows, sections, drag | Inline rename uses `SidebarRow::renaming`. Its Anomaly Save and Cancel buttons take focus on press so the row stays open through the click. Enter saves, Escape or leaving the row cancels. The members menu keeps a dialog because the group may be hidden in the sidebar. The virtual list uses spaced uppercase section heads with trailing chevrons. The current section stays pinned above the rows with a hairline under it. Rune’s `ScrollFade` fades the bottom 22 pt of the list and 28 pt of the agenda only while more rows are hidden. Scroll margins keep keyboard navigation clear of the fade and heading. Drafts use Kit `ListRow` with a chat face, channel hash or notebook, a preview glyph and a count. Followed threads use mini `ListRow` with an unread dot and selected state. The branch line stays outside the button. Teams and channels use `ListRow` with expansion, selection, mute and unread indicators and waiting counts. Secondary menus cover the whole slot. The filter retains focus while the keyboard selects a channel. Chat rows keep their drag targets, presence and previews. Names line up and show in full on hover when truncated outside streamer mode. A team shows its own suggestions and unsent text above "CHANNELS" in one collapsible Drafts section (`team-drafts` scene). Selecting an unsent post or reply returns to its exact composer. An inserted suggestion appears only once. Streamer mode hides preview text, labels and tooltips. Home and Activity keep the global feed. Activity labels the list "UNREAD". The calendar's agenda (its title and days, "Now", answers' marks, overlaps grouped, Join) takes the list's place in your own space. The scrollbar sits clear of the split grip. Team and channel rows share a 32 pt plate. Filtering hides draft rows. A green handset replaces the timestamp during a call. Its tooltip and the chat’s accessible description say “Call in progress”. Recording status stays in the call window. Closed chats use existing previews, prefetches, updates or pushes. End events take precedence over stale starts. No extra call connection is opened. |
| Top bar | A Kit Toolbar over the main pane. The sidebar toggle leads, followed by the chat avatar and name or a channel’s team and name. Calendar navigation and view controls share the bar. Linux caption buttons sit at its right edge. A chat's header is the GPUI app's (`topbar::beside_title`): what it says by the name (a person's presence; a meeting's "Next: today, 3:00 PM" or "On now"; "Live · 17 min" with a green dot while its call runs) and its actions at the bar's right edge, Anomaly actions for Call, Add people, Meeting details and Join. Join is primary for a running call or from ten minutes before a meeting starts. Files and the members count keep Kit's expanded state. During a call the count shows participant faces and the number in the call. Under 640 pt of main card (820 for a meeting's chat) the actions are their glyphs alone, their labels their tooltips, so nothing runs over the title or off the bar (ours: the GPUI app's stay labelled). |
| Members panel | `transcript::members`, the GPUI app's `render_members_panel`: 240 pt down the chat area's far edge on the sidebar's ground, "ONLINE · n" then "OFFLINE · n", us first among who is with us and the rest by name, each a 32 pt face with its presence ringed in the panel's ground, a status under the name when it isn't Available, who is away dimmed; a row lit under the pointer opens that person's card and has the whole name as its tooltip. The header's members count opens and closes it where the area less the panel leaves the transcript 400 pt (no thread open), and opens the members menu where it doesn't; the kit `IconButton` at its head (Manage members) opens the menu. Whether it is open is the GPUI app's own setting (`members_panel` in the shared prefs.json, kept in `Prefs::extra`). Manage members anchors its menu to the panel button. The panel has its own overlay scrollbar. |
| Menus (row, channel, team, snooze, presence, members, field) | Kit `Menu` supplies the surface and actions for chat, channel, team, Snooze, members and field menus. `menus::kit_menu` adds the backdrop and optional glass. Members embeds the scrolling roster with its Remove buttons. Leave needs a second press. Paste stays disabled when the clipboard is empty. Presence keeps its own panel so rows can highlight under the pointer while the status field has focus. |
| Dialogs (rename, new section, add member, duration, org) | Anomaly `ModalPanel` and `ModalSheet` host the short forms, Add theme, status duration, custom emoji, calendar search, calendar shortcuts and message deletion. Delete starts focused. Enter activates the focused action, including Cancel. Held Enter cannot confirm. Organization, New event, recap and the video, text and spreadsheet viewers use `ModalSheet` with their own headers and scroll regions. Chat history uses a kit `RadioGroup`. Changing the days in the kit `NumberField` selects recent history. Focusing the field alone preserves the current choice. Status and reset time use two kit `RadioGroup` columns. Each status has a presence dot anchored to its radio row. The org view's tabs use Anomaly `Segmented`, its nav and pager kit `IconButton`s, and View profile an Anomaly button. Managers and direct reports use `ListRow`. Coworker tiles use outline buttons. Space and Enter open either. Streamer mode masks names and offices in the chart and its accessible labels. |
| Activity view, reminders, stack, Waiting on you | Kit `ListRow` for reminders and Waiting on you. Small Anomaly reminder actions sit outside the row trigger. The expanded stack reserves the height of the More in Activity button above the meetings. On hover, text-only Snooze and Join replace the calendar icon beside the subject so it stays readable at the minimum sidebar width. Waiting lists use Anomaly `StatusPill`. On the rail its translucent fill lets the tile show through, so Your chats and team counts use opaque Kit `Badge` with contrasting ink. Single digits are circles. Larger counts widen to 99+ and announce the full number. Check both tiles in `rail-counts`. One list down the middle of the view, 760 pt at most, as the GPUI app's: day headings, a row for each thing that happened (a badge on its picture for what it is, where it was heading its words), one person's reactions in a row folded into one until pressed; meeting reminders over it while there are any (ringing, then snoozed), with no tabs; an Anomaly Mark all read button in the bar. The sidebar lists unread conversations across spaces below any drafts. With none, it keeps the usual chats or team channels. An unread reaction alone lights the bell and stays in the feed (`activity-reaction` scene). Over your own chats the sidebar lists what is waiting on you (unread mentions, replies and invitations, four at most, then "N more"), their count on the channel each is in and on its team's tile. The stack over the foot holds meetings about to start only: cards on the first layer, lit under the pointer; Snooze, Join and Dismiss act on press down. Join is primary. |
| Person's card | Kit `Skeleton`s use `border_strong` on glass. The card and Org overview use selectable Anomaly `FactRow`s for availability, hours, local time and contact information. Streamer mode masks contact values. Email and phone `CopyButton`s copy the original values and share their confirmation across windows. Chat and Org use small Anomaly `GhostMuted` buttons. |
| Notice, composer toast | Chat notices center over the composer, excluding a members list or a thread beside it. A thread that fills the chat area uses its own composer. `chrome::notice_pill` (deadbolt's status pill) with the kit's close, rising on the row it rides in on and leaving the way it came, by its close or when its time is up: eight seconds, thirty for a failed request or more than 80 characters (the GPUI app's `render_toast`), which also have a kit `CopyButton` that copies the full text and shows a check for 1.5 seconds via `CopyButtonState`. Its words are `notice::words`: a failed request (`teams_model::failure::Failure`) as what failed, why in a sentence and the service's codes, each quieter than the last; any other words whole and wrapped, a second line (what to do about it) quieter. Nothing shown cuts an error: `status::whole` is its words on one line, and the Files tab's and the Forward dialog's failures are drawn whole, selectable, with Copy. The observer's status bar is one line cut by its width, the whole of it its tooltip |
| Personal bot chats | Use the installed app’s name and icon in the sidebar and header. The membership line names the bot once. An explicit notification-only flag replaces the composer with a neutral Anomaly callout and blocks forwarding, typing and sending. Preserve drafts while metadata loads. The `notification-bot` scene uses synthetic data. |
| Palette | The Kit input is a combobox linked to the grouped results and the active option. An Anomaly `StatusPill` identifies the submenu. Anomaly miniature keycaps show actions and navigation. A leading `>` ranks actions by name or assigned shortcut, including abbreviations. Ordinary chat and directory searches keep their original ordering. |
| MCP approval card | Anomaly `DecisionCard` separates the self-reported agent name from the permissions. Allow requires 400 ms of uninterrupted main-window focus with the current requester visible. Changing requests, hiding the name or losing focus resets `SettleGuard`. Tab skips both answers until Review is activated. Review starts on Deny and ends on focus loss or a decision. Streamer mode hides the requester and disables Allow until the name can be reviewed. Deny remains available. |
| Empty conversations | Anomaly `EmptyState` shows a New chat button with the current shortcut, or explains how to load uncached messages. Loading errors stay selectable. |
| View choices | Anomaly `Segmented` handles calendar views, appearance, message spacing, recordings layout, organization and worksheet tabs. In narrow panes, recordings put the switch below the toolbar and the date under the title. Calendar help stacks its shortcut groups below 688 pt. |
| Apps | In the live desktop app, Settings → Apps → Choose ZIP checks a new Teams app package locally. Review its name, version and manifest ID before selecting **Submit for review**. The exact ZIP goes to Microsoft Graph for organization approval. Cancellation or closing Settings discards an unsubmitted package. Streamer mode hides the details and blocks submission. Submission requires permission and does not install the app. |
| About and notices | `AboutPane` shows the build, copyable version and updater status. Packaged live windows can check for updates. A verified update adds **Restart to update** in About and a circled up arrow in the sidebar account bar. Hover or keyboard focus shows the staged version, matching release highlights from Rune’s cached manifest and any reason a restart must wait. Pressing the arrow restarts directly without a confirmation dialog. Kit’s `IconButton` keeps the disabled action focusable with `aria_disabled` and no press handler. About keeps the explanation inline. `ToastHost` shows settings and updater failures. Keep the existing notices for selectable error text, live privacy masking, Copy without dismissal and calendar Undo. |
| Workflows | Chat and sidebar previews read Adaptive Card text and facts. In the transcript, HTTPS actions are regular links. Forms, bot commands and remote images stay in Microsoft Teams. |
| Transcript, bubbles, receipts | A new personal chat omits the notice that its creator added both people. Day and unread dividers stay in place. A forwarded source with a destination uses a Kit ghost button. Enter or Space opens the original. The accessible name follows streamer masking. Compact previews use a Kit `Link` with the site at the end. Rich previews use a ghost button with the link role. A click or Enter opens the page. Remove stays separate. Streamer mode hides preview images, masks sites and scrubs known names from titles and descriptions. Wide code blocks use Kit `ScrollOverflow` arrows. Vertical wheel input still scrolls the transcript. Ours on Kit tokens: bubbles (`radius.lg`, the jump flash's corners with them), cards and dividers on the Kit's layers; the type the Kit's (kit-plan §4.2: names `ui_medium`, times `small` tnum, quotes, pills, forwards and the call and member lines `text_xsmall`, a subject `body_medium`, dividers, receipts and a link's site `small`, code `mono`), the message text `body` on the GPUI app's 1.618 line; links, mentions, the New messages divider, the reply card's rule, a forward's lit line and the replies pill in the accent's ink (`accent_text`), a file's icon in `icon_accent`; the replies button a kit ghost with faces, count and last reply time; code coloured by `SyntaxTheme::from_kit`, its Copy the kit's small `CopyButton`; the thread's Follow (pressed in while followed) and Close the kit's ghost buttons; jump to latest and the Activity and link preview dismiss buttons use a kit `IconButton` with an opaque fill over the content; reaction chips use Kit toggle buttons on the first layer with an accent edge when ours and a `RollingText` count. Emoji in message text their art as the GPUI app's inline flow draws it (`html_view::emoji`, the `emoji` scene): a 20 pt square in the line, centred on it, the line's height unchanged, several in a row each their own, from the frame the markup names (`Pic::EmojiFrame`: the CDN's 20 px frame in a line, its 40 px one for emoji alone, a tone's own), a custom emoji's art by its name in the tenant's list (`Pic::CustomEmoji`), else the file the GPUI app's cache keeps it in (`Pic::Local`, one deleted since), playing when it is a GIF (as gpui plays a picture with an id) while its row is in view and the window has the keyboard, through the pixels its room draws from, with no commit; a message of emoji alone 40 pt on 40 pt lines in its bubble (one emoji alone is still the bare 40 pt slot); only a line holding a picture taller than the text's line grows, to that picture, as the GPUI app's flow measures each line (a quote's 12 on 18 line with an emoji 20 pt, the rest 18; a blank line among emoji alone the text's own; `emoji-lines`); each in a blank room of its size from the first frame, until its art comes and for good when it can't be had (`emoji-loading`), so nothing moves when it does; a line may end on either side of a picture, whatever is beside it; a selection tints the pictures and copies their characters (a message's own picture, a lone emoji and a recording's card, which copy as a stand-in, are lit whole while a selection reaches them, as the GPUI app's `CopyStandIn` fills its bounds, a dragged selection's end anywhere inside one reaching it and the copy taking its placeholder: `transcript::stand_in`), a double click on one takes it, a triple its paragraph (`p3_inline_emoji`); a quoted reply's emoji are their pictures too outside streamer mode (the GPUI app's `quoted_text_el`); Rune’s `on_link` opens a message link on primary or middle click without starting autoscroll; the lone emoji's slot and a reaction's face are blank until their art comes, never the emoji font (the GPUI app's `standalone_emoji_el` and `reaction_face`), the classic six and applause bundled and in hand from the start and kept whatever the store's bounds (`Media::with_bundled`, the GPUI app's `load_reaction_images`, held for its life) and the reactions a message offers wanted with its row; a middle press on the list starts autoscroll as on the other lists, the rows' column an `autoscroll::text_column` so a drag over the text still selects (`p2_text_autoscroll`); a GIF or animated WebP plays at its own pixels up to a 480 pt box at the largest scale a window has been drawn at (`media::anim::frame_box`, 4x at most; one cut to a smaller box is decoded again once a window draws larger, and frames that would pass the 32 MB bound at that box are fitted to 480 px instead, keeping the box they were asked for, so they are decoded once), as gpui decodes each at its own size; a jump to a message (a quote's) reveals its row within the pane, mounted or not, then places it. Held against the GPUI app's on 2026-12-10 (`tests/app/parity_messages.rs`, the `parity-*` scenes): a channel's post a card on the first layer under its author (ours too, headed "You"), its bold first line its title (`address::post_title`), its footer "View N replies" with up to three repliers' faces, "Last reply …" and a chevron, pressed while its thread is open; a forward's quote boxed on the inset ground under the Forward glyph, the sender's face, name and time, its files in the box; a meeting's ended line standing for its call (the started line folds into it) with the span, the length and Recording where this computer has one, a running one "Meeting started", its time, the header's clock in words and Join (kit `Outline`); a day's label a pill on its rule and the same pill on what floats at the transcript's top once the first message in view isn't the first of its day (rune reports the rows in view, not where they are, so it comes a message later than the GPUI app's), shown only while the list scrolls and held and faded with its scrollbar (both apps since 2026-12-12, so at rest the line under it is whole), over a 20 pt fade of the canvas under the header; reactions and the forced-colour note ("Has a forced colour (#…)", its meaning its tooltip, Remove on ours once sent) under the message, never over its foot; a message on its way faint with no Sending line where the chat has no receipts; a run's later messages' times in the gutter under the pointer only; a mention of us on a box in the mention's tone; a long bare address drawn short (`address::shortened_links`), whole in its link, in a copy and in a pill by the hovered line outside streamer mode (`on_link_hover`, `html_view::link_tip`); a title-and-site link preview one 28 pt row, or nothing where the words give the address; pictures to the reading width (560 by 420, less a bubble's padding) and to a narrow pane's room with a hairline and, on a message's own, a mark in the corner under the pointer that it opens; file, link and video cards to a narrow pane's room; a video's controls there while it is fetched. Uncached conversations show the complete selectable load error. A new 1:1 has an empty transcript until its first send creates the thread. The hover bar fits against the right edge on its first frame. On a shorter left-aligned message it starts at the left edge. Right-aligned bubbles always keep the bar on the right. The day divider pins as it crosses the top edge. Seen and Seen by use 80% secondary text and 20% text accent in sRGB to stay distinct from links. Seen reserves its old line until the next message to prevent a jump. The last reaction row uses the space above the composer unless a tab needs it. A native worker samples decoded pictures for a flat background and fits likely screenshots by their pixel dimensions. The web demo keeps the declared size. |
| Message, link and picture menus | Rune-kit `Menu` with a row of ghost `IconButton`s sharing the hover bar’s reaction artwork and pressed state, keyed actions and a danger item for Delete message. Quick reactions load when recents change, even in a stationary chat. A distinct bundled reaction fills each unavailable slot in the menu and hover bar until its picture arrives. Link and picture actions use the same menu. Copy image preserves the original format on Wayland and uses PNG elsewhere. |
| Lightbox | Click a composer thumbnail to inspect it before sending or while editing. The picture fits the window. Click to zoom, drag to pan and press Escape to return to the draft. Local previews and Copy image use the staged bytes without fetching or uploading. Thumbnails use Rune’s pixel surface so the Kit mask and remove buttons stay independent. |
| Composer | The transcript and composer share a 720 pt column and 22 pt gutters. The single-line editor grows with the text. Attach, emoji, GIF, remove and anonymize use kit `IconButton`s. The mask toggles between Neutral and Submit and leaves focus in the composer. Send uses the `Submit` variant. A click on disabled Send leaves the editor focused. The Anomaly Retry button also preserves editor focus. Suggestions and the stash attach to the box’s top edge. Only the top banner has rounded corners. The `stash-open` scene shows a suggested reply above the open stash. The stash keeps the editor focused for Up, Down, Enter, Escape and Mod+Backspace. What stands over the box is the GPUI app's dock (`render_composer_dock`): under a banner as wide as the box (a draft's, the stash's list, the staged files) the reply's bar is as wide with square top corners and the small tabs (who is typing, the stash's) stand on that panel's top edge a corner's radius in from its sides; with the bar alone they stand beside it in its row; with neither they meet the box. Staged pictures and files, and the pictures of a message being edited (each with a cross that takes it out), are a banner over the box. A note beside the tools is two lines at most, the whole of it its tooltip. The `:name` list is headed by what was typed. In streamer mode a stashed message is "Stashed message", a draft "Suggested message" with its words hidden where they would show whole, and no draft is offered as the box's hint. |
| Suggested edits and forced colours | An Anomaly warning `Callout` names anyone who would be notified again, with names masked in streamer mode. Apply uses a kit `IconButton` with the same green skin as Accept. Remove uses a small Anomaly ghost button labelled “Remove forced colours” for assistive technology. |
| Suggested reactions | Drafts shows the emoji once and opens the target message or channel reply. In the `suggested-reaction` scene a dashed pill sits beside the counted reactions. Two Kit `IconButton`s keep the controls together as the row wraps. Hover the emoji for the reason, press it to approve or press × to dismiss. Streamer mode hides the reason and sidebar title. Approval reports completion after Teams confirms the reaction. If you already reacted, only the feed is updated. Dismissal and optional feedback go to the feed alone. |
| Post-send draft edits | After a successful text change to a sent suggestion, the composer offers **Draft edited** for 60 seconds. Typing keeps the optional note open. The app remembers the last 30 confirmed deliveries across restarts as draft IDs and hashed lookup keys scoped to the account, feed and conversation. A repeated `done` report with the exact Teams message ID lets Studio compare the current message with its original draft. Sending a note repeats that report with feedback. No message bodies are saved in this history. |
| Drafts for new chats | Drafts can name recipients before a Teams chat exists. The sidebar looks up new recipients in the Teams directory and shows their names and avatars, or the group topic and member avatars. Hover over a name to check the addresses. Missing or ambiguous matches keep the address labels. These previews stay in memory. Opening a draft checks every recipient again with a Kit loader. An incomplete or ambiguous match leaves the draft in place. Opening a draft never sends it. Tab or Insert places it in the composer. Only Send creates a group. Expand the draft to check the addresses and group name. Streamer mode hides these details. A confirmed send reports the actual conversation and message IDs to the feed. |
| Suggested drafts | A single draft in an empty composer grows to 24 lines when space allows. Withdrawing, dismissing or replacing a draft removes its own files and picture tokens, including while the chat is closed. Files added by the reader stay attached, even under the same name. Longer previews scroll down to the inline Tab hint with a Kit scrollbar. Clicking the preview focuses the editor. Opening the formatted preview hides the plain hint while Tab still inserts the draft. Send and Retry hide the draft immediately, and a failure restores its row. Only a confirmed delivery reports success to the feed. A successful send closes the original draft even after a chat switch or retry. The feedback prompt appears only if that chat is still open. Its Kit field takes a full line in narrow panes, with the actions underneath. The length warning wraps below the controls. A kit `Collapsible` shows the preview with separate trailing actions. Insert, Replace, Clear and Send feedback use Anomaly buttons. A single reply uses a ghost button to jump to the original message. One banner over the box: the line that takes a note for a draft's writer (asked by outcome, its limit said, what it sends in its tips), then a changed or withdrawn draft's line in the rows' place (pressed, a changed one shows its words; Replace or Clear, and the cross keeps), else the chat's one draft's row or the numbered list of several (under 320 points, then scrolling; a draft's words whole under 180). Insert says what it waits on ("Finding the message…", "Getting its files…") and does nothing meanwhile; it and the cross say what they do. A draft's files are a paperclip and count on its row and their names under its words; a channel's draft that answers nothing says it is a new post. |
| Forward dialog | Anomaly `ModalPanel` and `ModalSheet` keep the actions visible while the results scroll. Forwarding disables dismissal until the request finishes. The To and Message inputs each use a kit `Field`. The To field combines recipient chips and a plain kit `TextInput`. An embedded `PopupList` shows up to six unpicked chats with faces, masked names and descriptions. The field keeps keyboard focus while arrows reveal the active row. The list reserves space as results change and shrinks before the dialog actions scroll out of view. A pick focuses the composer above the original message. A partial failure keeps the message and only the failed destinations. A danger `Callout` lists the reason beneath each chat name. Copy includes only the failed chats. |
| Drop zone, upload card | A dashed accent border and an 8% tint mark the target pane. Anomaly `DropZone` shows the masked destination on a floating card. Rune delivers files to the underlying chat, thread or call pane. Kit `Progress` shows the upload. |
| Emoji, GIF pickers, who reacted, Seen by | Both people lists use compact `ListRow`s with selectable names, masked and unselectable in streamer mode. The pickers use the raised `reactions::popup::surface` with optional glass and a plain kit `TextInput` for search. Each virtual cell uses a ghost `IconButton`. The search field keeps focus. Reaction choices expose the pressed state. Inserting an emoji and adding a custom emoji are ordinary actions. GIF buttons announce Send even before the preview loads. |
| Local emoji previews | On desktop, open a message’s menu with right-click or Shift+F10 and choose **Preview local emoji**. The monitor icon beside search toggles local emoji (Ctrl+Tab in search). It lights up when Local is on. After its first frame the live app loads `Downloads/teams-emoji-candidates` in the background. **Choose folder** changes the source for this window. **Refresh local emoji** reads the folder again while keeping the current grid usable. A failed refresh keeps the last good set. The panel reserves three rows while loading, filtering and refreshing. Larger sets scroll. Search the filename and press Enter, or click a GIF, PNG or JPEG. One **Local** pill per window shows the emoji at reaction size. Click the emoji or label to change it. The × clears it, as does restarting. After choosing with the keyboard, Enter or Escape clears the preview. Shift+Tab then Enter reopens the local picker with that emoji highlighted. Previewing bypasses the Teams catalog, reaction writes, recents and disk cache. Matching GIFs and animated PNGs loop in the local grid while the app has focus and animated media is enabled. Reduced motion pauses playback. Returning to Teams emoji or closing the picker pauses the grid and keeps decoded frames in memory. Selecting a preview shares those frames. Opening on a new display scale refreshes the grid in the background. One timer serves both the grid and the selected reaction. Frames are filtered for the display scale at 26 pt in the picker, 15 pt in the reaction and 64 pt in the upload confirmation. The local grid uses the Kit’s raised surface to avoid blurring the transcript on each frame. In the live app, the local picker for that message shows the selected emoji beside **Upload to org…**. This opens a separate confirmation for the exact bytes shown. **Upload to org** publishes to everyone and may require an admin to undo. It never reacts to the message. |
| New custom emoji dialog | Names use 1 to 50 lowercase ASCII letters, digits, hyphens or underscores. For filenames, typing and paste, the field keeps explicit hyphens and underscores and removes accents when a letter has an ASCII base. Spaces and unsupported characters become one hyphen between words and disappear at the edges. For example, `Café & Code!` becomes `cafe-code`. A typed separator waits for the next word until the field loses focus or the user confirms. The Kit `Field` announces errors and confirmation stays disabled until the name is valid. Uploads accept PNG, GIF and JPEG content from 1 to 2,999,232 bytes. Picture and upload failures appear in a danger `Callout`. Long errors scroll above the buttons. Add waits for the service before another submission. Cancel, Escape, Close and an outside press dismiss the dialog unless an upload is pending. |
| Call surface, bar, pre-join, incoming | Kit `ScrollOverflow` arrows page the participant strip under a share. The mouse wheel also scrolls it sideways. A flat Kit SplitView spans the call window, with the title and clock in its toolbar and the stage above a 72 pt control bar. The pre-join Recording picker overrides the default for one join. Direct calls offer Off and This computer. Meetings also offer Microsoft Teams and Teams, then local. A Kit loader beside the clock marks a pending request. An Anomaly `StatusPill` shows the confirmed destination, a restriction, an unconfirmed request or a stopped recording. Local recording turns active after the first WAV checkpoint. Teams recording turns active on confirmation from the meeting. A write failure or ten seconds without audio frames raises a red badge and a main-window notice. Below 640 points, People, Notes and Chat sit in the toolbar. Opening a panel replaces the stage while the call controls stay visible. Closing it restores the grid or shared screen. Wider calls keep the selected panel beside the stage in the resizable inspector at its saved width. Anomaly `Picker` fields handle pre-join microphone, speaker, camera and background choices. Each window owns its focus and typeahead. The floating list reveals the selected row on open and follows the window’s glass setting and modal scope. At 432×640 the preview shrinks to leave room for all four choices. Anomaly buttons handle Add people, the camera toggle, object selection actions and pre-join Cancel and Join now. The five reaction `IconButton`s show bundled stills until the animations load. Linux shares the main window’s caption controls and native resize handles. A tile's name gives way to "(You)" and the muted mark, cut with an ellipsis (our own, at its smallest, is "(You)" alone). The muted microphone uses a danger `IconButton`. Its chevron shares the red glyph colour. The chat count uses a kit `Badge` with contrasting ink. The pre-join card stops 16 points short of a short window's edges and what is between its head and its buttons scrolls, so Cancel and Join now are always in reach; its meter's cells are dim from the first frame. In the separate meeting window, pre-join uses the same Kit `Toolbar` as an active call (draggable titlebar, recording badge and working window controls) with flat controls on the canvas and no duplicate inner close button; in the main window, the pre-join modal card stays over the dimmed chat with caption buttons mounted outside `interaction-scope`. A long caller's name on the ringing card is cut short: Decline and Accept stay in the window. A group ring opens the group thread from the invitation. Without a thread, Chat is disabled. Direct calls use the caller’s 1:1. The video pump wakes the window once per batch after updating all tiles. |
| Call notes panel | Both windows use a plain kit `TextArea` with a six-line minimum inside the scrolling notes page. Read-only access keeps navigation, selection and Copy. The observer sees the reason above the page. Editable notes have a field menu. Enter and Shift+Enter break paragraphs and continue lists. Escape goes to the window while the field keeps focus. Tab leaves it. After a break in a list, the caret lands past the new bullet. Each window tracks its own caret through remote edits. The shared Loop page follows the operation stream and reloads its snapshot on reconnect. Local edits use `display_edit_at`. A danger `Callout` offers selectable error text and Copy. The last page stays visible if the connection fails. |
| Meeting window | The same call surface as the main window's cover: one layout, the kit's. Each window holds the side panel in a `PaneState` of its own (`call::window::Here`, as the kit reaches a pane through a `fn(&mut Teams) -> &mut PaneState`, which can't borrow through the shared model's guard), kept with `call.ui.side` and `panel_w` by `Teams::sync_call_pane` in every poll and as a switch, a call beginning or ending changes them: a drag widens the panel in its window alone (`write_here`), the width it ends at is kept as a setting on the next poll (the call's 50 ms tick) and told to the other window, the edge a strip of ours (`call::side::edge`: 4 pt outside the edge, the GPUI app's strip's half there, and the kit grip's 6 inside it, over the grip) that stops the panel at 300 and 640 and never closes it, and does nothing on a double click, as the GPUI app's does (the kit's grip closes a pane dragged past half its narrowest). Accepted: the stage loses about 5 pt of height and 10 to 18 pt of width to the band, frame and card edges |
| Recording sources | List and Grid combine **Local** recordings on this computer with **Teams** recording cards from open and cached chats and channels, newest first. The app also checks the latest page of up to six recent meetings or chats with a recording preview, without marking them read. Open an older meeting chat and load the recording to include it. Local items open the local player. Teams items open Recap with the same permissions, playback, downloads and transcript as the original card. Repeated links appear once. **Attendees** come from a Teams attendance report matched to the recording time and meeting link. **Seen in call** shows others seen during a confirmed Teams recording session (the last 30 recorded meetings are cached for this account). **Speakers** come from the recording’s transcript when neither roster is available. These lists omit you and can be incomplete. Hover over the faces for names. Streamer mode hides the whole group. |
| Recordings, recap, video | The sidebar button and empty state use a stack of videos with a play triangle for saved recordings. Kit `ScrollOverflow` arrows page the participant strip. A speaker and timestamp share a ghost button. Space or Enter plays from there and the transcript remains selectable. Playback, transcription and recap failures use danger callouts with Copy. Recording grid tiles use outlined buttons. Enter opens the focused tile. The recap thumbnails use ghost buttons and leave keyboard focus to View recap and Watch in browser. Streamer mode omits screen thumbnails from the list, grid, chat and recap. Deliberately playing a recording still shows the video. Recap uses `chrome::Dialog::title_with` to blur names in streamer mode. The preview shrinks and the Anomaly playback and download buttons wrap in short windows. Tab moves from Play here to Watch in browser, Download video and the transcript download. A kit `TextInput` searches the transcript. Expanded video uses `chrome::Dialog` with small Anomaly Open in browser and Download buttons over the picture. Players use kit ghost `IconButton`s and knobless `Slider`s for position and volume. Dragging previews a time and releasing seeks once. The inline card uses the dark kit over video in either appearance. The recordings list uses `ListRow` with a thumbnail, date, transcript status and participant faces. Back and Transcribe use Anomaly buttons. A labelled kit `Progress` shows transcription progress. Expanded video fits the window. Inline and expanded errors scroll and offer Copy without taking focus. |
| Camera backgrounds | Kit buttons hold the 16:9 previews. Remove is a separate icon button. Streamer mode blurs the gallery and uses numbered picture labels in Settings, the call menu and pre-join. Device picker keys omit file paths. |
| Matting setup (offer, downloading, failed) | Anomaly `ModalPanel` and `ModalSheet` keep the actions visible. A `ListRow` shows each camera model, its size and licence, with a separate `Link` to the terms. A kit `Progress` shows the download. A danger `Callout` keeps Close and Try again visible while long errors scroll. The dialog stays open on an outside press. |
| Calendar | Kit buttons toggle the agenda from the date title, expand all-day events, open month dates and show overflow counts. Dates have full accessible labels and stay out of the Tab order. The shortcut sheet uses compact `ListRow` entries for keys and the legend. When the view switcher would cover the date or the arrows, all five views remain in the Calendars menu. Today, New and the compact form’s date and time use small Anomaly buttons. The agenda uses a `StatusPill` for Now. Compact spacing keeps the date visible beside the view switcher. Anomaly `Segmented` switches views. Kit supplies the navigation arrows and Calendars icon button. Left and Right move between views. Calendars stays pressed while its menu is open. A filled date circle and the now line mark today. The time pill replaces the hour label on the axis. Grid, cards, all-day band and month ours on `Look`'s Kit tokens. An hour is 76 points as it comes and one of five heights (52 to 112, prefs.json's `calendar_hour_h`, the GPUI app's field), and the grid opens on the working day: from the days' first meeting, or with now a third of the way down, never from a meeting's middle (`calendar::opening_hour`). A card is the GPUI app's `event_block` (`calendar/card.rs`, its rules for what fits written in the same letter widths): accepted or yours a block in its calendar's colour with that colour down its edge; an answer still owed the canvas inside a hairline with its mark (a ring, a question for tentative, a barred circle and a dashed line for declined) and the answer in words after its time where the line fits; what has ended a step back; a cancelled one struck through over no fill, and set aside altogether at the time of a meeting still on; Join on one that is on or starts within five minutes (the pre-join screen; outlined on one declined); the whole name, time and answer its tooltip (none in streamer mode); a time never cut short (the range, then its two times, then its start). Meetings at one time stand side by side with the warning's colour along their tops where a lane has 62 points, and stack in one block where it hasn't (`calendar/conflict.rs`: "3 meetings · 1–2:30", each a row with its own time). The now line crosses today's column alone, under the cards' words. Month (`calendar/month.rs`, the GPUI app's `render_month_grid`): the weeks the month has days in (five for most), a weekend with nothing on it 48 points wide, each day as many rows as its height has lines for (what doesn't fit counted beside the date), a dot in the warning's colour beside the date of a day whose meetings share a time (its tooltip says so); a row is its mark (as a card's answer), its name and its start at the row's end where the name leaves the room, faint once ended, an all-day event one bar across its days, the whole name, time and answer its tooltip. The mini month uses Kit arrows and full-cell ghost buttons. Clicking a date moves the current view and leaves the keyboard where it was. Agenda Join uses Anomaly. Grid Join and recurring search results use Kit buttons. A warning badge counts conflicts in a narrow toolbar. With room, a ghost button opens the agenda. Find in calendar uses a kit `TextInput`. Week narrows both weekend columns to 45% of a weekday when both days are empty. Dragging shows the original event and the changed times on the axis. The agenda lists a multi-day event once, on its first visible day. New event displays validation errors above the form, with a working close button. |
| Calendars menu, event menu | Both use kit `Menu`. The Calendars menu opens 12 pt below a press or under the button from the keyboard. Radio rows show each view’s shortcut. The calendar list scrolls separately, masks names and owners, and leaves focus on the toggled calendar. The default calendar stays checked and disabled. The final item opens Shortcuts and legend. In the event menu, the first press on Delete event or Cancel meeting arms the danger item and explains the effect. Anomaly `ConfirmState` accepts a second press within four seconds. Delete or Backspace on a focused event still asks in the notice. |
| Event sheet | `DescriptionList` aligns organizer, location and attendees. A `Collapsible` reveals the responses. Conflicting and canceled meetings use `ListRow`. A warning `Callout` groups conflicts. One surface for a meeting's details, as the GPUI app's (`calendar/event.rs`): a press on an event opens it beside its card (`sheet_place`, placed by rune's `El::anchored`: against the card's lane on the side of the days after it, before it where those haven't the room, level with the card's top and slid up only as far as the window's foot; the card ringed and the window a little dimmed), centred as a dialog where there is no card (the month, an all-day event, a find, a window too narrow). Ours on the dialog's surface (`chrome::overlay`, glass while it is on) with a firmer edge, 460 points wide, as tall as what it says up to the window. Its head: the name whole on the lines it needs (blurred in streamer mode), when ("Canceled · …", "Ended · …", "· Repeats"), Join and Close. Close has focus on open. Anomaly Join turns from `Ghost` to `Primary` fifteen minutes before the meeting and disappears for ended or canceled meetings. The same three Anomaly RSVP buttons stay grouped before, during and after a response. A Kit spinner replaces only the pressed label until Outlook responds. The status announces the pending action to screen readers. Attendees use a spinner while loading and offer retry on failure. A check marks a confirmed answer. A failed request restores the previous status and enables retry. The actions disappear when the meeting ends. Under them: a note that an answer on a repeating meeting is for this occurrence; what it conflicts with in the warning's tone and a canceled meeting at its time, each a way to that meeting; Organizer (with their face), Where, and Attendees as a line that sums up who else answered how (a few named, more counted) with their faces before it, unfolding to the list by answer in its own 220 points; the invitation in its own 340 points, with middle-click autoscroll (an `autoscroll::text_column` keeping drag selection); Anomaly Open chat and Kit `CopyButton` for the meeting link. A press beside it closes it, but for the second press of the double click that opened it; a press on another event closes it and opens nothing |
| New event | The full `chrome::Dialog` stays open on an outside press. Title, attendee and location use kit `TextInput`s. The description grows from five to twenty rows in a `TextArea`. The attendee field keeps focus while `suggestions::list` shows matches. Teams meeting and All day use the built-in clickable labels on Kit switches. The compact form, details and Scheduler share an Anomaly primary button that shows “Sending…” or “Saving…” while busy. Validation errors appear inline and clear as the fields change. The form blocks edits and dismissal until the request returns. The Scheduler uses buttons for navigation, date and times, with icon buttons for suggestion arrows. The free/busy grid and day preview use Kit tokens. |
| Event pickers | Kit buttons open a `DatePicker` for dates or a `Menu` for other choices, at the pointer on press or below the trigger from the keyboard. The Event/Series control keeps the kit’s segment styling. Series opens Repeat on press and Event selects on click. The start and end menus focus the current time in a 280 pt scrolling list. End times include durations. The `new-event-times` fixture (`--at 1` to let the form anchor to its slot) shows the compact form with a conflict `Callout` and the end-time menu. Where the slot covers another meeting, the form alone shows the proposed times. |
| Settings | Anomaly’s `SettingsShell` sits over the conversation in a centered dialog up to 1280 × 960 pt, with a full-width 56 pt header band (`header_full_width`) that pins Close in the top-right corner and aligns with the sidebar search box. Notices appear inside it. Files dropped on Settings leave the chat draft untouched. A backdrop click, Close or Escape returns to the chat. Escape clears a search or closes a nested dialog first. The sidebar starts at 240 pt, tracks the chat sidebar’s resize delta, groups `Agents` and `Apps` under `Workspace`, and pins `About` (with the app version) and the signed-in account footer (streamer-safe) at the bottom. Below 800 pt of dialog width the pages scroll horizontally. Below 640 pt of window width or 520 pt of height the dialog fills the window. Controls stay legible to the bottom edge. A `Callout` explains unsaved changes. General > Messages includes **Quick reactions** (`settings/reactions.rs`): a hover-bar-shaped dock of up to 8 pinned reactions (classic six by default) with live drag-and-drop spring reordering, click-to-replace via the emoji picker, hover-reveal remove badges, an inline `+` tile, and keyboard reorder/replace/remove. Public Fluent CDN emoji art caches separately under `<cache>/emoji/` (and opt-in `TEAMS_EMOJI_CACHE` for offline fixtures) so private avatars, message images and tenant custom emoji in `img/` stay isolated. |
| Settings search | Press / to focus search. `SettingsSearchState` tracks selection and flashes the destination row for 1.2 seconds. Arrows and Enter or a click reveal the control without activating it. Escape clears the query. An empty result offers Clear search. Search includes current shortcuts and aliases, with fuzzy matching when direct matches run out. Field contents stay out of the index. |
| Keybindings and Agents | Anomaly keycaps show saved and proposed bindings. Each modifier and the captured key lift independently on release. Shortcut conflicts appear directly in the row. An empty result offers Clear search. Enter or Save commits, Escape or Cancel discards. Agents uses `FactRow` and `CopyButton` for the MCP address, `StatusPill` for server state and `ConfirmButton` to remove a grant. Only a successful loopback bind exposes an address. A failed bind shows a copyable error. Press Remove twice within four seconds for the same client and link time. The feed address and masked token remain Kit text inputs. |
| Appearance and Calls | `SettingsDisclosure` expands the accent editor. `SettingsSelect` handles zoom, the automatic recording destination and enabled device choices. Audio choices keep their backend IDs even when names repeat. Microphone and speech model problems use `SettingsRow` status lines. Download progress stays indeterminate until the size is known. `Keep an object in view` sits in the Video card as a labelled `SettingsRow` explaining foreground preservation alongside its right-aligned button(s). The camera preview stops on page change, Close, pre-join or a call. |
| Text and sheet viewers | `chrome::Dialog` (the file's name and Close in its header), Anomaly buttons for browser actions and Download. Copy sits above the text. Sheet tabs use Anomaly `Segmented` and cells use the table tokens. The text viewer supports middle-click autoscroll and drag selection via `autoscroll::text_column`. |
| File cards | Files, uploads and videos share a `ListRow` header. It shows the file type or progress. Streamer mode masks filenames on cards, in viewer titles and in download notices. It also hides posters, recording paths and sensitive preview, playback and transcript errors, including the text copied from an error. Open documents and playing videos still show their contents. Enter on a shared file opens it. On a video it starts inline playback. Download is a separate action. A Kit `Skeleton` reserves space until a preview or an error arrives. Files without a link have no download action. A Kit ghost button behind each file preview and video poster shares the header action without adding a Tab stop. Clicking a failed video retries it. The player takes over during playback. Keep selectable code, Copy and scroll arrows outside the button because Kit hides its label content from accessibility. Rune looks for a click handler on ancestors of selectable text, so the code container forwards clicks to Open. Dragging still selects. |
| Files tab | The path's folders above the open one small `GhostMuted` kit `Button`s (the channel's name blurred in streamer mode, `Button::label_with`), the open one words; `ListRow` entries with size or item count and modification time in fixed columns. Listing failures use the same copyable `Callout` as meeting notes. |

## Keyboard

Window keys go through `shell::on_key`, so they work with focus on a button or nowhere. Overlays take keys first; each closes through its own close. Focus set from state lands a frame late: tests run a frame between the key that moves focus and typing.

| Key | Does | New with the kit look |
|---|---|---|
| typing | into the composer, or the filter when it has focus | |
| Enter, Shift+Enter (composer) | send; new line | |
| Up (empty composer) | edit our last message | |
| Ctrl+B, Ctrl+I, Ctrl+U, Ctrl+Shift+S (composer) | bold, italic, underline, strike | |
| Ctrl+Insert (Windows and Linux) | Copy selected text. | |
| Up, Down, Enter, Backspace (Forward dialog's To field) | walk the chats listed, pick the lit one (the keyboard then in the message; with none listed and someone picked, Enter goes there too), take the last pick back from the empty field | |
| Up, Down, Enter, Tab, Escape (mention list) | move, pick, close; the list takes no keyboard, the pointer over a row only lights it (Enter puts in the keyboard's row, as the GPUI app's), and a press off the list goes where it lands (no backdrop, as the GPUI app's) | |
| Ctrl+Shift+R (composer) | the selection in red (`==words==`), the official client's font colour | |
| Ctrl+Shift+9, Ctrl+Shift+. (composer) | the lines the selection touches (the caret's line) become a quote, or ordinary again where they all are one; one undo step; also the box's menu (Quote, Remove Quote) | |
| A press on Send, a composer tool, the reply bar's cancel, the toast's buttons, the hover bar, jump to latest, a code block's Copy, the thread's Follow or Close | does what it does; the composer keeps the keyboard and nothing joins the Tab order (`chrome::keeps_focus`, `tests/app/focus_composer.rs`) | guarded |
| Alt+Up, Alt+Down | the chat above or below | |
| Ctrl+E | focus the filter, reopening a folded sidebar on its spring | |
| Up, Down, Enter, Escape (filter) | walk matches, open one, clear then leave | |
| Ctrl+K, Ctrl+N | search palette; new chat | |
| Ctrl+1, Ctrl+2, Ctrl+4, Ctrl+, | Activity, chat, calendar, Settings | |
| ? (calendar) | the sheet of the calendar's keys and gestures and what a card's look means (`calendar/help.rs`, a `chrome::Dialog`; also the Calendars menu's "Shortcuts and legend"); while it is open the calendar's keys are its own, Escape closes it | |
| Alt held (a drag on the calendar's grid) | a carried or stretched event, and a window being drawn, step by five minutes in place of fifteen (`Tx::mods`) | |
| Ctrl+Shift+, Ctrl+Shift+. Ctrl+Shift+0 (calendar) | the hours a step shorter or taller, or back to the height they come with; the time at the grid's top stays there; kept in prefs.json as the GPUI app keeps it | |
| Ctrl+Shift+B | fold or unfold the sidebar (`is_sidebar_toggle`, from the composer too) | yes |
| Escape | one thing closes, in `escape.rs`'s order; with a thread's or a call's chat box typing, only that box's edit, reply or attachments (the GPUI app walks that pane's own chat, which opens no Files tab or thread) | |
| Space (no field focused) | play or pause the last video; never a call-bar or player button pressed by the pointer (`keeps_focus`, `labels_call`, `m14_video`); over the window, the video's dialog takes Space itself, its Close having the keyboard as it opens | guarded |
| Space (a settings switch or kit button focused) | flips or presses it | yes |
| Tab, Shift+Tab (suggested reaction) | move between the emoji and ×. Enter or Space activates the focused action. | yes |
| Tab, Shift+Tab | stay inside an open draft feedback row when focus is there. Otherwise walk the kit controls (the sidebar's toggle, filter, bell, New chat and Settings, the top bar's buttons, dialog fields and buttons, settings switches); the chat and nav rows, the composer's tools, the call bar and the agent approval card's buttons stay out of it | yes |
| Up, Down (a menu open) | the next or previous row, wrapping (rune's `menu` focus group, the kit's and ours alike); the keyboard is on the checked row as a menu opens, else its first, lit at once while the keyboard is in use, else once a key moves it (Down shows it where it is, Up from nothing lit goes to the last), as gpui-component's menus in the GPUI app (Up and Down, wrapping); a sidebar row's, presence, members, the message's, the calendar's and New event's menus, the picture's, the link's, Snooze and a field's; the message menu's faces come first, then its rows | yes (`menu_keys`) |
| Home, End, type-select (a menu open) | the first or last row; typing a row's first letters reaches it (rune's, which the GPUI app's menus have not) | yes |
| Enter, Space (a menu open) | choose the lit row, as a press does: the menu closes and the keyboard goes back where it was (into the field for a field's menu), or a choice that keeps it open (a calendar ticked, a New event switch flipped, Leave armed) leaves the keyboard on its row; nothing while no row is lit. On a member, shows their remove button, the next stop down | yes |
| Right, Enter, Space (on a row with a submenu: Move to section, Mute channel or team, Notification settings, the status, Work location) | brings the submenu out with the keyboard in it, on its checked row, else its first (a modal over the menu); Left puts it away, the keyboard back on its row; Escape or a press off it closes the whole menu, as gpui-component's submenus close with theirs | yes |
| Escape (a menu open) | closes it, the keyboard back where it was (the menu's backdrop is rune's modal) | |
| Left, Right, Up, Down (New event's month of days) | the day before or after, stopping at the first and last day shown (a `grid` focus group, one day a step, Up and Down too); Enter or Space picks it | yes |
| Tab (a call bar menu open) | reaches its rows (the bar's buttons are out of the Tab order), the Kit's focus ring on the row; then Up, Down, Enter and Space as in any menu. The pointer over a row lights it without taking the keyboard from the call's chat | yes |
| Left, Right (a segmented control focused: the org view's, the calendar's views, Appearance, Event/Series, sheet tabs) | the next segment, chosen as it is reached | yes |
| Up, Down (settings pages focused) | the next page, shown as it is reached (Anomaly `NavItem`) | yes |
| Ctrl+Shift+V (composer) | Paste the clipboard's words alone: no quote made of them (lines that came with `> ` lose it), no formatting from its HTML, no link over a selection. Ctrl+V does those. |
| Shift+F10, Menu key (chat, team, channel, message or inline image) | Open the focused item’s context menu. An image offers Copy image. Enter opens the image in the lightbox. |
| Enter or Space (group receipt) | Toggle Seen by. Escape closes the list. |
| Shift+F10, Menu key (composer, filter or palette field) | Open the field's menu at its lower left. Rune supplies the composer's spelling actions; the filter and palette use TextInput's secondary-press hook. |
| Enter or Ctrl+Enter in the event title | Enter saves the quick form. Ctrl+Enter (⌘Enter on Mac) saves the full dialog. | |
| Escape (New event) | Close an open picker, then the form. While saving, the form stays open. |
| Enter (attendee field) | invites the first suggestion; the list never takes the keyboard (`suggestions::list`) | |
| Tab to Review, Enter | Move focus to Deny. Tab reaches Allow after the delay. Space activates the focused choice and Escape denies while reviewing. | yes |
| Ctrl+Shift+M, Ctrl+Shift+O, Ctrl+Shift+H (in a call) | mute, camera, hang up; shown in the Mute, camera and Leave tooltips ("Mute  Ctrl+Shift+M"); the bar's buttons are out of the Tab order, so these are its keyboard | tooltips (`labels_call`) |
| Escape (a call bar menu open, no layer or palette over it) | closes the menu (`call_key`), the call going on | yes (`labels_call`) |
| Typing, Enter, Shift+Enter (call notes) | When editing is allowed, `TextArea::return_inserts_newline(true)` lets both Enter and Shift+Enter break a paragraph and continue a list. | |
| Escape, Tab (call notes) | The field’s key handler passes Escape to the window without losing focus. Tab moves to the next control. | Escape |
| Tab, Space, Enter (pre-join) | Tab moves through switches and pickers. Space opens a picker. Type to find a choice. Enter selects and Escape dismisses. With no list or other layer open, a fresh Enter joins and Escape cancels. Holding Enter after selecting a device cannot join. | switches and pickers |

## Motion

Rules (deadbolt's): what the hand does at speed is instant; motion only where something moves; no hover fades on rows and buttons; the pointing hand over whatever a press works (ours, not deadbolt's, since 2026-12-09: Augie missed the GPUI app's hand; `Cx::press_cursor` in `view::window_appearance`), the arrow over what takes a press only for itself or to close what is open (`.cursor(Cursor::Default)` beside that `on_press`; `tests/app/cursors.rs` checks both and has a survey to read after adding such a surface); overlays use the kit's motion; under reduced motion rune keeps only fades.

| Change | Who causes it | Motion |
|---|---|---|
| Open a chat, switch view (nav rows, the bell, shortcuts) or settings page, filter, open a run of reactions in the feed | user | instant (`motion_shell`) |
| Calendar step (arrows, Today), view | user | The view changes immediately. Anomaly animates the selected segment. |
| Theme or appearance change | user | instant, the whole window in one frame |
| A chat moves to the top on a new message | agent | slides from where it was drawn (rune 9802277, since the 8ea2c07 bump) |
| Sidebar fold (toggle, Ctrl+Shift+B, Ctrl+E) | user | `SplitView`'s pane on the kit's disclosure spring at the saved Panel animation duration, 200 ms by default. A drag follows the pointer. |
| Thread panel opens | user | the kit's disclosure spring, as the sidebar's pane |
| Call side panel opens, closes, resizes | user | the call shell's inspector on the kit's disclosure spring; a drag follows the pointer |
| Menus (row, channel, team, snooze, presence, members, field, message, link, picture; the calendar's and New event's, `menus::kit_menu` and `calendar::menu_layer`; the call bar's) | user | the kit's: whole on the next frame, fading out over 0.25 s when dismissed (Escape, a press off it) and, as a kit `MenuItem` leaves to its handler, after a choice; a sidebar row's menu takes it at once with its choice's change (`Tx::instant`) |
| Raised popovers (emoji and GIF pickers, who reacted, Seen by, the person's card, the reactions over the call bar, all on `reactions::popup::surface`) | user, pointer | `chrome::raised_in` (`reactions::popup::raised_at`, `popup::entrance` for one placed in its row): fade and 0.96 scale from the anchor on `k.motion.overlay`; the hover lists none in their instant window |
| Rename, new section, add member and Add theme | user | Anomaly’s scrim fades as the sheet rises and scales into place. Reduce Motion leaves the fade. |
| Other dialogs and event sheets | user | The Kit overlay spring fades the scrim and panel in place. |
| Pre-join, recap | user | the ground and panel fade on `k.motion.overlay`, as `chrome::Dialog`'s |
| Lightbox | user | fades in on `k.motion.overlay`, no rise; goes at once |
| Palette | user | at once, as deadbolt's ⌘K |
| Notice | app, agent | `chrome::notice_pill`: rises 12 pt with a fade, and leaves the way it came, by its close or when its time is up |
| Composer toast | app | rises 12 pt with a fade, its row carrying the pill's rise (a child mounted with its parent rides it in) |
| Incoming call card | agent | comes down 12 pt from the top with a fade on `k.motion.overlay`, leaves the same way |
| A call reaction sent | user | rises 12 pt with a fade (`chrome::rise`) over the stage's corner, gone after three seconds |
| Jump to latest | scroll | fades in on `k.motion.overlay` and disappears on reaching the bottom, without an exit animation |
| Scrollbars | user | Rune-kit `ScrollBar` follows the system overlay preference. The thumb widens on hover. Clicking the track centres it at the pointer and starts a drag. Grabbing it stops a wheel glide. The transcript date appears while scrolling and fades with the overlay after 750 ms. |
| Wheel notch, trackpad swipe on a list | user | the GPUI app's (`smooth.rs`, `fling.rs`, after Chromium's; `p2_scroll_feel`): a notch glides 120 pt on a 200 ms ease-in-out curve (shorter for larger deltas). A native notch starts at least one 60 Hz step into the curve so the first frame moves visibly. A notch mid-glide keeps its speed when retargeting, a swipe moves 1:1 and, off macOS, coasts on Chromium's fling once the fingers lift, a quick second swipe boosting it; any other hand on the list stops either and wins, as the GPUI app's `SmoothScroll` gives way to a move it didn't make: its thumb, Page Up, Page Down, Home and End, jump to latest, a send, a jump to a message, another chat opened, a reveal (Alt+Up and Alt+Down, the palette's arrows), middle-click autoscroll (rune applies the glide's step, asked by the poll before the frame's handlers, after a reveal or a move to the end, so those go as offsets after it or a frame later: `scrollbar.rs`, `p6_scroll_hands`); a trackpad's finger frames are timed as they arrived (`Tx::input_time`), two handed over in one frame keeping their own times for the fling's speed. The lists the GPUI app's `SmoothScroll` drives (the transcripts, sidebar, Activity, Settings, the calendar's grid, an event's body and tracking, New event's day, the viewers, the emoji and GIF pickers) and the ones with no bar watched as `Surface::Plain`, the wheel over a code block's sideways scroll gliding its list; the mention and attendee suggestions, New event's scheduler grid, the call's device menu and the composer's box step, as the GPUI app's do (none has a `SmoothScroll`; the GPUI app's suggestion lists don't scroll) |
| Jump flash | user | lit at once, fades linearly over 1.6 s (`Transition::none`) |
| A reaction's count | user, agent | its digits roll (RollingText, keyed by pane, message and reaction) |
| Send to Sending… (New event) | user | the label rolls (`Button::rolling`) |
| Settings switch, New event switches | user | the kit switch's knob on `k.motion.control`; the setting applies at once |
| Call bar toggles (mute, camera, share) | user | the glyph and fill change in place, at once |
| Spinner | Kit | `Loader` turns normally. Under reduced motion the arc pauses and Rune cycles opacity from 35% to 100% and back over 1.4 seconds. |

## Appearance settings

Message text size sets reading and composing text from 12 to 22 points, including message code blocks, quotes and suggested drafts. It leaves interface zoom independent.

System previews the light and dark selections side by side. Both choices have checkmarks. Only the one on screen has an accent ring and an “in use” label. Choose light and dark palettes independently, import VS Code themes, or apply a custom accent to both appearances. Rune-kit provides the color picker. Teams adjusts the accent for contrast on each palette. Layout has interface zoom from 80% to 150%, three message spacing choices, message bubbles, and the team rail preference. Interface and Typography have glass, opacity, contrast, and separate UI and monospace fonts. Motion has a 0–500 ms panel duration, an app-level reduce-motion switch that also respects the system preference, and a separate switch for animated emoji and GIFs. Both windows use Rune's native zoom. Appearance preferences are local to the app.

Each palette has separate light and dark Kit ghost buttons with radio semantics. Use the arrow keys to move between swatches and Enter or Space to select one. Anomaly status pills display slider values with tabular digits. Camera background status uses a Kit badge.

The chat, channel and team context menus use Rune-kit `Menu` and its controlled submenus. Right, Enter and Space move into a submenu. Left or Escape returns to the parent row. An outside click dismisses the entire menu. Kit draws the glass fill, blur and inner border on menus and submenus.

The message toolbar, pinned date, link address and jump button use the chosen glass opacity with a 3 pt blur cap. The full panel blur made these short controls look opaque. Mention, emoji and attendee suggestions use the normal picker glass. With glass off, the Kit surfaces stay opaque.

## Custom controls to revisit

Read each view and its shared helpers alongside the pinned Kit and Anomaly sources.
Anomaly `Button` accepts a label and a leading icon in two sizes. Keep Kit for
custom children such as thumbnails, masked titles, faces or keycaps, for
pressed or expanded state, and for dense calendar cells below Anomaly’s
small size. Use `IconButton` for icon-only controls and `CopyButton` for
clipboard confirmation. Accept, Decline and Leave keep their call colours.

Anomaly’s settings search popup caps results at seven. Keep its state
and ranker with our scrollable list of settings and current bindings.
The main palette also needs directory and message results, group selection
and call actions. Keep the typed action model and its focus handling.
Use Kit switches inside Anomaly rows so the entire row remains clickable.
Keep Kit's disabled selects and searchable font choices. The pre-join picker has no disabled trigger or device refresh callback for Settings. Group the RSVP buttons visually while keeping each action explicit. Arrow navigation in a Segmented control would send a response. Anomaly’s
shortcut recorder uses physical keys. Teams follows the logical layout.
Check how controls compose, including nested actions, and exercise the
result with pointer and keyboard input in the headless runtime.

At `fd70f13`, stash actions use kit buttons with `keeps_focus`. The composer still handles navigation, restore and deletion. The sidebar footer’s profile button holds the avatar, presence and masked identity. Activity, agenda, calendar search, chat members and call participants use `ListRow`. Names in the rosters use `title_with` for streamer mode. Call rows announce microphone state. Kit `Divider` separates sections and panes. Grid lines, connectors and scroll shadows belong to the content. Keep the following behaviors when updating Rune.

- Give a single-line `ListRow::title_with` label the full width. Growing it vertically can collapse the text column and place the label below its icon. The sweep checks for collapsed titles.
- Align the Activity avatar and unread dot with the first line as a preview wraps or reactions expand.
- Keep Join independent of opening the agenda row. Preserve the conflict stripe and response.
- Keep focus in the calendar search field. Enter opens the selected result and the series control expands recurrences independently.
- Keep the full out-of-office reply clickable and keyboard accessible. A kit `Card` with a custom trigger accommodates multiline text. `Collapsible` fixes its trigger height.

The kit recorder captures physical keys. The app uses logical keys so a shortcut follows the user’s layout. `SortableHitPolicy::EdgeBand` sets insertion thresholds for the list. A chat can land anywhere on a section header, while moving a section requires a before or after target on the same header.

Other custom targets are content. Event and scheduling grids, the theme gallery and picker layouts follow their content. The palette keeps its listbox options. Forwarding uses the kit’s embedded `PopupList` with keyboard selection in the search field. The gaps below cover shared infrastructure, menus, the virtual sidebar, the editor and input handling.

### Interaction checks for the December 14 changes

- Appearance offers a 24-hour clock. The default is 12 hours. Display
  formatting leaves saved message times and cache comparisons intact.
  Calendar help separates alternative shortcuts with “or” and uses
  platform modifier order. Calendar search shows an Anomaly empty state
  when neither a date nor a meeting matches.
- Recording rows and cards share compact status pills. Hover or open a
  recording for the full progress or failure. Streamer mode hides media
  titles, forwarding errors, feed settings, feed names and edit reasons.
  It removes chat names from draft update notices and hides sensitive
  errors in messages, files, meeting notes, recaps and setup dialogs.
  Composer and window notices hide file and feed names, meeting titles,
  member names and service responses. Switching modes updates both the
  notice and its copy action. Retry remains available after a failed
  send, and moving a meeting still offers Undo.
- Draft feed errors appear on the status row with a copy action. An
  invalid address shows a field error and keeps Save disabled.
  Forwarding errors use the same copy feedback. The theme search uses
  an empty state when Open VSX finds no matching extensions.
- Keep chat and message menus on Rune’s secondary press route so pointer
  and keyboard activation share the same actions. The focusable bubble
  stays unkeyed to preserve selection paths across text and pictures.
  Group receipts keep their hover delay and dismiss on Escape or focus loss.
- Search highlights custom settings like the theme gallery and camera
  background as well as ordinary rows. Confirm removal of an imported
  theme with a second press. Missing fonts keep their saved names.
  Camera choices resolve against the list shown when the picker opened.
  Save an ID alongside the name only to distinguish duplicate cameras.
- Anomaly copy buttons confirm error copies in file, notes, recording
  and recap views. The video player uses a dark Kit button over the
  picture and the event sheet keeps its link glyph. Both use Kit copy
  state for confirmation.
- Keep cached profiles visible during refresh. A failed lookup without
  cached content offers Try again. Service errors stay out of the card,
  organization view and accessibility labels. Copy email and phone use
  the original values even when streamer mode masks them on screen.
- Check `new-event`, `new-event-scheduler` and `recap` at 432, 640 and
  1100 pt. The day preview moves below the form when space is tight.
  The scheduler wraps its controls and keeps the grid scrollable.
  Month and all-day event buttons announce the masked subject. Attendee
  removal controls name the person and respect streamer mode.
  Recap stacks the video above the transcript in narrow windows.

## Rune gaps

Each stand-in names what rune-kit lacks and the upstream ask. At every bump this list is reread, and a stand-in the kit now covers is swapped for the kit component in its own commit. rune and rune-kit are not patched here (vendor or fork is the user's call). G numbers are kit-plan.md §9's.

OpenCode's desktop composer uses Rune's `text_input` with a dedicated scroller, native pills, spellcheck, and paste hooks. It extends Rune's field menu and renders the Linux popup inside its window. [Composer](https://github.com/anomalyco/opencode-rune/blob/44570fa0f40dd85e87cf4df141398c3d38a58bae/crates/session-view/src/composer/mod.rs#L654) · [Field menu](https://github.com/anomalyco/opencode-rune/blob/44570fa0f40dd85e87cf4df141398c3d38a58bae/crates/session-view/src/composer/field_menu.rs) · [Linux popup](https://github.com/anomalyco/opencode-rune/blob/44570fa0f40dd85e87cf4df141398c3d38a58bae/apps/desktop/src/shell/menus/popup/mod.rs#L22)

Hex uses `TextArea` for mode prompts and dictation practice. Deadbolt uses it for editing notes and secrets. Hokum builds its overdrive slider with Rune primitives, and Graft uses Rune-kit's syntax highlighting in its diff view. Teams uses kit `TextInput` for calendar search, forwarding destinations, draft feedback, and feed settings. [Hex](https://github.com/anomalyco/hex/blob/1a2f38f0656fe4424e79bc0462e1b1e9d07a3e64/src/rune_ui/modes.rs#L1351) · [Deadbolt](https://github.com/anomalyco/deadbolt/blob/732525ceb2907e48ff2df6492842ab06c68934fd/crates/app/src/edit/view.rs#L390) · [Hokum](https://github.com/anomalyco/hokum/blob/e2e31b146792da21b9c6c691703433a6d2d72bbe/src/sound/ui/slider.rs) · [Graft](https://github.com/anomalyco/graft/blob/b4514343d61c1306d5278b4e62f929b6dcb92668/apps/desktop/src/diff_view.rs#L1447)

| Stand-in | What rune-kit lacks | Upstream ask |
|---|---|---|
| Kit menus over our backdrop (`menus::kit_menu`) | `Menu::build_overlay` builds the panel. The app supplies the modal scope and outside press handling. The styled menu accepts a point or its own trigger. The kit’s `popover::anchored` attaches that same menu to an existing element. | An external anchor on `Menu` |
| Presence, members and calendar surfaces | Presence combines a status field and independently highlighted actions. Members and Calendars embed bounded lists in kit menus for nested Remove buttons and blurred identities. A checked `MenuItem` uses `menuitemcheckbox` and takes initial focus. View choices need `menuitemradio` and must leave focus on the first checked editable calendar. | Independently configurable checked roles and initial focus |
| Sign out in the presence menu | The status field and its highlight handling still share a custom panel. Delete message and Delete event use `MenuItem::danger`. | None |
| Call device and preview menus | Kit `ListRow` supports hover while the chat field keeps focus. A `MenuItem` loses its highlight when a field has focus. The menu stays nonmodal so the call bar remains usable. | Independent hover on menu items |
| `chrome::Dialog` | Anomaly `ModalSheet` handles focus, dismissal and the scrim. The wide panels have independent scroll regions and can have masked titles. | Keep custom panel content to avoid nested scrollers |
| Pre-join screen | The meeting window needs its own canvas behind the panel. | A custom background on the kit dialog |
| `chrome::raised_in` and reaction surfaces | Kit popovers now support external anchors, points and width bounds. We still use the raised surface directly for shared hover handling and custom entrances. | Public entrance and hover hooks |
| `reactions::popup::picker_backdrop` (the pickers) | No popover backdrop that closes on the press itself for an overlay of ours | Comes with the asks above |
| `chrome::notice_pill` | Kit toasts support custom bodies and timers. Our notices share the app's undo and copy actions, dismissal rules and position relative to the composer. | Composer-relative placement |
| The call bar's chevrons: kit ghost `IconButton`s narrowed to 22 pt | No split button | A split button (a primary press and a menu chevron) |
| `chrome::keeps_focus` | Button and IconButton focus on a pointer press; `preserve_focus_on_press` covers only unfocusable targets | A builder option for buttons that never take focus |
| Mention, emoji and attendee suggestions | Replies and posts use the team roster for standard channels and the channel roster for private and shared channels. Member IDs stay eligible while profiles load. Kit `PopupList::build_list` handles rows and scrolling. Omitting `on_active` keeps hover independent of keyboard selection. A hidden pointer target commits on press while `on_choose` handles accessibility activation. | Pointer-down selection on `PopupItem` |
| Glass (`chrome::floating`, `overlay`, the scrims' blur, the composer's frame while glass is on) | No glass token in the Kit | None: glass is ours by the user's decision |
| Settings theme gallery | Kit radio buttons render miniature conversations for System, Light and Dark and the individual palettes. Anomaly’s segmented control has no custom preview slot. | Custom content in segments |
| `scrollbar::framed`, `autoscroll.rs` | Rune-kit `fd70f13` handles thumb drags with `ScrollBarStyle::from_kit(k).thumb_only()`. A full track pages on Linux, and the overlay passes presses through during reveal. The native app has no per-bar jump setting. A target behind the thumb uses the kit’s `headless::scroll_bar` geometry to jump and drag immediately. The date pulse and `ScrollBarStyle::hold` use the same 750 ms. The kit keeps opacity private. Rune disables middle-click autoscroll on macOS, so the viewport still handles it consistently across desktops. | Per-bar jump and drag, shared overlay visibility and cross-platform autoscroll |
| Wheel and trackpad motion (`smooth.rs`, `fling.rs`) | Rune’s `CubicBezier` evaluates wheel and swipe progress and the slope used when retargeting. A notch glides 120 pt in 200 ms. The app converts raw ticks because the platform point delta can vary with system settings. In a headless trial of native wheel routing, the queued Linux notch took an extra frame to start. macOS supplies momentum. Other platforms use the Chromium curve, including repeated swipes, delayed frames and a three-window travel cap. Upstream `f70fed9` adds constant braking with `Tx::fling_with`. At 5,000 pt/s in an 800 pt window the app targets 2,400 pt over 2 s. Matching that distance at the same speed with constant braking stops after 0.96 s. The runtime also caps velocity at 8,000 pt/s. | Configurable coast curve and swipe boosting |
| Spreadsheet viewer | Tested kit `Table` at `fd70f13` with wide scrolling, virtual columns and a frozen row-number column. Shift and horizontal scrolling worked. Native notches glided, but one tick with a 40 pt delta moved only 40 pt instead of 120 pt. Attaching `scrollbar::watch` to the root missed the private viewport’s offsets and intercepted sideways movement. Keep the virtual sheet and shared glide. | A viewport customization hook for the wheel, scroll offsets and middle click |
| The calendar sidebar's mini month | `DatePicker` supports range selection but controls its own header and cell widths. The mini month uses Kit buttons in a grid that highlights the current view's range while a single click navigates to a day. Its cells resize with the sidebar. | A resizable calendar grid with an independent visible range |
| Composer `text_input` in our box | The composer places emoji and mention artwork beside its editor using measured text positions and shared scrolling. The native field handles spellcheck and pill editing. | A rich editor that can host the existing artwork and shared scrolling |
| Emoji pictures in the composer (`composer::art`) | `pill_inline_image` replaces an atomic `Mark::Pill`. Ordinary emoji use the font’s glyph advances and stay editable during IME composition. The font glyph stays visible until both artwork and layout are ready, including in the offline demo. A keyed highlight anchors their artwork while the field handles wrapping, selection and the caret. | Inline images on plain text ranges in editable fields |
| Virtual sidebar and drag targets | `ListRow` handles teams, channels, drafts and followed threads. Keep whole-slot chat and section drag targets. `Sidebar::virtual_rows` hides `virtual_rows_version` and `on_visible_rows` (G9). | Versioning and visibility hooks on virtual rows |
| `sidebar_drag.rs` | `SortableList::virtual_rows` supports variable heights. With `allow_drop_onto(true)` on a 32 pt header, the centre accepted a drop but 13 pt above or below it targeted an insertion gap. Teams uses the whole header to file a chat at the top or remove it from sections via Recent. Section moves and chat insertion edges depend on the source and target rows. | Whole-row drop targets and matching indicators |
| `keymap::record` | `ShortcutRecorder` recorded logical Ctrl+Z on physical Y as Ctrl+Y in a headless test. Teams dispatch and the bindings shared with GPUI use the logical key. Keep the existing conflict check and explicit Save step. | Logical key capture |
| The sidebar's width saved from the poll once it differs and `is_resizing()` is false (`Teams::sidebar_poll`, which asks for a wake while a drag is on, the settings page's edge's `Shell::edge_drag` too, over once the page is gone); the settings page's edge a strip of ours (`view::resize_handle`) beside the page drawn over the window, not `SplitView`'s grip; the call side panel's on the poll after a drag (`Teams::sync_call_pane`) | Kit’s width callbacks run during a drag. Releasing the grip without another width change sends no callback. Save once after release, including changes made from Settings. | A resize-end callback |
| Event and Series in `details::kind_control` | Series opens the repeat picker on pointer down. The other segmented controls select on release. | Per-segment pointer-down actions |
| New event's time rows | Kit `Menu` hosts the time list through `custom`. The app keeps the bounded viewport, tabular times, selection and scroll handling. | Scrollable group of `MenuItem`s with a configurable viewport |
| Linux frame | Rune at fac59e4 supports minimization for resizable borderless windows, the compositor’s maximized and tiled state, and native window resize regions. The main and meeting windows use these APIs with GPUI-style caption controls and a 10 pt outer frame on untiled edges. Headless renders show the controls without the surrounding desktop frame. |
| Mention and attachment chips (`composer::chips`) | `pill_image` can draw the face. The field still needs our outline, wrapped label and streamer-mode blur. Keep the native pill for navigation and deletion, with the artwork aligned to its text highlights. | A styled pill with an outline and a label element |
| Right-click menus open on the release (a message's, a sidebar row's, a channel's, an event's, a picture's, a field's) and a right press off an open menu closes it on the release, where the GPUI app's open and close as the button goes down; none stands in | rune hears a secondary press only on its release (`runtime/input/secondary.rs` 27-56); `pointer_buttons` never routes it to `on_press` or `on_drag` (`runtime/input/gesture.rs` 172-176, `PointerButton::bit` none), and the window gives it no app hook (`window/events.rs` 516-520). `p5_input_rune_gaps` pins each way round | An `on_secondary_press_down`, or the secondary button in `pointer_buttons` |
| `transcript::stand_in`: the transcript's `on_selection_change` keeps which pictures, lone emoji and recording cards its selection reaches (their stand-in texts' keys), and while it is dragged the piece under the pointer (`Tx::element_at_in` on each pointer move), so a drag ending anywhere inside a piece reaches it as the GPUI app's `reaches` does (rune ends a drag between text bands at the band above or below, `runtime/selection/selectable.rs` 556-583); each lit piece draws the selection's colour over its whole box, its own text's band put out, and the copy takes the placeholder of one reached by the drag's end | A selection tints only selected glyphs, a band in a picture's middle | A selection highlight for a non-text element |
| `quit`: `App::on_quit` stops every video pump (joined) and player and lets the state's surfaces go, and after the event loop the process waits (1 s at most) until every frame drawn for them is done on the GPU (`NativeSurface::counts`), then 30 ms more whenever a video surface existed | The video completion thread is detached and polls the device until the queue is empty (`native_surface/pipeline.rs` 101-117), and the process ending meanwhile has crashed in the NVIDIA driver | Join that thread (or close its channel and wait) before the device goes |

Retired after the 07c369b bump, rune's own now:

- build.rs's SVG flattening (what an element inherits written onto it, polylines and polygons as paths, translations summed, any other transform refused): rune's icon reader draws groups, inheritance, transforms, polylines and polygons (196832d). build.rs keeps the viewBox apart, writes the attributes rune reads in double quotes, every paint as `currentColor` and the `<svg>` as a group filling in `currentColor` where it sets no fill (SVG's black, which rune leaves to an element without a stroke); every icon's coverage at 16, 24 and 32 px is the same before and after.
- `TextInput`'s focus ring as a gap (G21, can't be quietened): since 1ad9cf6 the kit draws OpenCode's, one point inside the box with no sheen, which on the retire stills reads quiet in every theme (the rename field, New event's, the presence status), so nothing stands in for it.
- The field menu's own Cut, Copy, Paste and Select All (the selection copied and taken out by hand, the clipboard read and put in the field's text, the selection set): a row gives its field the keyboard and sends it the row's key (`Tx::send_key`, f73f72c), so the field does what its own Ctrl+X, Ctrl+C, Ctrl+V and Ctrl+A do (a paste into the filter drops its line breaks, the composer's takes pictures and files) and keeps the keyboard after (`p1_gaps`). rune's fields take a sent Ctrl+X, Ctrl+C and Ctrl+A themselves but leave a sent Ctrl+V alone (a typed one goes to the clipboard read before any handler), so the field's key hook asks for the paste (`menus::field::sent_paste`, `Tx::request_paste`, with the field focused by then). Paste is dimmed while the clipboard holds nothing, as gpui-component's: the menu reads the clipboard as it opens (`Tx::read_clipboard`, which pastes nothing) and dims Paste when the answer is empty, lit until then (`p5_input`).
- Streamer mode masks the event title, attendee names and addresses, calendar names and owners, mentions, file and folder names, and staged attachment names. Pass masked text to Kit labels and descriptions even when a custom label draws a blurred name. Check accessibility output too (`p5_input`, `p6_input`).
- Streamer mode hides message snippets in the sidebar, Waiting on you, Activity, search, reply and deletion prompts, and desktop notifications. Open messages stay readable. Prose and copies mask known full names and first names of senders and quoted authors in the chat. This is a case-sensitive word match. Code, link destinations and unknown names can still identify people. Avatars and camera background thumbnails use cached blurred pixels even on renderers that skip layer blur. If a thumbnail is unavailable, show scrambled initials or a generic background label. Toggle the setting both ways to check existing rows and accessible names (`m4b_streamer`).

Rune now handles inline images in messages, native file drops and draining video surfaces on quit. See the composer rows above for editable text.

## tear

`scripts/tear.sh` runs the window under [tear](https://github.com/anomalyco/tear) on the build machine. tear picks a sequence of actions from a seed, sends each to a host, checks the test's rules after every step, shrinks a failing sequence and prints a replay token. Run `scripts/tear.sh --test NAME --replay TOKEN` to reproduce a failure. The script forwards `--runs N`, `--seed N` and `--time 10m` and returns tear's exit code (0 for success, 1 for a failure).

The host is `examples/tear.rs`, built with `cargo build --example tear`. It wraps one headless `Runtime<Teams>` on a thread of its own, since tear wants an app it can send between threads. A panic ends that thread and becomes the failure `assert:no-panic` with the panic's words and place. `tear-host` is a dev-dependency pinned to a revision, and the script installs the `tear` command at the same revision into the build cache's volume.

The following negative controls intentionally fail. Replay with the same `--bug-name`, then replace that flag and its value with `--fixed` to check the same sequence without the fault.

| Test | What it checks | Fault to inject with `--bug-name` |
|---|---|---|
| `draft-box` | Insert a five-picture draft, lose and restore staged files, move the caret, paste and resize. The editor stays in its pane and picture tokens have files or a pending recovery. | `clip-box` or `drop-picture` |
| `reaction-bar` | Hover short and long messages in both layouts across resizes. The first toolbar frame must line up with the settled one. All three faces stay visible as recents and pictures arrive in either order. | None |
| `gif-search` | Replace trending results with a search over the same visible rows. The new GIFs need their own previews. | `skip-previews` |
| `video` | Seek, pause, resume, resize and hold for 2×. Releasing or cancelling a hold keeps the playback state and position intact. | None |
| `draft-feed` | A real HTTP client polls tear's loopback service. Tab inserts a draft. New lists update the editor. Unchanged, invalid, unauthorized and failed responses preserve the last accepted list and validator. | `forget-etag` |

At Rune `fac59e4`, `draft-box` found the December 11 panic in all eleven seeds that ran. It reproduced at 720×562 and 560×547 as well as 640 pt wide. Losing staged pictures was sufficient. Receiving their replacements was optional. The action models the restart transition in memory. The separate `picture_draft_survives_process_restart` test quits before the next save tick, drains the disk writer and restores the draft in a second process with a private profile.

## Switching chats and quitting

Keep the sidebar at the top when a new draft arrives there. Rune’s
`scroll_anchor_off_top` keeps the same row in view once you scroll down.

Click the picture or press Space to play or pause. The center icon
briefly confirms the action and stays hidden on hover. Hold a playing
picture for half a second for 2× playback. Rune's long press gesture
restores the selected speed on release or cancellation without toggling
playback. In the expanded player, full screen and local recordings, the
Playback speed menu beside volume offers 0.5× through 2× in steps of 0.25×.
Each video starts at 1× and keeps its choice through pauses and seeks.
Audio crossfades matching windows to preserve pitch. A dark Anomaly card surface centers “2×” and Rune’s double
chevron near the top of the picture. A status pill lacks an icon slot and
its translucent wash alone cannot keep text legible over bright frames. The timeline
and volume show a pointing hand.
In the expanded player, Open in browser, Download and Full screen sit
beside the playback controls. At narrow widths the timeline gets its own
row. Escape leaves full screen first, then closes the dialog. The player
keeps its decoder and position throughout. After opening or seeking,
the file player buffers sound and reordered frames before starting its clock.
A seek starts decoding at the preceding keyframe and shows the requested
frame even when paused.

Opening a reply in Activity shows its post and highlights the reply in the
thread. An unread channel with one notification target opens it directly.
With several unread threads, the channel overview keeps the choice visible.
If the feed omits the parent, the client checks the replies when the posts
arrive. Opening the channel alone leaves hidden replies unread in Activity.

If a connection breaks while loading the chat list or a message page, the
client retries that GET once with the same cursor. A second interruption
leaves the cached content visible and the usual polling schedule in place.
The notice explains that messages may be stale without showing the request
URL. This retry never applies to sends.

In a chat, activate a quoted reply by click or keyboard to go to its original. The quote keeps its wrapping, selectable content and variable height, which a styled button cannot host. Only a reply with a message ID is interactive.

Jumps to messages outside the loaded chat fetch a page around the exact ID. Ordinary paging remains a bounded fallback. The transcript keeps the newest messages and marks skipped history with **Load messages in between** (`history-gap` scene). Only the contiguous recent portion goes into the disk cache. Switching chats or scrolling cancels a pending jump, except that a draft still needs to resolve its reply target before insertion.

Switching back to the previous direct chat can reuse a single settled page of at most 50 messages while the client requests fresh history. An update invalidates that page. Pending messages, failed requests and older pages stay out of this cache. The disk cache still follows the session's write policy.

Normal quit queues drafts changed since the last three-second save before draining the writer. Read-only sessions leave the profile alone. Unconfirmed sends and failed retries go back to their conversations at quit. Messages that include files or would displace newer text go to the stash. Recovering an upload can temporarily exceed the twenty-entry limit so no saved file is evicted. Restore or remove the extra items before stashing another message. Stashed messages retain files and mentions but lose their reply target. Nothing is resent automatically.

## Offline inspection and service tests

The headless app uses Rune’s desktop motion rules. User input animates changes.
An unprompted update lands immediately unless it requests motion with
`tx.animated()`. Message highlights, timed notice and toast exits, and profile
card timers request motion explicitly. Use `wheel_event` for scrolling tests
so input passes through the app’s wheel handler.

On Linux the main window checks for the XWAYLAND extension when Rune
uses X11. Under Xwayland the compositor already schedules presentation.
The main window uses Rune's automatic renderer with unqueued presentation.
Rune schedules the next glide or fling through `Tx::wake_after(Duration::ZERO)`.
A second app deadline can discard an early refresh and stall the list for
two display intervals. The first notch still moves on the input frame.
When the wheel reverses near either end, the old velocity can carry the
list into the edge. Resume from rest there and reach the new target on
the original deadline. A notch aimed into the edge still stops there.
In transcripts, move a visible row by the requested distance. Rune can
measure new rows or prepend history in that frame. Carry the resulting
offset change into the glide so the return trip reaches the same message.
The Linux wrapper applies `build/rune/relative.patch` and sets
`TEAMS_RUNE_RELATIVE_ANCHORS` at compile time. Relative steps then keep
Rune's measured row adjustment when it reapplies a jump. Other builds
read the visible message key and place that row explicitly.

The Linux build applies `build/rune/x11-pace.patch` to the private Rune
sources. On an unqueued surface it schedules animation redraws on the
same monitor clock as poll wakes. Input can still interrupt that wait.
For this X11 path, keep ordinary partial redraws but skip the search for
a strip of the previous frame that can be copied to a new scroll offset.
With floating controls over the transcript, Rune spent time on that
search and still painted the whole frame.
Direct X11, Wayland and the separate meeting window keep default vsync.
On Xwayland the meeting window also opens with `CpuFirst::Auto`, so Rune
can share the chat window's GPU device. Starting that window on the CPU
and switching on the first native video frame created another Vulkan
device and delayed the first picture. On a GPU-backed stage, Rune draws
the native video surface. Direct X11 and Wayland keep the CPU-first
meeting window and its single-camera VA-API path.

On Xwayland the meeting window opts into retaining the previous frame. The
Linux build extends Rune's `retain_large_damage` option to discrete GPUs
in `build/rune/linux-render.patch`. Rune can redraw the camera tile
without repainting the entire meeting window. Its normal fallback to
whole frames still applies. The same patch grows small Vulkan device
pools gradually (256 to 512 KiB before 1 MiB and 4 MiB slabs), starts
host-visible staging at 1 MiB, and keeps empty Windfoil outline textures
at 1 × 1 until outlines are uploaded.

For an opaque Linux window the frame casts its own shadow so Rune can
skip shading the hidden centre. Translucent frames keep a separate
shadow. A raised reaction bar inherits the transcript clip. The Linux
patch skips reopening a window-sized rounded mask if the inherited
clip already fits inside it and there is no rotation, and trims
window-corner rounded clip radii from non-spatial primitives and
surfaces whose clipped bounds stay clear of those corners so interior
fills use the fast rect pipelines. Check both cases in `p3_hover_press`
and inspect the bar in a native window on upgrades.
The Linux frame paints the opaque canvas for both the main and meeting
windows so `root`, `window`, `meeting-root` and `SplitView` skip
redundant full-window fills. On Linux, `SplitView`'s flat pane draws
1 px hairline strips before its children instead of a full-pane
`border_sides` rect. Translucent themes keep every coat.
In the transcript, `jump-to-latest` mounts with `chrome::instant()` after
the composer beside `top-day` so their blur chips batch together, and
starting a wheel scroll clears an unpinned message hover bar and ignores
new bubble hover while gliding. Quiet empty `/updates` deltas leave the
observer status line unchanged so an idle window does not redraw every
thirty seconds.

On Linux, `build/rune/blur.patch` skips unused rows in the shared backdrop
texture. A date pill, a reaction bar and the composer can span most of the
window while reading only narrow bands. Mark the padded blur regions
before packing. Use the same offset for each copy and its first downsample.
Other effects that read the whole target still get an unpacked copy.
Keep the continuous copy on software renderers. Switching back to a
long chat with packed rows took nearly four times as long on Mesa
25.2.8's software Vulkan driver.
On Rune upgrades, compare the settled pixels before scrolling, over a
message, and back at the bottom, including fractional display scales.
On Vulkan, batch short text and small fills on the general pipeline
while retaining dedicated draws for large fills, shadows and images.
Reserve the compact glyph stream for longer runs when the wide shader
can draw the same text.

On Rune upgrades, check whether unqueued redraws are paced upstream.
Compare repeated scroll bursts in a private Xwayland window, including
typing mid-glide, CPU use, visible update intervals and the final return
to the bottom. A headless clock alone cannot measure presentation.

In a call, each incoming H.264 picture stays in I420 until the pump
interleaves chroma for NV12. A slot change wakes the pump.
On Linux, one incoming camera can use VA-API to crop, resize and convert
the frame into the visible tile's pixels. The pump uses the physical
size of the last drawn tile and stops converting hidden tiles. Rune
keeps drawing the surrounding controls. A driver without shared buffers,
multiple feeds, screen sharing or a GPU-backed stage uses Rune's native
surfaces. The separate meeting window keeps its solid pre-join background.
The pre-join overlay over chat keeps its blur.

On Linux the camera wakes the window for each frame. Rune can consider
the window idle between frames. The Linux render patch skips trimming
surface buffers when a surface just changed, so the next video upload can
reuse the spare texture pair. Unchanged frames and rest still trim them.
On Rune upgrades, check that steady video reuses the upload ring and
that visible motion keeps pace with the source.

Joining and leaving update the live presence endpoint immediately. The
five-minute heartbeat remains a fallback. A late response to the previous
update cannot overwrite a hang-up. Microsoft combines this endpoint with
manual status, calendar events and other devices.

The first call tick requests portraits for participants already present.
The stage and People panel share the same visible portraits. Keep them
in the image cache while the main window is idle, until the participant
leaves or the call ends.
The camera menu and Settings keep their background thumbnails in the
shared cache while each gallery is open, even if the other window is idle.

Use the windowed `incoming-video` fixture for a 960 × 540 camera at 20 fps
without network or audio. On a private Xwayland display with hardware
Vulkan, check `RUNE_GPU_LOG=1` for one device serving two surfaces. Time
the first moving picture with both fresh and warm caches. Move the meeting
aside and check that the camera keeps moving while scrolling chat.
On a machine with VA-API user-pointer support,
run the ignored `hardware_tile_matches_rune_at_sd_and_hd` test to check the
result against Rune's color conversion.

The call window shares nearby video frames with its 50 ms state check
and schedules a fallback up to one 60 Hz frame later if video stalls.
Use the dedicated accounts in `scripts/callharness/README.md` and
`scripts/bench-linux.py` for a live comparison. Report the default tile
sizes and whether the meeting has its own window, since both affect GPU
work and video memory.

- Use Rune’s `App::headless_runtime` with fixture state, real input and explicit `frame` steps. The workspace tests include `src/scene_tests.rs` for quote paste and undo, mentions, stash navigation, draft switching, settings search and one wheel notch across chat switches. Run just those with `scripts/remote-build.sh --rune test --workspace --locked --lib scene_tests`. Use sibling `*_tests.rs` files for new module tests. Keep the inspector restricted to headless fixtures. Use a private compositor for native clipboard and platform checks.
- Compare release builds with `scripts/bench-rune.py /path/to/baseline/teams ui-rune/target/release/teams > /tmp/rune-times.json`. Keep the shared libraries beside each binary. Four rounds alternate the run order. Each fresh process warms up three times, then times 20 switches each way, wheel glides and single character edits. The JSON includes every sample and pooled p50 and p95 in milliseconds. Each timer ends when the inspector acknowledges the frame (for a wheel, after advancing the virtual clock by one frame). Assertions run outside the timers. This measures offline processing plus inspector overhead. Use `scripts/bench-linux.py` for signed-in measurements through the display.
- Check single-notch travel with the virtual clock. With a wall-clock inspection session, the first frame after an idle interval can include the entire glide. In a private Xvfb window the glide shows intermediate frames, but one synthetic XTEST wheel click can move 240 points. Rune `314b793`'s [X11 input handler](https://github.com/anomalyco/rune/blob/314b7938eebae0e3aaa25ac389c5fc439790e7c0/vendor/winit/src/platform_impl/linux/x11/event_processor.rs#L1187-L1236) converts both the press and release of an unflagged wheel button into a scroll. Physical scroll axes have their own path. Do not halve native wheel distances based on this synthetic click.
- Run `scripts/rune-snap-all.sh --smoke` for a small layout check and `scripts/rune-snap-all.sh --sweep` for every fixture in both themes at three sizes and scales. Append scene names for a focused run. The workspace suite includes the full sweep in `src/layout_tests.rs`. It checks Rune’s elements in memory, including viewport bounds of active menus, dialogs, toolbars and composer fields. Pass the failing case’s arguments to `scripts/rune-snap.sh --remote /tmp/case.png` after building the same revision. Pixel appearance still needs visual review.
- Run `scripts/remote-build.sh --rune test --locked teams_stub` for message pages and deltas, first-chat creation, observer refusal and forwarding with partial failure and retry. The dev-only `test-service` constructor uses an invented identity and a loopback HTTP proxy with redirects disabled. It reads no real session. Keep the separate Trouter client off. Neither these tests nor tear control Tokio scheduling.
- Run `scripts/remote-build.sh --rune test --locked quitting_during_an_http_send` to check interrupted delivery. A local server reads the complete message request and withholds its response. The app quits, drains its writer and reopens the private cache in a second process. The message must be present once as a draft with no automatic retry.

## Desktop updates

Desktop packages use [Rune’s updater](https://github.com/anomalyco/rune/tree/edcad106a6463bccb7d3e764336a7ed6e46e72b0/crates/rune-update) at the same revision as the UI. Packaged builds support two signed tracks verified against the embedded Ed25519 public key: **Production** ([beta feed](https://teams.rs/updates/teams-beta.json), benchmark-gated before release) and **Nightly** ([nightly feed](https://teams.rs/updates/teams-nightly.json), automated prereleases). **Settings → About** includes a **Release channel** segmented control that persists the user's preference in `prefs.json` and switches tracks immediately with per-channel monotonic sequence storage (`state.json` vs `state-nightly.json`). The live window checks its active feed after ten seconds and normally every ten minutes, stages updates in the background and installs on normal quit, without a forced restart. Sign-out and failed window exits skip installation.

Once a package is ready, the circled up arrow in the sidebar or **Restart to update** in **Settings → About** asks Rune to install it and reopen Teams. A call, call preview, pending or failed send, message edit or unsaved attachment holds the action until you press it again after resolving the issue. Both windows recheck at quit consent. Rune’s supervisor launches the replacement without replaying meeting links. The replacement enters Rune’s handover before acquiring the live lock. The `update-ready` and `update-in-call` fixtures in a `desktop-launch` build show the enabled and disabled sidebar actions without starting an updater.

Set `TEAMS_NO_UPDATE=1` to opt out. Observers, fixtures, isolated Rune roots and canary sessions skip update checks. The helper runs before sign-in and live-lock acquisition. On Linux, Rune replaces the running AppImage in place or swaps a recognized archive installation. A loose development binary lacks the install receipt. Versions 0.1.0 through 0.1.7 require a one-time manual upgrade. Rune’s default fast exit skipped the code after `try_run`. Keep `rune::orderly_exit()` before the desktop event loop so storage, updates and sign-out can finish. Version 0.1.0 also uses a separate feed because the executable and folder names changed. See [desktop packages](platforms.md#beta-releases) for supported layouts and signing.

### Native package check

With `TEAMS_VERIFY_FRAME=1`, an offline `--scene chat` window waits for
Rune’s `Tx::after_presented` callback, checks the native surface, scale
and fixture, then exits. Metal can skip a drawable before the window
appears. The check allows up to 12 more draws and requires a confirmed
presentation. Headless arguments and repeated discards fail.
Virtual Mac runners can stop delivering Metal presentation callbacks.
Their package check uses `TEAMS_VERIFY_FRAME=surface` to read back the
native window with `Tx::capture_frame`. It requires a registered Mac
window on a display, a submitted frame, valid scale, contrasting pixels
inside the chat and orderly exit. This verifies the rendered surface.
Use the default check on hardware to confirm physical scanout.
On Linux run `RUNE_BIN="$PWD/teams/bin/teams" TEAMS_VERIFY_FRAME=1 scripts/rune-xshot.sh --`
after extracting the package. It uses a separate display, profile and
non-activating bus. X11 reports presentation without a scanout timestamp.

## Rune bumps

### f111ae1, 2027-01-01

[Rune dev](https://github.com/anomalyco/rune/compare/857334e...f111ae1)
advanced 24 commits to `f111ae1375790a5b081d0d34b11dd52a234d3785`.
Anomaly UI stays at `ca52c87ac67aa18938b793e7a7f8959540d228ff` and
`scripts/prepare-anomaly.sh` aligns its library and showcase with desktop
and web. Highlights include faster ASCII/emoji segmented shaping, faster
two-edge SVG masks, `El::live_cutout_circle`, `DragImage::el` and
`Tx::set_drag_image`, shared-window and headless tooling `PopupHost`
support, plus fixes for Win32 popup repositioning, CPU-painter native
popups, clipped turned children in cached layers, Bengali shaping, and web
accessible names on mid-word wrapped controls.

### 857334e, 2027-01-01

[Rune dev](https://github.com/anomalyco/rune/compare/442b3b8...857334e)
advanced 19 commits to `857334e0c18d221bdcca9affd4f5537a2368f729`.
Anomaly UI advanced to `ca52c87ac67aa18938b793e7a7f8959540d228ff`
(bumping its upstream Rune pin to `43e2e37e6f8414d668d487ba6b7d4f499924f653`),
and `scripts/prepare-anomaly.sh` aligns its library and showcase with
desktop and web. Retired the local `rune-gpu` Vulkan slab-sizing hunk
from `build/rune/linux-render.patch` and removed `rune-gpu` from
`scripts/rune_patches.py` now that upstream `#13972` grows Tier-1 slabs
geometrically from 256 KiB and honors `MemoryHints`.

Rune honors Vulkan `force_fallback_adapter` and enables
`robustBufferAccess`, keeps active SVG mask edges sorted across rows and
inherits styles into masks/patterns/markers, waits on Linux GPU
completions instead of polling in `rune-media-surface` while retaining
pending frames until submit and holding Linux dmabuf `on_read` until GPU
completion, includes `Cx::zoom` in web `platform_face` font sizing, fixes
shared popup `Tx::focus`/`Tx::blur` and immediate `on_modifiers`
delivery, forwards Wayland overlay keyboard focus to accessibility and
schedules frames on modifier lock changes, keeps markdown frame/card
outlines above sticky first columns, keeps per-syllable contextual GSUB
inside one syllable, and adds `PopupHost` file drag-and-drop and
`popup_scene` test helpers.

### 442b3b8, 2027-01-01

[Rune dev](https://github.com/anomalyco/rune/compare/c314992...442b3b8)
advanced 21 commits to `442b3b8913880ac8859a3058eeba4f67e2f8189f`.
Anomaly UI remains at `ec700cc12c83980e697c991629ae4bbe6259b5e7`, and
`scripts/prepare-anomaly.sh` aligns its library and showcase with
desktop and web.

Rune evicts active `El::cache` layers once out of sight, refreshes
translated layer projections on kept-layer re-renders, marks layer
isolation for opacity-only shape groups and `Cx::default_transition`,
speeds up Lottie strokes and fixes miter corners, skips sliver AAA masks
while fill outlines change, keeps macOS logical window size across
1x/2x scale changes, prevents Windows video loop audio gaps and fades
out PCM on pause, keeps focus when a `text_input` gains `on_edit`, drops
stale queued press focus, syncs popup idle clocks and adds `PopupHost`
clock/clipboard/a11y helpers, adds `El::selection_drag_image`, stops
merging selection highlights across layers, and fixes web HiDPI font
sizing, LTR Latin kerning attribution, and `aria-activedescendant`
targeting.

### c314992, 2027-01-01

[Rune dev](https://github.com/anomalyco/rune/compare/7b80028...c314992)
advanced 8 commits to `c31499225f6200d1e5045693dc618cfa815cdc83`.
Anomaly UI advanced to `ec700cc12c83980e697c991629ae4bbe6259b5e7`
(bumping its upstream Rune pin to `cf7e7263b8789171999838c47a4253fc6c2857fc`),
and `scripts/prepare-anomaly.sh` aligns its library and showcase with
desktop and web.

Rune indexes large per-element action and key context lists, keeps opaque
round `Shape` strokes on the `KIND_SEGMENT` fast path, adds `scroll_bar`
and `scroll_bar_styled` to `rune-kit` `Sidebar`, adds raw-handle GPU
device/queue/texture interop, accepts dropped files in Windows popups,
keeps single logical focus when a modal yields to a peer, and closes
Lottie parity, turned-image, and paint-slowdown issues.

### 7b80028, 2026-12-31

[Rune dev](https://github.com/anomalyco/rune/compare/f99fdb1...7b80028)
advanced 15 commits to `7b80028ff3a78118bdfdd6095c747c17173f478b`.
Anomaly UI remains at `8f4532108d502917eb7a7fc72d3b8fe900b855e3`, and
`scripts/prepare-anomaly.sh` aligns its library and showcase with
desktop and web.

Rune speeds up SVG mask scan conversion by grouping row edges and
skipping untouched spans, keeps `Tx::focus` on text inputs inside reused
regions, preserves stationary rounded ancestor clips across inset
`PaintKeep` shifts, probes cross-GPU Wayland dmabuf imports before
swapchain setup, forwards `xdg_activation_v1` tokens for Linux
`reveal_path`/`open_path`, applies Linux clip rotation with upright
`natural_size`, accepts dropped files in popups across macOS/X11/Wayland,
routes focus/scroll and screen-reader logical focus to shared popups,
ignores `wgpu-metal-fallback` in Apple GPU checks, reports actual
Windows foreground state in inspect, applies outer Lottie fills/strokes
to nested groups, ignores sealed bidi isolates in debug region checks,
and adds pending crash report peek/acknowledge APIs.

### f99fdb1, 2026-12-31

[Rune dev](https://github.com/anomalyco/rune/compare/cfcd734...f99fdb1)
advanced 31 commits to `f99fdb1c4e383c1b7ab2674b01d3658fdec36f57`.
Anomaly UI advanced to `8f4532108d502917eb7a7fc72d3b8fe900b855e3`
(bumping its upstream Rune pin to `8191e98219572b0879b935e8fc6b8501154db007`),
and `scripts/prepare-anomaly.sh` aligns its library and showcase with
desktop and web. Refreshed context in `build/rune/linux-render.patch`
for `layer_cache_budget` in `setup.rs` and empty-scope folding in
`instance.rs`; the other five Linux patches apply unchanged.

Rune folds empty layer scopes under rounded clips, keeps splicing
retained regions during unrelated exits, splices active live shapes
under turned ancestor layers, draws plain `DstOut` shape groups directly
into their parent target, reuses recurring image bursts in CPU boot,
rebases spatial scroll scopes past 131,072 pt, seeds dropped fill,
border, text, and brightness interaction transitions smoothly, tries the
Linux OpenURI portal before `xdg-open`, falls back to core X11 pointer
and focus events without XI2, keeps grabbing Wayland popups open across
parent focus loss, confines macOS `NSPasteboard` access to the main
thread, ignores Windows fullscreen window drags and titlebar
double-clicks, and adds `SurfaceFit::ScaleDown`, `El::private_input`,
`El::on_sequence_end`, `El::calibrate_baseline`, `layer_cache_budget`,
shared-state popup IME/focus, and declarative SVG animation.

### cfcd734, 2026-12-31

[Rune dev](https://github.com/anomalyco/rune/compare/c273722...cfcd734)
advanced 27 commits to `cfcd7341715c25f9fa37d0cba4e827f35cba1b4a`.
Anomaly UI remains at `34908b5ed4428339cae353e20965cc760109625f`, and
`scripts/prepare-anomaly.sh` aligns its library and showcase with
desktop and web.

Rune prunes pinned Vulkan SPIR-V variants and builds slots on demand,
deduplicates Unix/Fontconfig font paths by inode and defers Linux color
emoji fallback until requested, snaps resting 1:1 image crops to whole
texels, fixes rigid-translate `PaintKeep` and spatial `snap_phase_exact`
scroll glides, prevents X11 XIM commit drops and macOS non-Rust thread
stack-overflow spins, routes Windows DX12 WARP draws onto pinned
pipelines from frame 1, hit-tests queued pointer input against presented
stall poses, notifies `on_any_press` when ending autoscroll, keeps held
lone-Alt taps armed across `ModifiersChanged`, lets unconsumed
Ctrl/Cmd+Shift+A reach browser tab search, routes Wayland touch to
native popups, and adds GStreamer thumbnail support on Linux,
`App::on_stall`, `SelectionStyle::radius`, and app-state/simulated
`PopupHost` backends.

### c273722, 2026-12-31

[Rune dev](https://github.com/anomalyco/rune/compare/8812eb0...c273722)
advanced 46 commits to `c273722088c16852889a8c9355e4f05594d1220f`.
Anomaly UI advanced to `34908b5ed4428339cae353e20965cc760109625f`
(bumping its upstream Rune pin to `0fe0c2272b7d25f808baeb7409f02b2cfe317e42`),
and `scripts/prepare-anomaly.sh` aligns its library and showcase with
desktop and web.

Rune defers Linux GPU prewarm until after `EventLoop::build`, speeds up
spatial CPU boot tiles/scroll shifts, skips hidden interiors of large
circular and pill shadows, supports reduced-size JPEG IDCT and embedded
HEIF thumbnails, keeps moving text and presence overlays animating during
macOS stalls, keeps fallback macOS window drags smooth and skips NSMenu
flash on repeated Paste key-down, fixes X11 popup grabs, outside-press
replay, parent-move repositioning, Linux dmabuf `GstVideoMeta`, Linux BMP
under `image/png`, Wayland dual `drag_out` MIMEs and tablet-v2 stylus
input, Windows `TYMED_ISTORAGE` promised-file drops, fractional-scale
`hit_slop` on shifted subtrees, rigid glide recovery on same-frame paint
retry, growing row widths, hard caret blink under reduced motion, popup
host clipboard and OS accessibility, web semantic a11y mirroring, and
adds `Dialog::body_scroll_edge_fade` and peer shared-window parity.

### 8812eb0, 2026-12-30

[Rune dev](https://github.com/anomalyco/rune/compare/b364d12...8812eb0)
advanced 18 commits to `8812eb0d0e43ea8137fbe9e44a1f02f47059c0ee`.
Anomaly UI remains at `a7de5af4c39d36d05ff629a656e1f5e962cce83d`, and
`scripts/prepare-anomaly.sh` aligns its library and showcase with
desktop and web. Refreshed context in `build/rune/x11-state.patch` for
the new `locked_cursor_pos` field in `X11WindowState`; the other five
Linux patches apply unchanged.

Rune runs menu commands on press-drag-release, restores text hit
testing when an enclosing fade-out reverses, clears `is_pristine` on
plain-text edits and undo/redo, prewarms `BackdropFilterGpu` under
`PrewarmEffects::BACKDROP_BLUR`, keeps non-callback X11 XIM contexts
across IME toggles, honors `set_labels` for all default macOS app menu
items, routes web wheel events at their own canvas coordinates,
preserves `ScaleFactorChanged` on hidden overlays and exposes raw
handles, reports `pointer_lock` motion on X11 and Windows RDP, and
adds `Device::create_empty_pipeline_cache`, texture binding arrays,
multi-draw indirect, Metal/Vulkan subgroups, and in-app auth session
APIs.

### b364d12, 2026-12-30

[Rune dev](https://github.com/anomalyco/rune/compare/be84251...b364d12)
advanced 14 commits to `b364d12e885eff379de22f86daa11075059ec3bc`.
Anomaly UI advanced to `a7de5af4c39d36d05ff629a656e1f5e962cce83d`
(bumping its upstream Rune pin to `0fd8df2c22868b647138cae634ff9f9911ac6344`),
and `scripts/prepare-anomaly.sh` aligns its library and showcase with
desktop and web.

Rune preserves scroll offset on the first drag in a scrolled
`text_input`, follows pinned scroll edges on animated IME preedit
wraps, orders nested growth stacks by depth and collapses closing
growth rows on a bounded spring, disarms lone-Alt taps on
unidentified key presses, uses `SYS_gettid` instead of `libc::gettid`
on Linux, adds opt-in WebM VP9 alpha decoding via runtime libvpx,
adds `rune-update` Linux `.deb` install support, honors Cargo target
directories in `rune bundle`, and updates `node-graph` localization,
passive read-only ports, and read-only canvas dragging.

### be84251, 2026-12-29

[Rune dev](https://github.com/anomalyco/rune/compare/bbbf8f0...be84251)
advanced 14 commits to `be84251591743838fc59975c4c485aaaffef9f29`.
Anomaly UI remains at `305438003cf5aa693937a90515872eba1b53c4e8`, and
`scripts/prepare-anomaly.sh` aligns its library and showcase with
desktop and web.

Rune preserves the first X11/XWayland wheel step across pointer moves
and enters, offers spelling suggestions for keyboard field menus at
the caret, avoids freezing fading text reveals in the spatial scroll
cache, falls back to `CpuPainter` for transparent X11 windows on
software Vulkan without DRI3, registers Myanmar script fallback with
preserved mark positions, refreshes stale video and grade WGSL
sentinels, adds Linux `on_device_uuid` media-surface notifications,
adds a 24 pt desktop hit-slop floor and `chip_hit_slop` to `Combobox`,
and adds `zoom_to_rect` / box-zoom and unmirrored RTL physical layers
for node-graph/zoom-pan.

### bbbf8f0, 2026-12-29

[Rune dev](https://github.com/anomalyco/rune/compare/ef8aafd...bbbf8f0)
advanced 35 commits to `bbbf8f0dfab3c614bce4313426f2678d84707305`.
Anomaly UI advanced to `305438003cf5aa693937a90515872eba1b53c4e8`
(bumping its upstream Rune pin to `fae33333e03aef1b3c4aa2a9f8b656b482c37c19`),
and `scripts/prepare-anomaly.sh` aligns its library and showcase with
desktop and web. All six Linux patches apply cleanly with no changes.

Rune uses unhinted bundled Inter off macOS, memory-maps macOS
FontServices fonts while skipping full TTC descriptor scans, reaps
completed Vulkan work on submit without running callbacks, passes
ancestor spatial scroll glide state, keeps shrinking/tall virtual-list
rows mounted and aligns virtual-list hit bounds past the scene origin,
allows delayed hover enters during held `press_on_down`, right-aligns
menu shortcuts when no row pairs a shortcut with a trailing accessory,
falls back to US physical keys for non-Latin menu mnemonics, keeps
selected segment rings visible in scrolling `SegmentedControl`, adds
per-char/lazy system-font fallback for SVG text, reports Direct import
for Windows `SharedTexture`, and adds opt-in Windows
`RestartStyle::Handover`, `OffscreenPlacement::ClampToNearest`,
`TabStrip::title_font`, `wrap_trailing_spaces`, `Markdown::drag_selection`,
macOS launch-reason/windowless-at-login APIs, modal keymap timeouts,
and Vulkan `SHADER_F16_ARITHMETIC`, multiview, 2x MSAA, fragment
density map, and external device support.

### ef8aafd, 2026-12-29

[Rune dev](https://github.com/anomalyco/rune/compare/77ea54f...ef8aafd)
advanced 38 commits to `ef8aafd3d218935f9fcfbe1bb697804f3c95f39a`.
Anomaly UI remains at `e84ab5813b9c25181afac0296f9458588ece5047`, and
`scripts/prepare-anomaly.sh` aligns its library and showcase with
desktop and web. All six Linux patches apply cleanly with no changes.

Rune adds Linux Vulkan ICD pinning to prevent post-exit SIGSEGV and
teardown map-callback cycle cleanup, scroll-only paints while reveals
or holds are active, core-and-rim shaders for pinned rects and
two-colour gradients, single-line pasted-line joining with spaces,
macOS point-anchored `popUpContextMenu`, intermediate IME commits during
`keyDown:`, post-eviction Metal acquire pacing, macOS/X11 fullscreen
restore on the target monitor, CoreMedia709 BT.709 SDR display gamma,
Windows native D3D12 zero-copy Media Foundation decode with P010/HDR10
and `D3d12Frame`, dead-stripping of `rune-devtools` (outside tooling
features) and unused `PlayerGrader`/container parsers on WebAssembly,
web canvas recovery/first-frame/anchor fixes, and `rune-update`
`ready_refresh_interval`, quiet period, and `may_auto_install` hooks.

### 77ea54f, 2026-12-29

[Rune dev](https://github.com/anomalyco/rune/compare/dcf0f6b...77ea54f)
advanced 47 commits to `77ea54f3887f632b5294554c99e768e09ef33dd6`.
Anomaly UI advanced to `e84ab5813b9c25181afac0296f9458588ece5047`
(bumping its upstream Rune pin to `30b37e7fd39c003c5ee60ae46ae835366ab80976`),
and `scripts/prepare-anomaly.sh` aligns its library and showcase with
desktop and web. All six Linux patches apply cleanly with no changes.

Rune adds `KeyIndex`-backed batched `Tx::read_layout` queries, snapping
clicks below the last line of multi-line `text_input` to the end,
preserved GPOS and Thai/Lao combining mark positions, virtual-list
`focus_group` and `focus_return` fixes, `focus_highlight` stationary
pointer and per-viewport `scroll_to_bottom` / focus-reveal scoping,
pending animated size preservation and partial-abort layout cache
cleanup, macOS non-PNG `public.png` clipboard decoding, Linux AT-SPI2
`Expandable`/`Expanded` states, Linux Vulkan Adreno compact-glyph
disablement, Lavapipe MRT command-buffer splitting, Wayland Vulkan
surface query caching, Linux NV12/P010 dmabuf direct sampling, opt-in
D3D12 `SharedTexture` direct sampling, Linux GStreamer `appsrc` /
`StillDecoder` / paused-frame / seek-after-EOS fixes, and new
`SubtitleOverlay`, per-range text stroke/shadow, `Player::tracks`, audio
track switching, live stream, and HDR metadata APIs.

### dcf0f6b, 2026-12-29

[Rune dev](https://github.com/anomalyco/rune/compare/d04aa42...dcf0f6b)
advanced 35 commits to `dcf0f6bbb4c4d3412c3cbb4b419f57413620ff95`
(including `412e1d66c`, which exposes `PaintState::set_suppress_under_punch`
unconditionally and unblocks `947f29f18`'s Wayland `El::native_view_under`
support on Linux). Anomaly UI remains at
`0ab44c8942752cc469b0911aea4eca15b08fddbb`, and `scripts/prepare-anomaly.sh`
aligns its library and showcase with desktop and web. All six Linux
patches apply cleanly with no changes.

Rune adds `rune-update` improvements (superseding in-flight downloads on
newer releases, activating macOS update relaunches once the first window
is visible, libzstd-matching pure-Rust `.tar.zst` compression, and opt-in
resumable downloads, idle timeout, macOS live window handover, macOS
`SMAppService` helper, and Windows foreign-install adoption), preserved
Wayland and X11 `Tx::input_time` timestamps, popup and overlay wheel
glide and trackpad momentum fixes, exiting-child unmount fixes for parked
memos, `linux-dmabuf` v6 sampling GPU support, Vulkan `Device::features()`
and destroyed-buffer transition fixes, native MSL pack/unpack WGSL
intrinsics, Linux MPRIS `Rate` retention while paused, web file-input
`change`/`cancel` handling, `Table::row_version`, `set_caret_blink_rate`,
event-driven native I/O sources, and opt-in `defer_first_present`.

### d04aa42, 2026-12-28

[Rune dev](https://github.com/anomalyco/rune/compare/c736253...d04aa42)
advanced 48 commits to `d04aa428d1ea50281e3973116af439692e8b488f` (stopping
one commit before `947f29f18`, whose Wayland `native_view_under` change
calls `PaintState::set_suppress_under_punch` on Linux while that setter
remains `cfg`-gated to tests, Windows, and WebAssembly). Anomaly UI
advanced to `0ab44c8942752cc469b0911aea4eca15b08fddbb` (bumping its
upstream Rune pin to `29c6aa080b68acc00d4304ebda23527ae3248030` and
upstreaming `rune-svg` in `Cargo.lock`, which is now dropped from
`build/anomaly-rune-ui.patch`), and `scripts/prepare-anomaly.sh` aligns
its library and showcase with desktop and web. `build/rune/linux-render.patch`
refreshed its `vulkan/allocator.rs` hunk for `09adb3c04` (`allocate_with_policy`,
gating small-pool slab growth on `!sampled_pool`); the other five Linux
patches apply cleanly with no changes.

Rune adds builtin SPIR-V bounds/loop-check elimination, core-and-rim
fast shaders and tight linear gradient strips, subtree reuse across
cull shifts and scope renumbering, scroll-only tall nested scrollers,
gated `RigidTranslate` checks, settled live-uniform shader fast paths,
Windows partial damage and `Present1` dirty rects, DX12
`TEXTURE_FORMAT_16BIT_NORM`, Windows transparent `CpuPainter` alpha
fallback and video loop epoch fixes, macOS idle `CAMetalLayer` drawable
eviction and Edit menu undo sync fixes, deferred X11 XIM spot updates
during composition, Happy Eyeballs dual-stack TCP in `rune-http`,
focus-reveal and directional-focus fixes, `El::contents()`,
`El::inline_code_box`, `Tx::hold_key_at`, `AppHandle::update_window`,
`ImageCache::reserve_keyed`, and web shared-state browser popups.

### c736253, 2026-12-28

[Rune dev](https://github.com/anomalyco/rune/compare/5cd6a1a...c736253)
advanced 39 commits to `c736253b515b70051aa8c51c5046d18d5621fbdc`.
Anomaly UI remains at `833af52ac798ee3cf14019b6f3d6477d4b8ad797`, and
`scripts/prepare-anomaly.sh` aligns its library and showcase with
desktop and web. All six Linux patches apply cleanly with no changes.

Rune adds pipelined PNG RGBA8 unfiltering/Adler-32 and faster dense
DEFLATE inflate, an opaque composite fast path for plain layers,
`RigidTranslate` glide endpoint and sub-pixel phase fixes, retained
scroll chunks across virtual culls and foldable opacity layers,
blank-frame-free re-upload of evicted standalone images, animated
HEIF/HEIC and AVIF image sequences with alpha, Linux `DRI_PRIME` direct
Vulkan driver loading, DX12 16,384 texture dimension reporting, WebKit
WebGPU texture staging and web motion timing fixes, macOS SF cap
hinting, HEVC-with-Alpha playback, nearest-picture video gap handling,
key-window hover/press retention, and transient child window support,
plus `Player::is_buffering`, `modal_wheel_through`,
`Tx::focus_when_shown_and_reveal`, and Wayland/X11 drag improvements.

### 5cd6a1a, 2026-12-28

[Rune dev](https://github.com/anomalyco/rune/compare/822db7d...5cd6a1a)
advanced 43 commits to `5cd6a1aea5cf4aabc5ffedd46853a6fdda01ea62`.
Anomaly UI advanced to `833af52ac798ee3cf14019b6f3d6477d4b8ad797`
(bumping its upstream Rune pin to `197a4f334f06435b1b4c183bb441f0a1e5457017`),
`scripts/prepare-anomaly.sh` aligns its library and showcase with
desktop and web, and `build/anomaly-rune-ui.patch` adds `rune-svg` to
`rune-runtime-paint`'s locked dependencies in `Cargo.lock`. All six
Linux patches apply cleanly with no changes.

Rune adds cached per-character fontconfig fallback on Linux, faster
`AsciiShapeTable` construction and variable-font delta evaluation,
`static_ok` reuse for settled live and animated geometry, off-thread
spatial-node motion redraws during app stalls, composable `RenderEffect`
layers and full 29 blend-mode parity, `DRI_PRIME` Linux GPU selection,
macOS `os_workgroup_interval` frame pacing, IME `unmarkText`, and font
smoothing fixes, Linux and macOS accessibility improvements, formatted
paste whitespace preservation, Back/Forward dismissal filtering in
`rune-kit`, and headless wall-clock slicing removal.

### 822db7d, 2026-12-28

[Rune dev](https://github.com/anomalyco/rune/compare/63af428...822db7d)
advanced 70 commits to `822db7d8eae3504b431a853aaf97039bc07e3090`.
Anomaly UI remains at `2a9f7664d6d6b1572eb17b3d4ac7479eae34b179`, and
`scripts/prepare-anomaly.sh` aligns its library and showcase with
desktop and web. All six Linux patches apply cleanly with no changes.

Rune adds `ScrollBlit` hints on full spatial builds with sibling edits,
subtree reuse across moving rounded clips and settled scales,
`live_offset` `RigidTranslate` promotion, direct Linux GStreamer frame
uploads, unified ink-skipping underline geometry and trailing-space
underline trimming, active keyboard layout keycaps on Linux and
Windows, display-paced macOS trackpad momentum, external file drag
hover refresh and edge auto-scrolling, Windows taskbar badge centering
and covered-window image cache retention, Wayland color management
negotiation, and cross-platform `MediaSession` support.

### 63af428, 2026-12-27

[Rune dev](https://github.com/anomalyco/rune/compare/86a741d...63af428)
advanced 60 commits to `63af42885340d502e1bda622db6621a4238c91de`.
Anomaly UI advanced to `2a9f7664d6d6b1572eb17b3d4ac7479eae34b179`
(bumping its upstream Rune pin to `7969f0952` and upstreaming the
`rune-rand` lockfile entry, which is now dropped from
`build/anomaly-rune-ui.patch`), and `scripts/prepare-anomaly.sh` aligns
its library and showcase with desktop and web. All six Linux patches
apply cleanly with no changes.

Rune adds vectorized PNG Up-row unfiltering under ThinLTO, parallel
verified DXIL-only DX12 pipelines, incremental styled paragraph shaping,
framed outer shadows around large cutouts, Shift+Delete cut on Linux and
Windows, modal close `Tx::blur` and ancestor focus-reveal fixes, macOS
Dock reopen, Space rejoin, and Option dead-key fixes, web subpixel
alpha-mask text fixes, and new opt-in `ScrollPhysics`, `KeyScroll`,
`TextWrap`, `FontSmoothing`, `El::ellipsis`, `El::span_hover`, and
profile-guided web split APIs.

The follow-up adoption pass drops the unused `rune-kit` `markdown` and
desktop `studio` features from `ui-rune/Cargo.toml` and
`ui-rune/web/Cargo.toml` (keeping `syntax` on desktop and `menu`,
`shell-layout`, and `extra-widgets` on both), adds zero-rebuild
`LinkPaint` hover and pressed washes to inline message links in
`html_view/render.rs`, and switches hovered link URL pills
(`html_view/link_tip.rs`) and local recording directory paths
(`recordings/view.rs`) to `El::truncate_middle`.

### 86a741d, 2026-12-27

[Rune dev](https://github.com/anomalyco/rune/compare/47e44b2...86a741d)
advanced 677 commits to `86a741dd6a5555b234ee59ce659445e1140ee330`.
Anomaly UI advanced to `c173ff532bf40f114d5deabdd90ddb261b7c2934`, and
`scripts/prepare-anomaly.sh` aligns its library and showcase with
desktop and web; `build/anomaly-rune-ui.patch` adds `rune-rand` to the
locked showcase `Cargo.lock`. Upstream `#12350` (`971740b0`) resolved
the `keep_scan` virtual-list ordering panic (`#11867`), and `#12691`
(`0dca6755`) resolved the chat-switch `abort_full_commit` and `apply`
regression (`#12344`). `build/rune/alpha.patch` moved its transparent
`CpuFirst::Only` check into `linux/cpu_frame.rs` after `#12599`,
`build/rune/blur.patch` refreshed `layers/rest.rs` for `#12693`, and
`build/rune/x11-pace.patch` refreshed one context line in `prepare.rs`.
All six Linux patches apply cleanly with no new patches.

Rune adds pooled virtual-list churn buffers and prefix bootstrap reuse,
live color patching across borders and text, faster text shaping and
grid layout paths, Wayland transparent CPU-first opens and 2.5x touch
scroll gain, tooling `--rune-*` flag aliases and `--` stopping, and
macOS, Windows, Markdown, accessibility, and updater updates.

### 47e44b2, 2026-12-22

[Rune dev](https://github.com/anomalyco/rune/compare/226c4ed...47e44b2)
advanced 91 commits to `47e44b20fc92f0c26d8df33a89694a60f7555038`.
Anomaly UI remains at `9406330fe476c33294a066801e361bae9d7164dd`, and
`scripts/prepare-anomaly.sh` aligns its library and showcase with
desktop and web. All six Linux patches apply cleanly without changes.

Rune adds idle rest trimming for offscreen effect textures, oversized
GPU buffers, desktop font caches, and text wrap caches; ImageAtlas
residency and LRU eviction fixes; Windows event-driven occlusion and
overlay rest handling; scoped outer modal trap resolution; Linux
FileChooser portal v3 folder-selection check; faster Hunspell, SVG,
Markdown, WebP, AVIF, and tiled-paint paths; WebGPU bind-group caching
and release `wasm32` `track_caller` gating.

### 226c4ed, 2026-12-22

[Rune dev](https://github.com/anomalyco/rune/compare/cfff261...226c4ed)
advanced 99 commits to `226c4ed37880aa2df8ab5c9a0a6fd2b7405b908c`.
Anomaly UI advanced to `9406330fe476c33294a066801e361bae9d7164dd`
(bumping Rune to `c7f3cc4ab` and upstreaming the `palette/state.rs` and
`Cargo.lock` fixes, which are now dropped from `build/anomaly-rune-ui.patch`),
and `scripts/prepare-anomaly.sh` aligns its library and showcase with
desktop and web. `build/rune/relative.patch` refreshed one context line
in `scroll/offset.rs`, and all six Linux patches apply cleanly.

Rune adds stationary scroll-scope isolated-layer skipping, packed
BlurAtlas per-page vertex slabs, burst GPU buffer shrinking, rest-time
spellcheck and uploaded image/icon CPU RAM reclamation, X11 obscurity
and Wayland stalled-frame rest handling, Windows lock-screen 0 Hz sleep
and WM_POINTERDOWN drag forwarding, Metal fence-retired staging uploads
and idle drawable clamping, link selection-drag focus replay, hover-link
repaint fixes, Windows UIA and RootWebArea accessibility updates, and
streaming WebAssembly compilation.

### cfff261, 2026-12-21

[Rune dev](https://github.com/anomalyco/rune/compare/ee0e9ea...cfff261)
advanced 73 commits to `cfff2610e12244d7c967d236d4a2f89d789cd952`.
Anomaly UI remains at `c9924b531c52e0276c602822f04209f1bef3c43f`, and
the preparation script aligns its library and showcase with desktop and
web; `build/anomaly-rune-ui.patch` switches `palette::state::Landing::ran`
to `tx.by_keys()` for Rune's updated `return_focus` contract (`#11280`).

Rune adds direct staging-buffer writes across DX12, Vulkan, and Metal,
Vulkan render-pass deduplication, Metal and DX12 idle heap trimming,
packed blur/drop-shadow/scroll-fade uniform slabs with hysteresis
shrinking, streaming PNG/JPEG/WebP/KTX2 image decoding, text/font/SVG
allocation and relocation reductions, scroll-state pruning when keyed
elements stop scrolling, Wayland clipboard press-serial and modifier
fixes, and validated `$APPIMAGE` relaunching on Linux.

### ee0e9ea, 2026-12-21

[Rune dev](https://github.com/anomalyco/rune/compare/7d60e88...ee0e9ea)
advanced 93 commits to `ee0e9ea45583597d8e8504ce4a0e848604ac501b`.
Anomaly UI advanced to `c9924b531c52e0276c602822f04209f1bef3c43f`
(a Rune pin update to `f6bb20964`), and the preparation script aligns
the library and showcase with desktop and web. All six Linux patches
still apply cleanly.

Rune adds blur-atlas reuse and shrinking with hysteresis, precomputed
backdrop tiles, merged per-VSync presentation passes and incremental
committed-scene indexing, paint/text/font/SVG/audio/hunspell allocation
reductions, outlined `NodePath::drop` drop glue, macOS Ctrl+Tab delivery
without private APIs, Windows overlay zoom mapping, Wayland layer-shell
modifier seeding, and web occlusion sync on freeze/resume/BFCache.

### 7d60e88, 2026-12-21

[Rune dev](https://github.com/anomalyco/rune/compare/5829e58...7d60e88)
advanced 80 commits to `7d60e8884d949d1505c244747f0b298602a3991d`.
Desktop, web and the Anomaly UI showcase share this pin. Anomaly UI
remains at `d55f968532286f57821e230575e166c3fcd4f44a`. All six Linux
patches still apply cleanly.

Rune adds single-pass auto-height layout, text/fontconfig/glyph/markup
caching, identity-spatial partial damage, Wayland client-side frame
fallback, pipelined X11 startup and monitor queries, faster NV12 and
Linux dmabuf view reuse, web emoji/Ctrl fixes, tooltip suppression after
a direct press until the pointer leaves, and macOS reveal, ordering, and
VoiceOver fixes.

### 5829e58, 2026-12-21

[Rune dev](https://github.com/anomalyco/rune/compare/3ae20b2...5829e58)
advanced 227 commits to `5829e585e00e5fc57e385350ac45af458e11abe5`.
Anomaly UI advanced to `d55f968532286f57821e230575e166c3fcd4f44a`,
a Rune pin update to `99f0edf5c`. The preparation script aligns the
library and showcase with desktop and web.

Rune adds text shaping, layout, virtual-list, and X11 minimize-idle
improvements and now caches `is_minimized` in `X11WindowInner`
(`x11-state.patch` now caches `_NET_WM_STATE` only for `is_maximized`).
On Linux hardware GPUs, `blur.patch` runs a two-pass separable fragment
blur on single-mip textures (`4x2` for wide glass blurs, falling back
to the Dual-Kawase pyramid on software adapters or `sigma > 24`),
tightens translucent shadow write bounds (`2.30 * sigma`) so floating
composer and transcript chips coalesce into one split, and uses
single-draw `source_over` compositing when a root blur's sample region
sits inside an opaque background. `linux-render.patch` clears untouched
rounded-clip corners on plain layers and folds single-primitive layers
whose bounds clear rounded clip corners (eliminating the scrollbar's
offscreen pass).

### 3ae20b2, 2026-12-20

[Rune dev](https://github.com/anomalyco/rune/compare/0e5f8f9...3ae20b2)
advanced 102 commits to `3ae20b2b9a8d6bde75acc44f4e355cacb72f11cf`.
Anomaly UI advanced to `770a90fed813b63d56054d51a5a93d8f52e385f9`,
a Rune pin update to `430bfc101`. The preparation script aligns the
library and showcase with desktop and web.

Rune reuses text shaping and layout work, fixes Windows composition
ranges and restores text in layered tooltips. The web host preserves
the caret and selection during Gboard composition. Linux update
readiness uses file notifications. The direct animation lookups in
the Linux patch now target Rune's shared lane helpers. Keep the
relative jump adjustment until Rune carries measured row shifts
when reapplying a step.

### 0e5f8f9, 2026-12-20

[Rune dev](https://github.com/anomalyco/rune/compare/deb89e9...0e5f8f9)
advanced 141 commits to `0e5f8f964e8aec95c4381af0bb019e2b6d19f865`.
Anomaly UI advanced to `766067fa8803830ee56dd3144e38022cc478b396`.
Its only change was a Rune bump to `23ebebb22`. The preparation script
pins the library and showcase to the same revision as desktop and web.

Rune refreshes measured text when fallback fonts arrive, handles mixed
right-to-left Markdown and exposes keyboard shortcuts to desktop assistive
technology. Virtual lists resolve missing row heights before restoring an
anchor after eviction. Vulkan reuses framebuffers and swapchain views.
The Linux window, pacing and typed animation patches remain in place.

### deb89e9, 2026-12-19

[Rune dev](https://github.com/anomalyco/rune/compare/1eb32f6...deb89e9)
advanced 34 commits to `deb89e99daa61682827d19c7c29dfbd970179f81`.
Desktop, web and the showcase share this pin. Anomaly UI remains at
`146952b7b769ecbe5b02cbd39653bc295e255dc6`.

Rune can reuse paint during scrolling with steady hover, sticky virtual
rows, unchanged sticky shadows and scrollbars. Linux distinguishes high
resolution mouse wheels from touchpads. The update also fixes modal focus
on the web and restores software caret drawing by default on macOS.
The web split loader limits its build identifier to the active hook.
Rune also skips offscreen draw batches, reuses more unchanged paint
data and updates loop animations without a full repaint when possible.
The lightbox explicitly focuses its picture menu on secondary press so
Copy image keeps keyboard focus inside the nested modal.

The Linux render patch keeps the direct typed animation lookups from
before Rune `b8fb475a`. In two interleaved offline runs the median time
to type in a newly opened chat rose from about 8.5 ms to 11 ms with
the property mask checks. Direct lookups restored it to under 9 ms.
The mask is still maintained for other callers. Recheck the typing
and scrolling samples before retiring the patch.

### 1eb32f6, 2026-12-19

[Rune dev](https://github.com/anomalyco/rune/compare/61ddc2e...1eb32f6)
advanced 16 commits to `1eb32f6e31fa77f8274c1f03f22a0182d0b825f7`.
Desktop, web and the showcase share this pin. Anomaly UI remains at
`146952b7b769ecbe5b02cbd39653bc295e255dc6`.

Rune narrows scroll invalidation to affected areas and evaluates raised
controls per scrollport. It also caches single-glyph text probes and
fixes native caret placement on macOS inside spatial nodes. Retain the
Xwayland pacing patch while the floating composer overlaps the transcript.
The X11 state patch now applies around the new drag feedback fields.

On glibc, compiling the new shaders left large temporary allocations
resident in the process heap. The Linux launcher now sets a 16 MiB mmap
threshold at startup unless glibc tuning is already configured. Recheck
private memory after startup, scrolling and video on driver updates.

### 61ddc2e, 2026-12-19

[Rune dev](https://github.com/anomalyco/rune/compare/a3f59f2...61ddc2e)
advanced 49 commits to `61ddc2ebce27ad5d65c9eba8110412aa083c9ac6`.
Desktop, web and the showcase share this pin. Anomaly UI advanced to
`146952b7b769ecbe5b02cbd39653bc295e255dc6`. Its lockfile now includes
rune-dbus for rune-media-av, so the local lockfile hunk is gone.

Native scrolling now uses spatial nodes by default. When only the
scroll position changes, Rune can keep the uploaded drawing data and
update offsets instead. It also preserves keyboard focus on virtualized
controls scrolled out of view and fixes IME selection in the web renderer.
The paint tests decode tagged primitives and translate their local bounds
to window pixels before checking them. All four Linux patches still apply.

### a3f59f2, 2026-12-19

[Rune dev](https://github.com/anomalyco/rune/compare/d3b3f3f...a3f59f2)
advanced 89 commits to `a3f59f27fcbab51ac90881cbfa0648a8ed6c0d23`.
Desktop, web and the Anomaly UI showcase share the pin. Anomaly UI
remains at `aa6adf0413ac86e4b6a2cce671f43d3538db49cc`. Its standalone
lockfile patch adds the new rune-dbus dependency of rune-media-av.

Rune changes how virtual lists keep rows across switches and prepends,
fixes pointer coordinates for forwarded web events and adjusts CJK
font fallback on Apple platforms. All three Linux patches still apply.
Upstream now paces unchanged frames under AutoVsync. The Xwayland
chat window still needs pacing for unqueued presentation.

### d3b3f3f, 2026-12-19

[Rune dev](https://github.com/anomalyco/rune/compare/e6df70f...d3b3f3f)
advanced 163 commits to `d3b3f3f7da1eee18cf593bf7e7bed56457178dab`.
Desktop, web and the showcase use this pin. Anomaly UI advanced to
`aa6adf0413ac86e4b6a2cce671f43d3538db49cc`. Its updated lockfile
already includes the dependencies added by our previous lockfile patch.

Rune reuses more layout and paint work during scrolling and defers
accessibility tree updates during motion. It also fixes the Korean IME
caret on Windows. All three Linux patches still apply. Upstream now
backs off unsuccessful scroll copies, but the unqueued presentation
path still needs refresh pacing. Recheck both the wheel and video
fixtures on Xwayland after changing the pin.

### e6df70f, 2026-12-18

[Rune dev](https://github.com/anomalyco/rune/compare/a2829ac...e6df70f)
advanced 75 commits to `e6df70fea0684ca43284ae7137ea8e5b7e67f7f7`.
Desktop, web and the Anomaly UI showcase share this pin. Anomaly UI
remains at `3e682293f5a6d15a90f30be658b7d221862db377`. Both Linux
window patches still apply. The Anomaly UI patch also updates its standalone
lockfile for Rune’s new `rune-alloc` and `rune-core` dependencies.

Rune reuses text, layout and rendering buffers and defers more work
on offscreen rows. It fixes a frozen window after restoring on macOS
and scales line-based wheel events on the web. Hover tracking and
help tooltips now use node paths. Check the update arrow with both the
pointer and keyboard, including when a call prevents a restart.

### a2829ac, 2026-12-18

[Rune dev](https://github.com/anomalyco/rune/compare/9abba7e...a2829ac)
advanced 57 commits to `a2829acd3769b81e18855c99d713d39c9ce9eefd`.
Desktop, web and the Anomaly UI showcase share this pin. Anomaly UI
advanced to `3e682293f5a6d15a90f30be658b7d221862db377`. The web build
enables Kit's menu, shell layout and extra widgets explicitly.

Rune updates virtual lists, scrolling, caret placement, text wrapping,
web GPU recovery and Linux input handling. The Linux CPU fallback now
checks the pooled adapter's details. Keep the transparent CPU window
exception in `alpha.patch` on that path and retain the X11 state patch.

### 9abba7e, 2026-12-18

[Rune dev](https://github.com/anomalyco/rune/compare/8c9e94d...9abba7e)
advanced 84 commits to `9abba7e5047e649493a4cfd80df465f4b9054398`.
Desktop, web and the Anomaly UI showcase share the pin. Anomaly UI
remains at `16d4863`. Keep both Linux window patches.

Kit badges no longer announce changes by default. Camera background
status and unread call messages opt in. Rune flattens button children
on the web, so each rail button sits in a persistent polite live region.
The button name includes the full count above 99. Its visual badge is
decorative to avoid a second announcement.

Rune keeps wrapped pills and the trailing caret inside narrow fields.
It accounts for sticky headers in window coordinates and animated row
heights in virtual lists. Check the composer, sidebar and menus in both
themes. The web demo gets updated accessibility labels and popup roles.
Rune also changes Metal drawable handling on hide and restore, Windows
notification activation and the Linux screen reader interfaces.

### 8c9e94d, 2026-12-18

[Rune dev](https://github.com/anomalyco/rune/compare/d8d0236...8c9e94d)
advanced 103 commits to `8c9e94d05c1f9bda9e4e8b6cfd2408638f442ade`.
Desktop, web and the [Anomaly UI showcase](https://github.com/anomalyco/anomaly-rune-ui/commit/16d4863a0239d08ac3f15b1afbf967e048e2f860)
share the pin. Anomaly UI changed only its Rune dependencies. Keep both
Linux window patches.

Rune reuses wrapped text across edits and remeasures narrow scroll
containers. Check the composer, sidebar and overlays in both themes.
X11 reloads changed keyboard layouts. The web demo keeps the caret in
place when IME composition starts mid-field and uses WebGL2 for partial
canvas uploads where supported. Metal changes how it waits for frames,
and DX12 reuses completed command lists.

### d8d0236, 2026-12-17

[Rune dev](https://github.com/anomalyco/rune/compare/5bbe6f8...d8d0236)
advanced six commits to `d8d023646447a5d64c9ee0eac125885314c74e19`.
Desktop, web and the Anomaly UI showcase use the same revision.
Anomaly UI remains at `269dabd` with both Linux window patches.

Linux cursor lookup follows XDG paths and theme inheritance. Rune fixes
whole-frame presentation on Windows and outline rendering near a zero
coefficient. Upstream reverted the scroll and layer optimizations from
#9439 and #9478. Recheck scrolling, overlays and the demo in both themes.

### 5bbe6f8, 2026-12-17

[Rune dev](https://github.com/anomalyco/rune/compare/edcad10...5bbe6f8)
advanced 50 commits to `5bbe6f82b12e8d0bb280f5dcd1d2ddb49cb2f1fe`.
Desktop, web and the Anomaly UI showcase share the pin. Anomaly UI
stays at `269dabd`. Keep both Linux window patches. The web demo's
`media` and `cpu-boot` features still enable Rune's full runtime.

Rune changed how scroll fades interact with sticky headers and how it
reuses text layout during edits. Check the sidebar, agenda and narrow
composer in both themes. The demo retries interrupted focus events.
On macOS, Rune limits the initial window size to the screen and fixes
a hang while waiting for a frame to appear.

### edcad10, 2026-12-17

[Rune dev](https://github.com/anomalyco/rune/compare/802902f...edcad10)
advanced 65 commits to `edcad106a6463bccb7d3e764336a7ed6e46e72b0`.
Desktop, web and the [Anomaly UI showcase](https://github.com/anomalyco/anomaly-rune-ui/commit/269dabdd087ac0137b044e35abcb6ab168fceeb7)
share the pin. Anomaly UI's new lockfile already includes Rune's host,
shell, developer tools and renderer crates. The transparent Linux window
patch moves to `rune-host`. The X11 state cache stays in `rune-window`.

Rune changed text wrapping at fractional scales, caret movement, virtual
list jumps and Kit focus rings. Check narrow drafts, emoji selection and
keyboard navigation in both themes. The web demo gets native paste and
IME fixes. Macs without Metal shared events now fall back to CPU rendering.

### 802902f, 2026-12-17

[Rune dev](https://github.com/anomalyco/rune/compare/be7e403...802902f)
advanced 83 commits to `802902f775eeb1452e08794f7804be953e529361`.
Desktop, web and the Anomaly UI showcase share this revision. Anomaly UI
stays at `a0991aea`. Its lockfile patch follows Rune's move to `rune-json`
and the split of media, text, accessibility and CPU rendering into separate
crates. Both Linux window patches still apply.

Rune remounts virtual lists when their content shrinks and reuses layout
for repeated paragraphs. Check chat switches, narrow drafts and selection
across emoji. The web demo gets icon rendering through `web-browser`.
Metal now limits the number of command buffers in flight and caches
compiled shaders. Check both Mac packages before publishing.

### be7e403, 2026-12-17

[Rune dev](https://github.com/anomalyco/rune/compare/e3eb117...be7e403)
advanced 166 commits to `be7e403e275a50b77e36377c775f638cc0380205`.
Desktop, web and the [Anomaly UI showcase](https://github.com/anomalyco/anomaly-rune-ui/commit/a0991aea673c3d05fddc0ea2751eeccc193c0ba9)
share this revision. The showcase lockfile patch adds Rune's new shape,
vector, WGSL, Wayland and X11 crates. Keep both Linux window patches.

Rune now shapes and rasterizes text with `rune-font`. Check narrow drafts,
selection across emoji and nested scrolling in both themes. The web demo
enables virtual lists and uses Rune's `animated` feature for GIF and WebP
playback. The updater strips credentials on cross-origin redirects and
checks macOS version metadata and Windows ZIP entries more strictly.

### e3eb117, 2026-12-16

[Rune dev](https://github.com/anomalyco/rune/compare/d5224ed...e3eb117)
advanced 329 commits to `e3eb1178bcbad7923c33fcf51537f5bc2d7f31af`.
Desktop, web and the Anomaly UI showcase share this pin. Anomaly UI
stays at `5aba313`. Its lockfile now includes `rune-el` and `rune-font`.

The web demo enables `layer-effects` for blur and compositing and
`rune-image/animated` for GIF and WebP playback. Check both rendering
paths, text wrapping, scrolling to the last row and selection across
emoji. The updater reads the signed feed with `rune-json`.

Keep both Linux window patches. Metal has validated mapped buffers at
submission since [b781917](https://github.com/anomalyco/rune/commit/b781917bc42a4e81c925da42423f60f3402fe3c0).
Both Mac packages now use Rune's own staging code, which tracks texture
hazards across recorded uploads. Verify the chat snapshot and native
surface on each architecture before publishing.

### d5224ed, 2026-12-16

[Rune dev](https://github.com/anomalyco/rune/compare/3c51066...d5224ed)
advanced 247 commits to `d5224ed254e6c39b92c1639689a210f4abb079b8`.
Desktop, web and the [Anomaly UI showcase](https://github.com/anomalyco/anomaly-rune-ui/commit/5aba313cb591334b347c248108b53e83b6543114)
share the revision. Anomaly UI dropped its old graphics overrides.
The showcase lockfile patch removes the Apple dependencies replaced
by `rune-objc`. Keep both Linux window patches and the Metal staging patch.

Rune replaced Taffy with `rune-layout` and changed text wrapping, scrolling
and modal focus. The web demo explicitly enables editing, spellcheck,
the accessibility tree, retained paint and partial damage. Check narrow
drafts and menus in both themes and exercise the demo with and without WebGPU.

The updater now uses `rune-http` and `rune-zstd`. The Linux AppImage
helper stages outside the mounted image so it can finish after quit.

### 3c51066, 2026-12-16

[Rune dev](https://github.com/anomalyco/rune/compare/e9ce40b...3c51066)
advanced 122 commits to `3c51066327ce252a17b88fed6d277c51a651572e`.
Desktop, web and the Anomaly UI showcase share the pin. Anomaly UI stays
at `ffd38f9`. The August nightly rejected the inherited default features
for Rune's codecs. The build image and repository use nightly-2026-10-15.

Rune changed text wrapping, image decoding, WebGPU uploads and Linux
windowing. Recheck narrow drafts, emoji and the demo with and without
WebGPU. Both Linux window patches still apply. Metal now checks mapped
buffers at submission (`b781917`). Keep the staging patch until both Mac
package checks pass without it.

Rune's updater changed TLS, Ed25519 verification, hashing and binary
deltas. Check the published targets against the app's public key and
confirm that changing a signed field fails verification.

### e9ce40b, 2026-12-16

[Rune dev](https://github.com/anomalyco/rune/compare/defec10...e9ce40b)
advanced 26 commits to `e9ce40b80dbacbc1505f879f4f9218aeec622133`.
Desktop, web and [Anomaly UI](https://github.com/anomalyco/anomaly-rune-ui/commit/ffd38f99457e48afb449aeed1707418aba91efcc)
now use Rune without the retired wgpu, wgpu-hal and naga patches.
Both Macs use native Metal. Keep the staging patch and both Linux window
patches. Rune `e1b316c` defers DX12 bindings until the pipeline is known,
so the Windows package no longer patches draw order.

Rune retired WebGL. The demo uses WebGPU when the browser offers an
adapter and Rune's 2D canvas otherwise. Check the embedded demo with
WebGPU disabled as well as enabled.

Rune changed text bounds, linked field focus, web input warmup and Windows
update recovery. Recheck narrow drafts, blurred menus and text on Windows.
Linux uses Rune's own X11 clipboard and D-Bus accessibility bridge.

### defec10, 2026-12-15

[Rune dev](https://github.com/anomalyco/rune/compare/cb74073...defec10)
advanced 82 commits to `defec10c6909f3b217abce10e8055ba8404adeb4`.
Desktop, web and the Anomaly UI showcase share the pin and the wgpu,
wgpu-hal and naga patches. Anomaly UI stays at `56c3552`. The showcase
lockfile now includes ash and libloading for Rune’s Vulkan backend.
Both Linux window patches apply unchanged.

Rune changed virtual list layout, text editing, tooltip fades and Linux
video startup and teardown. The new SplitView width callbacks fire as
the grip moves. Keep the end-of-drag save in the poll. Check chat scroll
position, player shortcuts and narrow popovers when updating the pin.

Rune now selects direct Vulkan, DX12 and Metal at build time. The web
demo keeps WebGL enabled. Windows needs the wheel cache fix in `1ca6306`.

The direct Vulkan renderer initially crashed on a headless chat in Mesa
lavapipe. Validation reported an unbound descriptor set. Rune `8e102fc`
defers Vulkan bindings until draw time and flips the viewport to match
the clip rectangle. Recheck text placement and a blurred overlay with
Vulkan validation. On Windows, DX12 still needs the pipeline before
the bindings and vertex buffers. The renderer patch at this revision
orders those calls for ordinary draws and backdrop blur.

Rune `5ceff9c` fixes the missing Metal adapter limit bucket. Both Mac
packages also failed the offline chat check because direct Metal rejects
a mapped copy source when recording the command. The [staging patch](https://github.com/AugusDogus/teams-rs/blob/v0.1.16/build/rune/metal-staging.patch)
finishes each upload batch and unmaps its buffers before encoding the
copies. This can use more staging chunks per frame. Recheck both Mac
architectures with the packaged chat snapshot and native surface readback
before dropping it. [scripts/rune_patches.py](../../scripts/rune_patches.py)
applies only the patches for the target platform in a private build tree.

The pin also changes inline line breaks, CJK punctuation fallback and
caret scrolling on resize. Check narrow drafts and composer reflow.

### cb74073, 2026-12-15

[Rune dev](https://github.com/anomalyco/rune/compare/4e62763...cb74073)
advanced 15 commits to `cb74073de7548a4071110c3f9eca239acdc4507c`.
Desktop, web and the Anomaly UI showcase share this pin. Anomaly UI
remains at `56c3552`. Both Linux window patches apply unchanged.

Rune changed scroll anchoring, virtual list overscan, text shaping caches
and macOS accessibility. Check the `team-drafts` and `draft-feedback`
scenes in a narrow window. The web renderer can release idle Chromium
swap buffers. Desktop GPU release on minimize remains opt-in.

### 4e62763, 2026-12-15

[Rune dev](https://github.com/anomalyco/rune/compare/06c5118...4e62763)
advanced 65 commits to `4e62763f9731decf3f09a1fcb73ad3b3d2b53f70`.
Desktop, web and the [Anomaly UI showcase](https://github.com/anomalyco/anomaly-rune-ui/commit/56c355267f86415f54de8ca74a7fb5b3de8f0b0b)
share the three remaining patches for wgpu, wgpu-hal and naga. Rune now
lays out text without Parley and draws SVGs with rune-svg. Recheck text
wrapping, selection, emoji, icons and the Kit's touch targets on narrow screens.

Linux keeps the transparent CPU window patch with Rune's new frame timing
inputs. The X11 state cache uses Rune's property parser so an incomplete
reply is retried. Rune also changed focus handling and the accessibility
tree. The Windows installer is opt-in. Teams keeps its portable ZIP and
the existing signed beta feed.

### 06c5118, 2026-12-15

[Rune dev](https://github.com/anomalyco/rune/compare/3e7f4c3...06c5118)
advanced 61 commits to `06c511838e063a5f8cea4afda70b5bca95d270e9`.
Desktop, web and the Anomaly UI showcase use the same revision and four
upstream patches. Anomaly UI main remains at `0e54f3b`.

Rune removed its vendored winit. Linux and Windows now use `rune-window`.
The Linux build applies the X11 state cache there and the transparent
CPU window patch in `rune`. `TEAMS_RUNE_X11=1` selects X11 explicitly.
Keep wgpu Metal on Intel Macs. Rune also changed accessibility bridges,
text shaping, input focus and virtual list layout. Kit can now anchor a
popover to a rectangle. Menus still need the app's modal scope and
outside press handling.

### 3e7f4c3, 2026-12-15

[Rune dev](https://github.com/anomalyco/rune/compare/e816bf7...3e7f4c3)
advanced 99 commits to `3e7f4c3f494e77228f44090d6b7d0bf922a4423e`.
Desktop, web and [Anomaly UI](https://github.com/anomalyco/anomaly-rune-ui/commit/0e54f3b29545d341567d6cb1a87491eb8aa6390a)
share that revision and the five upstream patches. The Anomaly patch
updates the showcase lockfile for Rune's window, graphics and font changes.

Rune now draws its own Wayland frame, so the desktop no longer patches
`sctk-adwaita`. Keep the transparent CPU window and X11 state patches.
macOS and the browser use `rune-window`. Keep the Intel Mac on wgpu Metal.
Rune also changes caret movement, font lookup, scroll anchoring and focus
in virtual lists. Teams still uses the fixed beta channel.

Starting a video from the composer now calls `Tx::blur` on the press.
Clearing only the composer's edit flag left Rune routing Space to the
field instead of the inline player. Keep the playback shortcut test in
`m14_video` in the upgrade checks.

### e816bf7, 2026-12-14

[Rune dev](https://github.com/anomalyco/rune/compare/9dedeba...e816bf7)
advanced 92 commits. Desktop and web share the new Rune, Kit, OpenCode
theme and graphics patches. The updater and notifications use the same
revision. Anomaly UI stays at `e4dfc3c` with its showcase lockfile updated.
Both Linux window patches still apply without fuzz.

The update changes text reflow, caret movement, wheel anchoring in nested
lists and how Rune draws shadows inside scroll fades. The X11 changes
address resizing across displays. Keep the local window state cache and
transparent CPU window support. Rune now skips Metal binary archives on
Intel and paravirtualized GPUs. Keep wgpu Metal on Intel until the native
backend passes both Mac startup checks.

Headless tests drain immediate wakes as well as motion and pending input.
When the first chat page arrives, the target message can already be visible
while its jump still needs a placement frame. Keep future timers separate.

Compared all 175 scenes in both themes with `desktop-launch` enabled on
both revisions. Of 350 images, 242 matched pixel for pixel. The largest
changes were moving video fixtures and the blur under Add theme. Rune
now reports the list containers in mention, forward and event suggestions
as groups instead of extra buttons. Their bounds stayed the same.

### 9dedeba, 2026-12-14

[Upstream](https://github.com/anomalyco/rune/commit/9dedebacefad9af1f7e57e785f51ef8d9f80c915)
fixes a retired layout slot panic on closing sheets and menus. Keep the
camera retry and cancellation test in the upgrade checks. Updating the
message font size reflows the composer and timeline in one frame. Desktop,
web and the Anomaly showcase lock Rune's wgpu fork together.

Camera setup uses the Anomaly modal components with Cancel and Try again.
Anomaly status pills show draft placement, custom keybindings, waiting
items and calendar conflicts. Document viewer and organization actions
use Anomaly buttons. The spreadsheet and text viewers use the globe for
browser links. Keep custom face rows where a button would lose the avatar
or multi-line content.

Rune queues image processing in order and schedules recording reads and
camera setup work on task workers. On rest, the image cache targets half
its normal limits while retaining visible, bundled and in-flight images.
The ordered storage writer still drains before the live lock is released.

Compared 170 scenes in both themes against the prior release. Of 340
renders, 235 matched pixel for pixel. The largest changes were the new
Forward and camera sheets. The call and playback fixtures also caught
different frames of their animations. Both Linux packages presented the
offline chat on Xvfb. A snapshot failed the native check as intended.

### 46722b5, 2026-12-14

Desktop, web and [Anomaly UI e4dfc3c](https://github.com/anomalyco/anomaly-rune-ui/tree/e4dfc3cc41770363757fd3f25cd2b7b53a54974f)
share one Rune revision, including the new wgpu patch. The preparation
script aligns the library and showcase with the desktop pin. Keep the
web manifest in sync. Both Linux window patches still apply without fuzz.

### 5250255, 2026-12-14

Rune, Kit, OpenCode theme and updater moved seven commits from `fd70f13`
to match [Anomaly UI at ee0669a](https://github.com/anomalyco/anomaly-rune-ui/tree/ee0669a95ad3e6a4afae61934ee1aa3425783f72).
Move the Rune pins and vendored patches together on desktop and web.
Web omits the Linux-only Adwaita patch.

The build wrappers run [prepare-anomaly.sh](../../scripts/prepare-anomaly.sh).
Run it before direct Cargo commands on the build host. It applies
[the patch](../../build/anomaly-rune-ui.patch) under `ui-rune/target`.
The revision and patch digest invalidate that cache. `Look::paint`
borrows the window Kit so changing palettes or contrast requires no
leaked themes. The host supplies glass, the modal scope, selectable
facts and the settings viewport for scrolling and middle-click.
The upstream tests use explicitly static fixture themes. Their assertions
are unchanged. Recheck the library and showcase on every patch change.

CI runs workspace tests and strict Clippy on the patched dependency and
on Teams with and without calls. It also lints the desktop launcher and
WebAssembly demo. New Rune Rust files must stay below 600 lines. Keep
unit tests in sibling `*_tests.rs` files and integration cases in the app suite.

### fd70f13, 2026-12-13

The Linux build uses `scripts/rune-linux.py` to apply two patches under
`ui-rune/target/linux` without changing Cargo's shared checkout or the
cross-platform lockfile. Recheck both on each pin change. `alpha.patch`
lets the transparent desktop windows start on Rune's CPU painter and
hand over to the GPU when an effect or native surface needs it.
`x11-state.patch` caches the X11 window manager's minimize and maximize
flags until a property change. Check minimize, restore, maximize and
the first blurred overlay on a private display after a bump.

Desktop and web use upstream dev `fd70f1322e4f8339bdfa470099b7d065d6d78830`, 164 commits after `314b793`. The updater advanced 36 commits from `72e6f3b`. The desktop graph now has one copy each of rune-core and rune-motion. This revision includes Linux playback fixes for idle players and initial frames at timestamp zero, and changes how Vulkan allocates large textures.

Attach and Import use `Tx::open_files` with the native dialog’s confirmation label. Rune owns portal parenting, Wayland drag events, and routing to the innermost file target. The browser demo keeps its file handles. Rune also supplies middle-click link activation, hovered line bounds, scrollbar hold timing and the responsive settings layout.

Rune reads original image formats from clipboard offers and writes the original image on Wayland when supported. Message emoji use `El::inline_image` on their original text ranges so copying, selection and search share the same offsets.

Narrow recordings stack the transcript below the player. In a narrow calendar the date and Today become icon buttons with tooltips, and conflicting events keep their titles when there is no room for the time. The meeting header condenses its live indicator to a dot and shows the participant count beside the people icon. A long row of recording participants scrolls horizontally. The members panel waits for enough space to leave 400 pt for the chat.

`SplitView::main_min_width` suppresses the inspector first, then the sidebar. A narrow channel needs to keep its thread visible above the channel, and the main sidebar shares a footer with the rail outside the split. Keep their explicit visibility rules. The new overflow diagnostics run automatically with the existing `--tree` warning checks.

Compared 167 scenes in both themes with the previous Linux release using `scripts/rune-snap-all.sh --compare`. Of 334 pairs, 61 were pixel-identical. In 272 others, fewer than 1% of pixels differed. The remaining pair captured the moving video tiles in `call-video` at different times. Checked chat, emoji, calendar, Activity and recording changes visually.

All 3,006 layouts and five scripted interactions passed. The locked suites passed 1,062 tests with calls, 1,022 without calls and 1,064 with the desktop updater. Each skipped two manual cursor surveys. The WebAssembly demo built with its own lockfile. Native desktop file dialogs, drag and drop and clipboard transfers were tested through Rune’s headless runtime only.

### 314b793, 2026-12-12

Rune, rune-kit, rune-theme-opencode and the five workspace patches use upstream dev `314b7938eebae0e3aaa25ac389c5fc439790e7c0`, 2,053 commits after `73e878f`. Rune now supplies its four AccessKit adapters directly. The app uses the unified press handlers, memo keys, window options builders and built-in syntax highlighter. Video frames declare their sRGB gamut.

Rune captures hover during a drag. Sidebar rows carry typed drop targets and the drag picks the row at the pointer on both move and release. Notices and composer toasts apply the rise once, on the containing row. The media store checks for decoded dimensions or a decode error because `Image::wait` can finish ahead of GPU readiness in a headless runtime.

The microphone and speaker settings and all pre-join pickers use `Select::options` with stable IDs. Duplicate names get a display suffix. The camera preference still stores a name because its index can change across boots. The message menu uses keyed kit items and a custom reaction row. The calendar picker and switch rows also use kit menus. `Menu::build_overlay` and `FloatingPlacement` replace the discarded trigger and manual mapping of twelve placements. Call controls use the kit's danger icon button, badge and button skins.

The remote release built and the locked suites passed 935 tests with calls and 903 without. Both skipped the two manual cursor surveys. The draft-box test passed 32 tear runs covering 320 steps.

`scripts/rune-snap-all.sh --compare before-314b793 after-314b793` compared 166 scenes in each of dark and light against `73e878f`. All 332 pairs rendered, 26 pixel-identical. The largest differences were moving synthetic video frames. Chat changed by at most one level per colour channel in either theme. The message and calendar menus have new shadows. Spot checks of those menus, event pickers, quotes, notices and calls showed no clipping or misplaced controls.

### 73e878f, 2026-12-11

Rune, rune-kit, rune-theme-opencode and the nine dependency patches use upstream dev `73e878f6ece6173df09d15dc11bf75ef01ca93fa`, 35 commits after `fac59e4` and of the same day. It is the commit that guards the field painter's spelling pass (#3573): at `fac59e4` a multi-line field with spelling on, some text and no paragraph in the part of it on screen panicked slicing its text (`field.rs:206`, "byte range starts at 788 but ends at 0"), which took the app down twice on 2026-12-11 with a draft's five pictures over the box. The composer is the only field with spelling on. `draft_feed.rs` holds the crash as a test, which failed at the old pin.

### fac59e4, 2026-12-04

Rune, rune-kit and rune-theme-opencode use upstream dev `fac59e4dfc5b178cf142e6f5a597d691e5697a02`, 2,566 commits after `07c369b`. The workspace uses upstream's nine dependency patches at the same revision. Rune now gates release snapshot and scene arguments behind its `tooling` feature. The release enables it, and the batch renderer checks that both window catalogs return scenes before creating the snapshot set.

Rune's scoped modals keep the ringing prompt, approval card and call notices reachable. The lightbox's image menu is inside the lightbox modal, and the camera menu is inside the background setup modal when both are open. The new menu navigation first reveals the focused row before activating it. A secondary-button drag can now start on press-down when an element opts in. Rune dispatches the ordinary `on_secondary_press` context menu when the button is released.

The app shares GPUI `main` through `0b99e37`. Rune gained suggested drafts and edits, the message stash, shortcode completion and animated message emoji, mention styling, forwarding, Teams links, profile details, followed threads and the unread Activity sidebar, delete confirmation, configurable keybindings, the team rail, the message bubble setting, recording layouts, camera backgrounds and object picking, microphone tests, transcription status and forced-colour notices. The calendar adds the three-day view, agenda, date and meeting search, quick-add parsing, and keyboard event navigation and nudging. Install the Rune launcher with `scripts/install-desktop.sh` to register its `msteams:` handler.

The composer uses Rune's spellchecker and spelling actions in its context menu. On Linux, Rune draws wavy underlines and uses installed Hunspell dictionaries for the system's preferred languages. Install the appropriate dictionary package, such as `hunspell-en_us` on Arch, or set `DICPATH` to a directory containing an `.aff` and `.dic` pair. Both clients open the selected Activity conversation in Chat, the layout GPUI adopted in `01a4729`. Live Teams signaling, microphone playback, camera object tracking and the real draft feed still need end-to-end verification.

Local fixture scenes for the site include `suggested-draft` for the Tab hint, banner and Drafts sidebar, `stash-open` for the stash controls, and `suggested-edit` for the proposed words below a message. Other scenes cover draft changes and withdrawal, forwarding, delete confirmation, keybindings, camera backgrounds, the team rail, calendar agenda and calendar search. The fixture catalog without a prefs file keeps the earlier sidebar and bubble layout for comparison. Pass the site's theme prefs to render with the current defaults. Its five existing scenes are `chat`, `calendar-week`, `call-6`, `thread` and `search-query`.

The locked remote Rune suites passed 760 tests with calls and 741 without. The release rebuilt successfully. GPUI's all-targets check passed in an isolated copy with main's current vendor patches. The shared core and model suites passed 315 tests with one ignored. `rune-snap-all.sh --compare dec04-before dec04-current` compared 266 earlier stills against 294 current stills. All 266 common renders changed and 28 renders were added. Also checked 32 site-sized renders at 1280 × 800, scale 2, across dark and light OpenCode and T3 Chat.

The follow-up groups consecutive messages under their first sender header and right-aligned bubbles under one timestamp. Calendar moves can be undone or redone from the notice or keyboard after the server accepts the move. Dragging a time range, double-clicking an empty slot and using quick-add open the compact event form. It anchors to the selected slot, flips to the other side when needed, and uses above or below the slot when horizontal space is tight. It anchors to New when the grid has no usable slot. The compact form has a borderless title, date and time pickers, overlap warnings, a Teams meeting switch and an action footer. Save uses the theme accent with a flat Rune-kit button. The event date picker uses Rune-kit's month and year navigation. More options expands it with the same draft. The sidebar search and palette use rune-kit TextInput, and Appearance uses rune-kit Slider. Calendar search groups recurring occurrences behind a count. The new offline scenes are `calendar-compact` and `calendar-series`.

Remote verification of the follow-up passed 763 tests with calls and 744 without. Rebuilt the release and rendered 20 site-sized fixtures across dark and light, including both new calendar scenes.

At 07c369b (from 8ea2c07, 434 commits; `rune`, `rune-kit` and `rune-theme-opencode` at the one rev; rune's default `accessibility` feature kept, so the window answers screen readers over AT-SPI when the desktop's accessibility bus is on; nightly-2026-08-05 still builds it, though rune itself now pins stable 1.99.1), a re-baseline. The source adapted to four changes. `SplitView::sidebar_header` went (e332e48): "Teams" and the Loader are laid over the pane's title-bar band from its body, where they were (`sidebar::header`, inert, so the band under them still drags the window). A view's layout read now sees an element with every scroll viewport at its origin, so what follows a scroll reads `window_layout`: the drag ghost, the point an event's flyout takes a double click's second press near (`m10_calendar`'s double press failed until it did), an autoscroll's origin and a Snooze press's point. A text field with no `on_secondary_press` of its own opens rune's own menu (77641c8), which wins over an ancestor's and shows nothing on Linux, so the filter and the palette's field are `PlainField` (`p1_gaps`' field menu test failed until they were; a right-click on the filter in a window on Xvfb opens ours). An icon whose body names a colour draws in it (2d6a38e), so build.rs writes every paint as `currentColor`: the Appearance glyph (`#000`) drew black on the dark themes (`m3_icons` checks every icon). No test was rewritten. Every still was retaken (`pre-bump*` before, `bump*` after, in OpenCode, T3 Chat and the imported fixture, dark and light) and 240 of 242 differ in each set, all but `lightbox-zoomed`, for these reasons the CHANGELOG's dev entries name: (1) off macOS, text coverage takes a gamma keyed to its luminance (8caeb22), so light text on dark grounds draws heavier and dark text on light grounds a little lighter, in every still; (2) every text keeps its lines' own height, unrounded (exact lines by default), so heights land on fractions that add up: the transcript's history, laid out from its foot, is up to 14 pt shorter, its top rows on screen up to 3.75 pt lower, the who-reacted list 2.4 pt higher with its message, the event dialog's last paragraph 1.5 pt higher; nothing else moves past a point and a half; (3) borders snap to whole device pixels and draw over the fill: the main card's and the composer's edges among them (the card's, 18 levels off its fill in OpenCode's dark where it had been 5, then showed only round the toolbar band, the content's own ground covering the rest, so the content has none: the card's is the canvas, `m3_shell`); (4) kit fields draw the focus ring inside the box (rename, New event's attendees), without the sheen (the presence menu's status field sits darker), on the field elevation, and fade as one layer when disabled (Settings > Calls); kit Outline buttons draw their ring as an inset shadow (the event dialog's Tentative and Decline); (5) a PopupList's rows sit in a kit scroll area (the mention list, New event's attendee suggestions), with no bar while they fit; (6) the synthetic video frames (call-background, call-video, video-*) are noise. Read in all three themes, no still clips text, overlaps rows, loses a focus ring, misplaces an overlay or draws dark on dark once the four changes above were made.

At 8ea2c07 (from 27e9745, 156 commits; `rune`, `rune-kit`, and `rune-theme-opencode` added at the same rev in the theme commit): nothing to adapt in the source, and every still renders the same pixels but three kinds the CHANGELOG's dev entries name: a link's underline ends on a whole device pixel, one pixel further at the link's end (underlines on whole device pixels: pictures, showcase, showcase-top, streamer, reactions, event-modal, streamer-event); the disabled device pickers in Settings > Calls fade as CSS opacity does, their shadow no longer showing through (settings-calls, at most 8/255); a dozen pixels of the who-reacted list's frosted backdrop (reactions). One test changed: a chat moved to the top of Recent is read where it draws once it has slid there (reordered rows slide from where they were drawn). Adopted there: `Spring::NONE` and `Transition::none` (theme commit). Also new at this rev: Linux windows read the desktop's colour scheme over the XDG portal, so a windowed run on a bus that can start services starts a portal there; on 2026-11-08 one started that way, on a private bus but the user's `XDG_RUNTIME_DIR`, and the user's document portal exited with it. `scripts/rune-xshot.sh` therefore runs itself on a bus of its own that activates nothing (no service directories) under a runtime directory of its own (`/tmp/rune-xshot-N/run`), and refuses the user's bus or runtime directory; debug builds warn on stderr about slow patterns (`RUNE_PERF_WARN=0`), none seen in the tests.

## Multi-account support

All signed-in Microsoft Teams accounts stay live in the background at once (separate auth tokens, Trouter WebSockets, and polling backstops). The primary account keeps the historical root paths (`session.json`, `cookies.txt`, root cache/data); additional accounts live under `accounts/<id>/` in config, data, and cache, indexed by `accounts.json` while `prefs.json` stays shared.

- **Profile footer & menu:** When two or more accounts are signed in, the bottom-left footer shows the active organization name under your display name and an accent unread pill on the avatar when any inactive account has unread messages. The profile popover (`292 pt` wide, `38 pt` rows) always exposes `Switch accounts >` (`300 pt` submenu with `56 pt` account rows, `Add account`, and `Manage accounts`) and `Sign out of <Org>`.
- **Adding & signing out:** `Add account` launches `teams --add-account <staging-dir>` in an isolated sign-in browser window so the main window and any active call continue uninterrupted. Signing out one account removes its credentials and directories and switches away live without restarting unless it was the last account.
- **Notifications, badge & streamer mode:** Inactive accounts fire desktop notifications titled `Sender · Org` (tagged `acct:<id>:<conv>`). Clicking one switches accounts and opens the chat. The desktop launcher badge sums unread counts across all accounts. Streamer mode masks organization names, emails, avatars, and inactive notifications.
- **Agents (MCP & draft feed):** `list_accounts` lists all connected accounts with live unread counts; account-scoped MCP tools accept an optional `account` parameter (id, org, email, or tenant_id) and read parked accounts' sidebars without switching the UI. Draft feed items accept an optional `account` or `tenant_id` field to route suggestions to the matching account.
- **Fixture scenes:** `accounts-menu` (profile popover with `Switch accounts` submenu open) and `accounts-manage` (`Manage accounts` modal).

## Run, test and snapshot

Never run cargo on the desktop: builds and tests run on the build machine through `scripts/remote-build.sh` (`.remote-build.env`).

```sh
scripts/remote-build.sh --rune test --workspace --locked
scripts/remote-build.sh --rune test --workspace --locked --no-default-features
scripts/remote-build.sh --rune clippy --workspace --locked --all-targets -- -D warnings
scripts/remote-build.sh --rune clippy --workspace --locked --all-targets --no-default-features -- -D warnings
scripts/remote-build.sh --rune clippy --workspace --locked --all-targets --features desktop-launch -- -D warnings
scripts/remote-build.sh --rune test chrome::                 # one module of tests/app
scripts/remote-build.sh --rune --release                     # the release binary, fetched to ui-rune/target/release
scripts/remote-build.sh test --no-fail-fast                  # shared crates and probes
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
scripts/rune-snap.sh --remote out.png --scene emoji --script ui-rune/tests/fixtures/scripts/emoji-select.json --at mark:end
                                                             # a selection across emoji in a line
```

A set's own noise, which differs between two runs of the same binary: a staged picture's made-up name (`composer`, `composer-plain`), a failed send's clock time (`composer-failed`, `upload`) and a playing video's frame (`call-video`, `video-playing`). The reference sets are `fix` (OpenCode), `fix-t3` (T3 Chat) and `fix-imported` (the invented imported theme), taken on 2026-11-08 after the bump's review fixes. Against `retire*`: in every set the main card's edge now shows on its left, right and foot too (178 of OpenCode's 242 stills differ there alone, by up to 18/255 in the dark; in T3 Chat and the imported fixture glass over it changes by 1 or 2/255); OpenCode's frosted palette by 1/255 over it and nothing else; under T3 Chat and the imported fixture the views' green (New event's Available, preview and answer badges, shared calendars' events: `calendar*`, `new-event*`, `event-*`, `reminders`, `snooze-menu`, `streamer-event`) in T3 Code's emerald; under T3 Chat's dark our reaction chips and the org view's person edged in its crimson accent again, the focus rings still its pink. `retire*` were taken once the stand-ins the 07c369b bump covers were retired, with `retire-ocean` (Ocean: the calls, the agent card, the filter, rename and Appearance); against `bump*`, OpenCode's 234 of 242 are the same and the rest that noise, T3 Chat's 214 (Accept and Allow in T3 Code's emerald, and in the dark every focus ring in its pink ring #db2777 for its crimson), the imported fixture's 229 (Accept and Allow). `bump*` are the 07c369b re-baseline (`pre-bump*` the same scenes at 8ea2c07); `kit-review*` were taken after the review fixes of 2026-10-30; `kit-z*` are the same scenes once the kit look was first whole, and `post-theme*` before its components and stand-ins.

For native window behavior the headless runtime cannot exercise, use a fixture
on the script's dedicated Xvfb display. Its D-Bus cannot activate services
and it has its own runtime directory.

```sh
RUNE_XDISPLAY=:98 scripts/rune-xshot.sh /tmp/teams-fixture.png 8 -- --scene chat
```

Every process that could touch the shared files runs with `TEAMS_NO_PERSIST=1` (the scripts set it); networked runs take `/tmp/teams-live-run.lock` (rune-xshot does).
