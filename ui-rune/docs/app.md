# The rune window

2026-10-30. How the rune window (`ui-rune/`, package `teams-rune`) looks, moves and takes the keyboard in rune-kit's look, and what it stands in for where rune-kit falls short. Modelled on deadbolt's `docs/app.md`. The plan was `~/work/teams-rune-notes/kit-plan.md` (its "Decisions (2026-10-30)" section won over its earlier ones); this file says what the window does now. A change to the window's look, motion or keys updates its row here, and a new stand-in gets a Rune gaps row.

## Look

- **Theme** (`src/look.rs`). OpenCode's (`rune_theme_opencode::kit(dark)`, as hokum and deadbolt draw with it) is the default and is taken exactly. T3 Code's palettes and the themes imported from VS Code, chosen in the `prefs.json` the window shares with the GPUI app, recolour it: their colours become the Kit's tokens (their grounds as OpenCode's sit: the sidebar the deep ground under the shell and a call's tiles, cards the first layer and the raised surface, our bubbles the second, so a field, a segmented track or a menu is a step off what it is drawn on) and the Kit keeps OpenCode's type, radii, glyphs, shadows and motion. `Look` keeps the field names the views read since the first build, each now a Kit token; `Look.kit` is the Kit; `accent_text` is the accent as ink. Contrast reshapes the text and borders of any theme. Glass (frosted floating surfaces) is a switch of its own (`prefs.glass`, this window's field, written only once chosen): off for OpenCode, on for a palette until chosen otherwise.
- **The shared prefs.json.** Every theme field the GPUI app writes is kept and written back as it was (`tests/app/m11_settings.rs`, the live copy's round trip). Choosing OpenCode saves no choice (`None`), as Waku's own palette is no choice to the GPUI app; `teams_model::theme::OPENCODE` names the id, which the GPUI app draws as its own palette. An observer or offline window writes nothing.
- **Type** (`look.rs` constants): OpenCode's `Type` under the names the views use (a unit test pins each). Fonts: Inter and IBM Plex Mono from `rune_theme_opencode::FONTS`, the UI and code fonts chosen in Settings in front of them, Noto Color Emoji after each (`src/fonts.rs`).
- **Chrome** (`src/chrome.rs`). Kit components for buttons, icon buttons, switches, text fields, segmented controls, selects, comboboxes, keybinds, rolling text, progress, the loader and the window shell (`SplitView`, `PaneState`, `Toolbar`). Menus, dialogs and notices stay ours on Kit tokens, drawn as the kit draws its own, each a stand-in listed under Rune gaps: `chrome::menu*` placed by `menus::popover`, `chrome::Dialog`, `chrome::notice_pill`, the raised popover `chrome::raised`/`raised_in`, and `chrome::filled` for a red or green button (both filled from the state colours' `fg`, its words in the Kit's white or black, whichever reads on the fill, `chrome::ink_on`, which the call chat's unseen count, New event's preview block and its answer badges use too). Content (rows, transcript, composer box, call stage, calendar grid, palette card) stays ours on Kit tokens.
- **No hex in views.** Colours come from `Look` (its fields and its `kit`), never written out in a view. `grep -rnE 'Color::(rgb|rgba|hex)|\bhex\(|0x[0-9a-fA-F]{6}' ui-rune/src` outside `look.rs` finds one: `html_view/render.rs`'s `<mark>` ground for a highlight that names no colour (yellow-200, as the GPUI app's renderer has it; content, as the message's own colour is). The presence dots, the scheduler's busy magenta, Outlook's category hues and the meeting avatar keep Teams' hues (`Rgba::hsla`, semantic); video, its controls and a picture's mask discs draw white on black, and white words and glyphs sit on the accent's fill (today's date, the palette's badge, the date picker's chosen day), as the GPUI app's do; on a status colour's fill they take `chrome::ink_on`'s white or black. Words in the accent are `accent_text`, never the accent's fill.
- **Overlays.** Kit overlays (a Select's or Combobox's list, a PopupList) and our menus over the call bar build into a `floating: &mut Vec<El>` the caller hands down, mounted last over the window (`view::root`, `call::window::root`). It runs through `threads::chat_area`, `transcript::view` and `composer::view`, through `topbar::view` to `calendar::toolbar::trail`, into `settings::page` and into `call::view::view`. A layer (`layers.rs`) is one full-window El; its own kit overlays go in as that El's last children (`Dialog::floating`). Each overlay closes through its own close: `Teams::dismiss_top_layer` for a layer (the calendar's menus and New event's pickers among them), `close_field_menu`, `close_mentions`, `cancel_new_custom_emoji`, `close_call_popover`.
- **Focus.** A kit button the composer's tools, the hover bar, jump to latest or the call bar sit on is built `chrome::keeps_focus(..)`: out of the Tab order, a press leaving the focused field focused, so Space never presses it after a click. `chrome::filled` buttons (Leave, Decline, Accept, the agent approval card's Deny and Allow) are never focusable. Rows stay out of the Tab order.

## Screens

| Screen | Now |
|---|---|
| Window shell | rune-kit's `SplitView` (`view.rs`): the sidebar a kit pane (`PaneState::new(SIDEBAR_W).range(220, 480).with_width(prefs.sidebar_w)`, padded 10 either side, on the sidebar's ground) beside the main card (8 pt frame, `toolbar_in_panel`); "Teams" and the kit `Loader` in `sidebar_header`, beside the kit's toggle `in_header`, so the list lists as many chats as before (critique 5, the `default` still); the width kept in prefs.json from the poll whenever it differs and no drag is on (a drag of the grip, a double-click back to 280, the settings page's edge; critique 11); dragging past half the narrowest folds it; no titlebar inset off macOS; the settings page drawn over the window, the chat sidebar mounted, inert and at its scroll offset under it (critique 4, `p1_gaps`); an observer's status bar on the window's ground under the card |
| Sidebar rows, sections, drag | Ours (gap G9) on the Kit's washes (`Kit::interactive`), the open chat on the pressed fill, `ui`/`ui_medium` titles, `text_xsmall` previews, `small` tnum ages in `text_faint`, the 7 pt accent dot, radius `md`, no pointer cursor; the drag ghost lifted as a kit `SidebarRow` is (the pressed wash over the sidebar's ground, `elevation.raised`); Calendar and Recordings kit `SidebarRow`s (`select_only`); the filter a plain kit `TextInput` on deadbolt's quiet ground (Ctrl E as a `Keybind` while empty and unfocused, the kit's clear while filtering, its keys and field menu kept); New chat, the bell (its unread dot), Settings kit `IconButton`s with tooltips and shortcuts (`shortcuts.rs`); my avatar a button labelled "Your status" |
| Top bar | A kit `Toolbar` in the card's band: the title and what is beside it leading (Call, Add people kit `IconButton`s; Files and the member count kit ghost `Button`s, the count labelled "N members"; a running meeting's Join a kit Submit `Button`; the kit `Loader` while a load runs); the calendar's controls either side of its title; Activity's tabs a kit `SegmentedControl` in the centre slot and Mark all as read a kit `Button` trailing |
| Menus (row, channel, team, snooze, presence, members, field) | Ours: `chrome`'s kit-style rows (28 pt, washes, `menu_check`, separators, headings, the kit's `caret_right`; two-line rows 40 pt; Sign out in the danger ink) placed by `menus::popover`, each closed by its own close (`Teams::dismiss_top_layer`, `close_field_menu`); the members' remove a kit `IconButton`; the status message a kit `TextInput` |
| Dialogs (rename, new section, add member, duration, org) | `chrome::Dialog` (key `rename`, `new-section`, `add-member`, `duration`, `org-modal`): kit `TextInput` fields, kit Cancel (ghost) and Submit buttons in a footer row (`menus::dialogs::actions`); the history choices and stepper, the status and duration chips ours on the Kit's tokens; the org view's tabs a kit `SegmentedControl`, its nav and pager kit `IconButton`s, View profile a kit outline `Button` |
| Activity view, alerts, stack | The feed, Unread and Alerts rows on the Kit's washes and type (no pointer cursor); the stack's cards on the first layer, lit under the pointer; Snooze, Join (Submit) and Dismiss kit buttons |
| Person's card | The kit's raised surface (glass while on), arriving from its avatar (`chrome::raised_in`); Chat and Org kit ghost `Button`s; Copy email a kit `IconButton` |
| Notice | `chrome::notice_pill` (deadbolt's status pill) with the kit's close, rising on the row it rides in on and leaving the way it came, by its close or when its eight seconds are up |
| Palette | Ours on `chrome::overlay` over the scrim (blurred only with glass): a plain kit `TextInput` after a kit `Badge` crumb, rows lit on `layer_03` as deadbolt's, shortcuts as `Keybind`s (`shortcuts::keys_of`), the foot's keys as `Keybind`s |
| MCP approval card | Ours on the floating surface (glass while on): Deny and Allow `chrome::filled` red and green (their words black or white, whichever reads on the fill), neither focusable, so no Tab, Space or Return reaches Allow and only a pointer press answers (critique 8, `m6_mcp`) |
| Transcript, bubbles, receipts | Ours on Kit tokens: bubbles, cards and dividers on the Kit's layers, their shapes the GPUI app's (12 pt bubbles); links, mentions, the New messages divider, Seen, the reply card's rule, a forward's lit line and the replies pill in the accent's ink (`accent_text`), a file's icon in `icon_accent`; the replies pill and a file chip lit as the kit's rows; code coloured by `SyntaxTheme::from_kit`, its Copy the kit's small ghost Button; the thread's Follow (pressed in while followed) and Close the kit's ghost buttons; jump to latest the kit's neutral IconButton; a reaction chip the first layer edged in `border_focus` when ours, its count a RollingText |
| Message, link and picture menus | Ours on Kit tokens: `chrome::menu`, `menu_item`, `menu_separator`; the message menu's quick reactions a row of 28 pt cells and Delete message in the danger ink (rune-kit's Menu has neither); placed by `menus::popover`, as every menu of ours |
| Lightbox | Ours: the dark and the picture fade in on the overlay spring, no rise; its picture's menu `chrome::menu` |
| Composer | rune's `text_input` (gap G8) in a box on the Kit's first layer, `border_base`, `radius.xl`, `elevation.floating` (the glass recipe while glass is on); Send the kit's Submit IconButton (ExtraLarge, dimmed with nothing to send), GIF a muted ghost Button, emoji and attach muted ghost IconButtons (pressed in while their picker is open), the reply bar's cancel, the toast's Retry and close, all `keeps_focus`; mentions a kit PopupList into `floating`, anchored to the pane's own box, closing on Escape or a press off it (`close_mentions`, the box keeping the keyboard); the toast `chrome::notice_pill`; the staged attachments' mask and remove discs ours (no kit button for over a picture), keeping the keyboard, their tooltips the GPUI app's texts |
| Drop zone, upload card | Ours on Kit tokens: a dashed `bg_accent` frame over a first-layer card under the floating elevation; a file going up shows rune-kit's Progress (`transcript::parts::uploading`) |
| Emoji, GIF pickers, who reacted, Seen by | Ours (gap G6) on `reactions::popup::surface` (the kit's raised popover recipe, the glass while glass is on); the pickers' searches the kit's plain TextInput, their cells and the hover bar's offered reactions lit as the kit's rows |
| New custom emoji dialog | `chrome::Dialog` closed by `cancel_new_custom_emoji` (Escape, Close, Cancel, a press off it), which refuses while its emoji is on its way; its name the kit's TextInput, Cancel and Add (Submit, disabled while it goes) kit Buttons |
| Call surface, bar, pre-join, incoming | A kit `SplitView` in either window (`call::view`): the title and clock in its 48 pt band (it drags the window), the stage and the bar in its rounded card, the side panel its inspector. Bar: mute, camera, share, react, Notes and Chat are kit ghost `IconButton`s (36 pt, the pressed fill while on, tooltips kept with the shortcut's keys after them), People a kit `Button` drawing the count, the chevrons narrowed kit buttons, all `chrome::keeps_focus` (out of the Tab order; Space after a click never presses one). The muted microphone is a red stand-in on the danger tint, edge and glyph; Leave `chrome::filled(Danger)` with its label; the chat's unseen count ours in the danger colour. The bar's menus are ours (`chrome::menu` rows with the kit's trailing check and its menu motion) in the window's floating layer, the camera preview and reactions on `chrome::raised`; none modal (Mute still mutes under an open one); each closes through `Teams::close_call_popover` on a press off it and on Escape (`call_key`). Pre-join: our dialog on the overlay surface with `chrome::Dialog`'s header, kit `Switch`es (the off glyph red), kit `Select`s for the devices and background (by label, a shared name told apart by " (2)"), Cancel and Join now kit `Button`s (Ghost, Submit); over the main window under the Kit's scrim, in the meeting window on its canvas (the GPUI app's). Incoming card on the floating surface, Decline and Accept `chrome::filled` red and green, coming down from the top. Tiles on the deep ground, names white over video |
| Meeting window | The same call surface as the main window's cover: one layout, the kit's. Each window holds the side panel in a `PaneState` of its own (`call::window::Here`, as the kit reaches a pane through a `fn(&mut Teams) -> &mut PaneState`, which can't borrow through the shared model's guard), kept with `call.ui.side` and `panel_w` by `Teams::sync_call_pane` in every poll and as a switch, a call beginning or ending changes them: a drag widens the panel in its window alone (`write_here`), the width it ends at (or a double click's reset to 380) is kept as a setting on the next poll (the call's 50 ms tick) and told to the other window, a drag past half the narrowest (150) closes the panel. Accepted: the stage loses about 5 pt of height and 10 to 18 pt of width to the band, frame and card edges; the side panel closes past half its minimum instead of stopping at 300 |
| Recordings, recap, video | Recording card: View recap (Submit) and Transcript (Outline) kit `Button`s, its thumbnail lit as kit rows are. Recap: our dialog as `chrome::Dialog` draws one but with a title whose names stay names (blurred in streamer mode), kit Large `Button`s, a kit `TextInput` search. Video over the window: `chrome::Dialog` with Open in browser and Download as kit `Button`s over the picture. Player buttons kit ghost `IconButton`s over the window, ours (white) on a card's dark strip; scrub and loudness ours (no Slider). Recordings view: Back and Transcribe kit `Button`s, a running transcription a kit `Progress` labelled with what it does, cards on the first layer |
| Matting setup (offer, downloading, failed) | `chrome::Dialog` (kept open on a press beside it; its buttons, Close and Escape close it through `close_layer`), the note as its description, kit Large `Button`s (Accept and download, Try again on Submit), a kit `Progress` for the download, the licence link in the accent's ink |
| Calendar | Toolbar: Today a kit `Button`, the arrows `IconButton`s, the views a kit `SegmentedControl` (Left and Right walk them), New a `Button`, Calendars an `IconButton` (its "Calendars" tooltip kept, pressed in while its menu shows); the order, the held ranges, today's tint and bar and the dimmed past days as the GPUI app has them. Grid, cards (their calendar's colour down the edge), all-day band and month ours on `Look`'s Kit tokens, in the GPUI app's type (`teams_model::calendar` sizes the cards' rows from it). Mini month: kit arrows over our days |
| Calendars menu, event menu | Ours on the Kit's floating surface (`chrome::menu`, `menu_row`, `menu_check`), hung by `calendar::menu_layer` over `menus::popover`; Delete event keeps its danger ink |
| Event flyout | Ours on `reactions::popup::surface` (the kit's raised popover recipe, glass while it is on), as the person's card, placed and brought in by `chrome::raised_in`; Join a kit `Submit` `Button`, Chat `Neutral`, the expand arrow an `IconButton` |
| Event dialog | `chrome::Dialog` (title the event's, scrambled in streamer mode), the answers kit `Button`s (the one given `Neutral` and ticked, the others `Outline`), Join, Chat and Copy link kit `Button`s; the details, invitation and tracking cards on `bg_base` edged in `border_muted`; capped at 720 points on its body |
| New event | `chrome::Dialog` kept open by a press beside it; Event/Series a `SegmentedControl` (Series opens how it repeats); Show as, Reminder, Category, Sensitivity, Attendance, Calendar, the time and the preview's day kit `Button`/`IconButton` menu triggers (pressed in while their picker shows); Send/Save a `Submit` `Button` whose label rolls to "Sending…"; title, attendee and location fields kit `TextInput`s, the description a `TextArea` growing from five lines to twenty; Teams meeting and All day kit `Switch`es; attendees suggested in a kit `PopupList`; Scheduler's Back, Options, date and times kit `Button`s, its suggestion arrows `IconButton`s. Pickers ours (`chrome::menu` rows with the kit's tick, kit `Switch`es on their toggle rows, our month of days), the free/busy sheet and the day's preview ours on tokens |
| Settings | hokum's look: the pages a kit `Sidebar` of `SidebarRow`s under a kit `TextInput` search, Back a `GhostMuted` `Button`; the page a 560 point column on the Kit's page under a 20 point title, its rows hokum's `section`/`setting` (bordered `bg_base` cards, 12 round), every switch a kit `Switch` on a row a press anywhere flips; the "not saved" note deadbolt's neutral banner; Agents' Remove a kit `Danger` `Button`. Appearance: the Theme section's tiles (OpenCode first, then T3 Code's palettes, then imported themes, each a light and a dark orb, the chosen ringed in the Kit's text), Add theme a kit `Button`, and System/Light/Dark a kit `SegmentedControl`; Interface (Glass switch, glass opacity, contrast) and Typography (both kit `Combobox`es). The sliders ours on the Kit's tokens (hokum's slider). Add theme: `chrome::Dialog` with kit buttons and a `TextInput` |
| Text and sheet viewers | `chrome::Dialog` (the file's name and Close in its header), Open in browser or Edit in browser and Download kit `Button`s with Copy in a row over the content (no header slots, G14); sheet tabs a kit `SegmentedControl`; cells on the table tokens |
| File cards | On the Kit's first layer, lit as kit rows; Save to Downloads a kit `IconButton` (its tooltip kept). A file still going up is the transcript's upload card with a kit `Progress` (`transcript::parts::uploading`) |
| Files tab | The path's folders above the open one small `GhostMuted` kit `Button`s (the channel's name scrambled in streamer mode), the open one words; entries lit as kit rows |

## Keyboard

Window keys go through `shell::on_key`, so they work with focus on a button or nowhere. Overlays take keys first; each closes through its own close. Focus set from state lands a frame late: tests run a frame between the key that moves focus and typing.

| Key | Does | New with the kit look |
|---|---|---|
| typing | into the composer, or the filter when it has focus | |
| Enter, Shift+Enter (composer) | send; new line | |
| Up (empty composer) | edit our last message | |
| Ctrl+B, Ctrl+I, Ctrl+U, Ctrl+Shift+S (composer) | bold, italic, underline, strike | |
| Up, Down, Enter, Tab, Escape (mention list) | move, pick, close; the list takes no keyboard (rune-kit's PopupList), the pointer over a row chooses it and a press off the list closes it with the box still typing | a press off closes it |
| A press on Send, a composer tool, the reply bar's cancel, the toast's buttons, the hover bar, jump to latest, a code block's Copy, the thread's Follow or Close | does what it does; the composer keeps the keyboard and nothing joins the Tab order (`chrome::keeps_focus`, `tests/app/focus_composer.rs`) | guarded |
| Alt+Up, Alt+Down | the chat above or below | |
| Ctrl+E | focus the filter, reopening a folded sidebar on its spring | |
| Up, Down, Enter, Escape (filter) | walk matches, open one, clear then leave | |
| Ctrl+K, Ctrl+N | search palette; new chat | |
| Ctrl+1, Ctrl+2, Ctrl+4, Ctrl+, | Activity, chat, calendar, Settings | |
| Ctrl+Shift+B | fold or unfold the sidebar (`is_sidebar_toggle`, from the composer too) | yes |
| Escape | one thing closes, in `escape.rs`'s order | |
| Space (no field focused) | play or pause the last video; never a call-bar button pressed by the pointer (`keeps_focus`, `labels_call`) | guarded |
| Space (a settings switch or kit button focused) | flips or presses it | yes |
| Tab, Shift+Tab | walk the kit controls (the sidebar's toggle, filter, bell, New chat and Settings, the top bar's buttons, dialog fields and buttons, settings switches); the chat and nav rows, the composer's tools, the call bar and the agent approval card's buttons stay out of it | yes |
| Up, Down, Home, End, Enter (our menus) | as the GPUI app's | |
| Left, Right (a segmented control focused: Activity's tabs, the org view's, the calendar's views, Appearance, Event/Series, sheet tabs) | the next segment, chosen as it is reached (kit `SegmentedControl`) | yes |
| Up, Down (settings pages focused) | the next page, shown as it is reached (kit `Sidebar`) | yes |
| Shift+F10, Menu key | not wired: the rows are out of the Tab order and the field menu opens from the pointer | |
| Escape (New event) | closes an open picker, then the form | |
| Enter (attendee field) | invites the first suggestion; the list never takes the keyboard (kit `PopupList`) | |
| any key (agent approval card showing) | none answers it: Allow and Deny are out of the Tab order and never focused, a pointer press only (`m6_mcp`) | yes |
| Ctrl+Shift+M, Ctrl+Shift+O, Ctrl+Shift+H (in a call) | mute, camera, hang up; shown in the Mute, camera and Leave tooltips ("Mute  Ctrl+Shift+M"); the bar's buttons are out of the Tab order, so these are its keyboard | tooltips (`labels_call`) |
| Escape (a call bar menu open, no layer or palette over it) | closes the menu (`call_key`), the call going on | yes (`labels_call`) |
| Tab, Space, Enter (pre-join) | walk and toggle its switches and selects; Enter joins from anywhere on it but an open list | switches and selects |

## Motion

Rules (deadbolt's): what the hand does at speed is instant; motion only where something moves; no hover fades or pointer cursors on rows and buttons; overlays use the kit's motion; under reduced motion rune keeps only fades.

| Change | Who causes it | Motion |
|---|---|---|
| Open a chat, switch view (nav rows, the bell, shortcuts, Activity's tabs) or settings page, filter | user | instant (`motion_shell`) |
| Calendar step (arrows, Today), view | user | instant; a segmented control's indicator slides on `k.motion.control` |
| Theme or appearance change | user | instant, the whole window in one frame |
| A chat moves to the top on a new message | agent | slides from where it was drawn (rune 9802277, since the 8ea2c07 bump) |
| Sidebar fold (toggle, Ctrl+Shift+B, Ctrl+E) | user | `SplitView`'s pane on the kit's disclosure spring (0.3 s), contents fading on the tail; a drag follows the pointer. The Panel animations setting is gone (its field kept typed for the GPUI app) |
| Thread panel opens | user | the kit's disclosure spring, as the sidebar's pane |
| Call side panel opens, closes, resizes | user | the call shell's inspector on the kit's disclosure spring; a drag follows the pointer |
| Menus (row, channel, team, snooze, presence, members, field, message, link, picture; the calendar's and New event's pickers through `calendar::menu_layer`; the call bar's) | user | the kit's: whole on the next frame, fading out over 0.25 s when dismissed (Escape, a press off it) and, as a kit `MenuItem` leaves to its handler, after a choice; a sidebar row's menu takes it at once with its choice's change (`Tx::instant`) |
| Raised popovers (emoji and GIF pickers, who reacted, Seen by, the person's card, the event flyout, the camera preview and reactions over the call bar, all on `reactions::popup::surface`) | user, pointer | `chrome::raised_in` (`reactions::popup::raised_at`, `popup::entrance` for one placed in its row): fade and 0.96 scale from the anchor on `k.motion.overlay`; the hover lists none in their instant window |
| Dialogs (rename, new section, add member, duration, org, event, New event, Add theme, viewers, matting setup, the video over the window) | user | `chrome::Dialog`: scrim and panel fade on `k.motion.overlay`, no rise |
| Pre-join, recap | user | the ground and panel fade on `k.motion.overlay`, as `chrome::Dialog`'s |
| Lightbox | user | fades in on `k.motion.overlay`, no rise; goes at once |
| Palette | user | at once, as deadbolt's ⌘K |
| Notice | app, agent | `chrome::notice_pill`: rises 12 pt with a fade, and leaves the way it came, by its close or when its time is up |
| Composer toast | app | rises 12 pt with a fade, its row carrying the pill's rise (a child mounted with its parent rides it in) |
| Incoming call card | agent | comes down 12 pt from the top with a fade on `k.motion.overlay`, leaves the same way |
| A call reaction sent | user | rises 12 pt with a fade (`chrome::rise`) over the stage's corner, gone after three seconds |
| Jump to latest | scroll | fades in where it shows on `k.motion.overlay` |
| Jump flash | user | lit at once, fades linearly over 1.6 s (`Transition::none`) |
| A reaction's count | user, agent | its digits roll (RollingText, keyed by pane, message and reaction) |
| Send to Sending… (New event) | user | the label rolls (`Button::rolling`) |
| Settings switch, New event switches | user | the kit switch's knob on `k.motion.control`; the setting applies at once |
| Call bar toggles (mute, camera, share) | user | the glyph and fill change in place, at once |
| Spinner | app | the kit `Loader` (`sidebar::loader`) or `motion::spinner` (the Files tab) turns; under reduced motion `motion::spinner` breathes instead (rune stills loops, the kit's Loader too) |

## Rune gaps

Each stand-in names what rune-kit lacks and the upstream ask. At every bump this list is reread, and a stand-in the kit now covers is swapped for the kit component in its own commit. rune and rune-kit are not patched here (vendor or fork is the user's call). G numbers are kit-plan.md §9's.

| Stand-in | What rune-kit lacks | Upstream ask |
|---|---|---|
| Our menus: `chrome::menu`, `menu_row`, `menu_item`, `menu_check`, `menu_separator`, `menu_heading`, placed by `menus::popover` and `menus::submenu` (row, channel, team, snooze, presence, members, field, message, link, picture), and `calendar::menu_layer` over it (Calendars, an event's, New event's pickers), over a transparent backdrop that closes them on the press's way down | `MenuItem` takes no app key (positional, G1); no destructive item (G2); submenus open only from state, with no hover or Right arrow (G3); the scrim closes on a primary press only (G4); no custom row (G5); `rune_kit::Menu`'s placement and fade (`menu_anchor`) are crate-private | Key setters, `MenuItem::danger`, hover-open submenus, secondary-press dismissal, `MenuEntry::Custom(El)`, a public `menu_anchor` |
| Custom menu rows: the message menu's quick reactions, the presence menu's header and status field, the members' rows; Delete message, Delete event and Sign out in the danger ink | No custom row (G5), no destructive item (G2) | As above |
| The call bar's menus (`call::popovers`): ours on `chrome::menu`, not modal | A kit `Menu` is modal: the bar under it would take no presses (Mute pressed under an open menu would only close it), besides G1 to G5 | A non-modal menu option |
| `chrome::Dialog` (every dialog), its actions in a row in the body (New event, the viewers, the event dialog), its height capped on the body (the org view at the window less its head, the event dialog at 720 pt less its 50 pt header) | No header slots or footer, no height cap with a scrolling body (G14); builds nothing until `.open(true)` and without `on_close` | Header and footer slots, `max_h` with a scroll body |
| The pre-join screen's frame (`call::prejoin::view`) and the recap's (`recap::view`): ours as `chrome::Dialog` draws one | A dialog can't take a ground of its own (the meeting window's canvas, where the screen is all the window shows) or a title that isn't words (the recap's names blurred in streamer mode, G16); `chrome::Dialog` copies the kit's | El titles and a ground on the kit `Dialog` (then on `chrome::Dialog`) |
| `chrome::raised`, `raised_in` and `reactions::popup::surface`, `raised_at`, `entrance` (emoji and GIF pickers, who reacted, Seen by, the person's card, the event flyout, the call's camera preview and reactions) | Popover and HoverCard clamp to 200 to 320 pt and anchor only to a trigger they wrap, with no hover hooks (G6); `raised` and `anchor_at` are crate-private (G7); a popup placed in its row (Seen by) has no anchored entrance | `anchor(key)`, `max_width`, hover hooks, a public raised surface and entrance |
| `reactions::popup::picker_backdrop` (the pickers) | No popover backdrop that closes on the press itself for an overlay of ours | Comes with the asks above |
| `chrome::notice_pill` (notices, the composer toast) | `Toast` has no timer or placement but bottom-right, its title truncates, its actions are unkeyed and its close unfocusable (G15) | Placement, keyed actions |
| `chrome::filled` (Leave, Decline, Accept; the agent approval card's Deny and Allow) | No filled danger or success Button (G13) | Variants |
| The muted microphone (`call::view::muted_button`): the danger tint, edge and glyph with the kit's hover and press, 36 pt as the bar's kit buttons | `IconButton` has no danger tone (G13) | A danger `IconButton` variant |
| The call chat's unseen count, ours in the danger colour | `Badge` has no danger variant (G13) | A danger `Badge` |
| The call bar's chevrons: kit ghost `IconButton`s narrowed to 22 pt | No split button | A split button (a primary press and a menu chevron) |
| `chrome::keeps_focus` | Button and IconButton focus on a pointer press; `preserve_focus_on_press` covers only unfocusable targets | A builder option for buttons that never take focus |
| `close_mentions` refocusing the box | PopupList's scrim takes the press that closes it, which rune counts as a press off the focused field | A scrim that keeps focus (`preserve_focus_on_press`) |
| The staged attachments' mask and remove discs; the video player's controls on a card's dark strip (white whatever the theme) | No icon button over a picture or media (light on dark) | An on-media variant of `IconButton` |
| Glass (`chrome::floating`, `overlay`, the scrims' blur, the composer's frame while glass is on) | No glass token in the Kit | None: glass is ours by the user's decision |
| Settings' theme tiles and their orbs | No theme gallery; hokum draws its tiles too | Not asked |
| `scrollbar.rs` overlay scrollbars, `autoscroll.rs` | No scrollbar or middle-click autoscroll (G12) | An overlay scrollbar |
| Sliders (glass opacity, contrast, video scrub and volume), the mini month and New event's month of days | No Slider or date picker (G12) | Slider, then date picker |
| The status and duration chips, the add-member history choices and stepper, the palette's removable people chips, the reaction chips, the hover bar's offered reactions and the emoji grid's cells | No toggle chip, removable chip, number stepper, toolbar group or grid; `RadioItem`'s label is a String (G12) | A toggle chip, a stepper, El labels on radio items |
| Composer `text_input` in our box | TextArea has no paste hook or strike decoration (G8) | `on_paste`, strike spans |
| Our sidebar rows | `SidebarRow`'s avatar is 16 pt and its subtitle a String; `Sidebar::virtual_rows` hides `virtual_rows_version` and `on_visible_rows` (G9) | A sized avatar slot, an El subtitle |
| `sidebar_drag.rs` | `Reorder` handles one equal-height list by index (G10) | Not asked |
| The sidebar's width saved from the poll once it differs and `is_resizing()` is false (`Teams::sidebar_poll`, which asks for a wake while a drag is on); the call side panel's on the poll after a drag or a double click (`Teams::sync_call_pane`) | No resize-end callback on `PaneState` or `SplitView` (G11), and a double-click reset isn't a drag | `on_resize_end`, or a width-changed callback |
| Segments reached by their label, or by place (`activity-tabs/segment2`): Activity's tabs (their counts plain words), the org view's, the calendar's views, Appearance, Event/Series, sheet tabs | `SegmentedControl` labels are Strings and its segments keyed by place (G1), so a count can't roll (`RollingText`) | Segment keys, an El label |
| Devices and the camera background chosen by label (Settings > Calls, the pre-join), a shared name told apart by " (2)" | `Select` chooses by label (G19) | Option ids |
| New event's time lists as our menu rows | `Select` brings its own trigger and chooses by label (G19); the GPUI app opens the times from the when line, the end's with how long the meeting would be | A `Select` opened from an outside trigger, option ids |
| Names in kit labels scrambled, not blurred (the event dialog's title, attendee suggestions, the Files path, the New event calendar, the mention list) | Kit labels are Strings (G16) | El labels on MenuItem, Dialog and PopupItem |
| `motion::spinner`'s breath under reduced motion | Loader and Spinner stand still under reduced motion (G17) | Reduced-motion breathing |
| The toolbar band under the system frame; no titlebar inset off macOS (`view.rs`) | `Chrome` and `titlebar_inset` do nothing off macOS (G20), and `Cx::titlebar_inset` reports the headless traffic lights' inset (67 pt) for a window of a multi-window app off macOS (rune `desktop.rs:139`) | rune patch S6; report 0 off macOS |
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

A set's own noise, which differs between two runs of the same binary: a staged picture's made-up name (`composer`, `composer-plain`), a failed send's clock time (`composer-failed`, `upload`) and a playing video's frame (`call-video`). The reference sets are `kit-z` (OpenCode), `kit-z-t3` (T3 Chat) and `kit-z-imported` (the invented imported theme), taken once the kit look was whole; `post-theme*` are the same scenes before its components and stand-ins.

A window on the desktop, offline on the real cache and only on your own display and private bus:

```sh
env -u WAYLAND_DISPLAY DISPLAY=:98 dbus-run-session -- env RUNE_XDISPLAY=:98 scripts/rune-xshot.sh /tmp/x/shot.png 8 >/tmp/x/run.log 2>&1
```

Every process that could touch the shared files runs with `TEAMS_NO_PERSIST=1` (the scripts set it); networked runs take `/tmp/teams-live-run.lock` (rune-xshot does).
