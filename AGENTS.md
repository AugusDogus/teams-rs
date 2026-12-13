# AGENTS.md

Guidance for agents working on **teams-client**, a native Microsoft Teams client.
Use `ui-rune/` for new UI work. The root GPUI app is the fallback.

## Rune workflow

- Read `ui-rune/docs/app.md` for UI conventions, Rune-kit components and the
  upstream pin log. Shared code lives in `crates/`.
- Prefer styled Rune-kit controls and their default design. Use a headless
  primitive or custom control only for a specific requirement the styled
  component cannot meet. Document that gap in `ui-rune/docs/app.md` and
  revisit it when updating Rune.
- Build and test on the build machine with `scripts/remote-build.sh --rune`
  and `scripts/remote-build.sh --rune test`. The Rune workspace has its own
  lockfile and `ui-rune/target/`.
- Verify UI changes with Rune's headless runtime tests, scripted input, and
  fixture snapshots, for example `scripts/rune-snap.sh /tmp/teams-chat.png
  --scene chat`. Never drive the user's display for tests. For ordinary test
  runs against the user's account, set both `TEAMS_NO_PERSIST=1` and
  `TEAMS_OBSERVER=1`.
- For an authorized, supervised live check, use `scripts/rune-live-check.py`
  and a release built with `--no-default-features --features canary`. Close
  GPUI first. The check shares the account and live lock, keeps drafts and
  prefs in scratch storage, and allows writes only to Notes and a confirmed
  test group. See [the Rune guide](ui-rune/docs/app.md#guarded-live-check).
- For calls and meetings, start with `scripts/callharness/README.md`. The
  harness uses dedicated test accounts.
- `scripts/tear.sh` runs the window under tear
  (github.com/anomalyco/tear): its host, `ui-rune/examples/tear.rs`, lets
  tear pick what a reader does next in seeded orders against the headless
  window, check what must hold after every step, and cut a failure down to
  a few steps with a token that runs it again
  (`scripts/tear.sh --replay <token>`). A bug that needs an order of
  events or a window size is its to find: add the actions and the rule to
  the host before writing one more test at one size. See
  [the Rune guide](ui-rune/docs/app.md#tear).

## What this is

A native desktop app that talks directly to the Teams middle-tier REST/WS
APIs (same ones the web client uses). Auth is a captured MSAL refresh token that
mints per-resource access tokens. Design language follows
[Waku](https://github.com/egoist/waku) (GPL-3.0), so **this project is GPL-3.0**.

- `README.md` — user-facing overview + API surface.
- `API_NOTES.md` — exact endpoints, auth audiences, request/response shapes.

## GPUI fallback build & run

```sh
scripts/remote-build.sh --release
```

- **Building elsewhere:** `scripts/remote-build.sh [--release] [--bin …]`
  syncs the tree to a machine of yours over ssh, builds it in an Arch
  container there (`scripts/remote-build.Dockerfile`) and fetches the result
  into `target/<profile>/`. Name the machine in a git-ignored
  `.remote-build.env` (`TEAMS_BUILD_HOST`, `TEAMS_BUILD_DIR`). Run Cargo
  builds and tests on the build machine.
- **Nightly is required** (`rust-toolchain.toml` pins `nightly-2026-08-05`) —
  gpui uses unstable features. Don't "fix" this by downgrading.
- `gpui` and `gpui-component` are git deps pinned via `Cargo.lock`. They must
  resolve to the **same** zed commit or you get two incompatible `gpui` copies
  and baffling trait errors. If you touch these, keep the pins aligned and
  declare the `gpui` source the same way `gpui-component` does (see git history:
  "Scaffold GPUI app").

## Seeing the app (screenshots) — the important part

You usually can't just "look" at the window here. The session is GNOME/Wayland
on NVIDIA: GNOME denies both its screenshot D-Bus API and the freedesktop portal
non-interactively, ImageMagick's X grabber is policy-blocked, XWayland is
rootless (grabs come back empty), and gpui's `render_to_image` is test-only.

The working path is a throwaway **Xvfb** (a real framebuffer NVIDIA Vulkan still
presents to) grabbed with **ffmpeg**. Use the script:

```sh
scripts/shot.sh out.png [wait_secs]                 # default 13s wait
TEAMS_OPEN='19:...@unq.gbl.spaces' scripts/shot.sh out.png   # open a chat first
TEAMS_VIEW=calendar scripts/shot.sh out.png         # start on a view
```

Then `Read` the PNG. Requires `Xvfb` and `ffmpeg` (both installed). The script
runs the app on `:99`, waits for it to auth/load, grabs one frame, and exits.
It reuses a running Xvfb, so repeat shots are fast.

**Every headless instance must run with `TEAMS_NO_PERSIST=1`** (the scripts
set it). It shares `~/.cache/teams-client` with the user's running app, and
without it writes its own stale copy of `drafts.json` and `prefs.json` over
theirs: on 2026-09-25 a thread draft the user had already sent came back
that way. Never copy an old backup of those files over the live ones either.
Without it a copy is live: it waits up to 10 s for `~/.cache/teams-client/live.lock`
(`store::live_lock`), which the running app holds (its `teams.log` names the
lock and its pid once it has it), and then exits, saying why in `teams.log`
and, on Linux, in a desktop notification naming the copy that holds it (its
binary and pid). That goes to the session bus it was started with, so a
headless copy started without `TEAMS_NO_PERSIST=1` shows it on the user's
desktop unless `TEAMS_NO_NOTIFY=1` is set too, which leaves the log alone
saying why. With `TEAMS_NO_PERSIST=1`
the session is left alone too (rotated tokens stay in memory, Sign out is
refused, and with no `session.json` it exits rather than sign in), and it
logs to `teams-test.log` beside `teams.log`.

A test copy still writes to the service (it marks chats read, moves a
dragged calendar event). `TEAMS_OBSERVER=1` beside `TEAMS_NO_PERSIST=1`
makes it an observer: every write but the notes chat's is refused before
any request (`crates/core/src/api/gate.rs`), so a gesture can be tried on
real data. A refused calendar move goes back where it was and says so.

To get useful conversation ids for `TEAMS_OPEN`, read them from a live
`updates` response or the sidebar log.

## Shell gotcha that will bite you

**The interactive Bash tool's shell has broken job control** — a `cmd &` or
`nohup cmd &` frequently fails to launch and returns a confusing exit 1, and
`pgrep -f target/debug/teams` matches your *own* command line (false "alive"). Two
consequences:

- Put any backgrounding **inside a script file** (like `scripts/shot.sh`), where
  `&` works normally. Don't background long-lived processes from the tool shell.
- To launch something long-lived from the tool, use the tool's own
  `run_in_background` and read its task output file — don't rely on `&`.
- Redirects to `/tmp` from backgrounded tool-shell commands sometimes don't
  materialize; prefer the script-file approach.

## Verifying changes

1. Build and test on the build machine with `scripts/remote-build.sh`.
2. Verify UI changes using Rune's fixture snapshots or `scripts/shot.sh` for
   the GPUI fallback.
3. For auth changes, use the shared core tests first. The `probe` binary can
   exercise the read paths with a dedicated test account.

The signed-in session and login cookies live in `~/.config/teams-client/`.
Both are credentials. For an interactive Rune sign-in, set
`TEAMS_RUNE_SIGN_IN=1` when starting the live copy.

## Architecture

A cargo workspace; a change rebuilds only the crate it is in and those
built on it, so the backend is kept apart from the UI:

```
ui-rune/             Rune app (binary `teams-rune`; separate Cargo workspace)
src/                 GPUI fallback (binary `teams`; builds on core, model and call)
  main.rs            entry: load session or run login, start tokio + GPUI
  theme.rs           vendored Waku palette (Theme::current(cx) for colors)
  ui/
    app.rs           the GPUI UI (sidebar, transcript, composer, calendar)
  mcp.rs             the in-app MCP server
crates/core/         teams-core: the backend, nothing that draws
  src/lib.rs         crate root + shared constants (client id, resources, region)
  src/auth/          sign-in (embedded WebKitGTK), TokenManager, persisted session
  src/api/           TeamsClient (client.rs) and serde models (models.rs:
                     CSA=camelCase, chatsvc=lowercase, mind the casing), mail
  src/realtime/      Trouter WebSocket push (socket.io 0.9)
  src/notes/         meeting notes (Loop pages)
  src/util.rs        HTML->text + timestamp helpers
  src/store.rs       the on-disk cache and data dirs
crates/model/        teams-model: the UI model, nothing that draws (view models,
                     message HTML, sidebar rows); the app re-exports it by old names
crates/call/         teams-call: calls and media, recordings, transcripts
crates/probes/       headless checks (`cargo run --bin probe`, api-probe, ...)
crates/slimcv/       the official web client's camera segmentation: a port of its module in Rust, and the module on Wasmtime
crates/matting*/     the camera's person matting before it (and its NVIDIA helper)
```

The app, the model and the call crate name the backend's modules as
they always have (`crate::api`, `crate::store`): their crate roots bring them in with
`use teams_core::{api, ...}`.
### Emoji

Message HTML carries emoticons as `<span type="(key)" class="animated-emoticon-…">🙂</span>`;
the `type` key doubles as the asset id on the Teams CDN
(`…/personal-expressions/v2/assets/emoticons/{key}/default/20_f.png`).
A tenant's **custom emoji** (`customemoji/metadata`, id `<name>;<asyncgw
document id>`) go into a message as `:name:` in the composer, which the send
turns into the official `CustomEmoji` img tag; an incoming one draws from the
picker's cached art over `file://`. The picker's `+` cell makes a new one
(`create_custom_emoji`: asyncgw object readable by the tenant, the bytes, then
the metadata post). That upload path was written from the 2026-10-16 capture
and never exercised: don't test it, every test emoji is a real one for the
whole organization.
`process_message_html` rewrites those spans to `<img>` tags, which TextView
renders inline via gpui's remote-image support (requires the HTTP client set in
`main.rs` — and note the rustls ring-provider pin there). Reaction badges use
the bundled PNGs in `assets/emoji/`. The full shortcut→id→unicode mapping the
Teams client uses lives in `assets/emoji/shortcuts.tsv`, extracted from the CDN
metadata JSON (`personal-expressions/v1/metadata/…/en-us.json`, captured in the
HAR) — no need to reverse the Teams JS bundle; use it for a future emoji picker.
The catalog gives one glyph to several emoticons (👍 is the `yes` hand and the
`like` face). A glyph alone is the one the official client takes it for
(`GLYPH_MEANS` in `crates/model/src/html.rs`, from its own table), else the
catalog's first; another is said, in a composer's text only, by an invisible
variation selector after the glyph (`marked_glyph`), which the styler draws
with the glyph as one unit and the send turns into the emoticon's markup.
What the official client does with a message's emoji, read from its
code in the 2026-12-01 capture and Augie's own settings in the
2026-12-03 one (`~/.local/share/teams-har`): size and movement are two
rules. Size (`BigEmoticonPreprocessor`): an emoji is large only where
the message is one to three emoji and nothing else, no words, no other
picture, no table, no file or card, no line break before an emoji, and
not inside a forward. Movement (the emoticon picture component and its
CSS): every emoji of a message that has an animation, large or in a
line of words, plays it as it is drawn,
`maxEmoticonAnimationIterations` times (2 in Augie's tenant, 5 where
unset), and again under the pointer (to five); the `20_anim_f` sprites
are fetched for the small ones; none plays while the client is idle or
animations are turned off. Its newer per-trigger path
(`enableEmojiAnimationConfig`) is off for the tenant. Most emoji have no
animation: their sprite sheet is one frame (26 of 45 sampled from the
CDN on 2026-12-03: a pancake, a top hat, an arrow), which is why an
emoji in the official client often sits still.

Ours, since 2026-12-03, by Augie's word ("match the official client on
all of it", then "looping forever is better"): the size is the official
client's (`html::big_emoji`; a picture, a file or a card beside the
emoji is `vm.rs`'s to know), and every emoji that has an animation moves
wherever it is in a message, looping while the window is active, which
is ours (no count, so nothing to replay under the pointer). One to three
emoji alone on one line are a row of their own with no bubble
(`emoji_run`, the GIFs of `fetch_emoji_anim`, matted on the canvas);
every other emoji is an inline picture of the text, whose still address
the app lists with its animation's frames (`fetch_inline_emoji`: the
`20_anim_f` or `40_anim_f` sheet, kept on disk as `emojistrip-…`, cut
into frames with their alpha) in `gpui_component::text::InlineImages`
(`patches/gpui-component-inline-images.patch`), from which the renderer
draws it. An animated image wakes its view when its next frame is due,
not at every frame the display draws (`patches/zed-image-frame-timer.patch`):
measured in a test copy with one small emoji looping,
`GPUI_DRAW_TIMING=1` gave 21 draws a second at 4.9 ms each (about a
tenth of a core), where each of the display's frames had been drawn.
That copy's whole process took 78% of a core against 2% with nothing
moving, which is taken for the virtual display's presenting of each
frame and has not been measured on a real one. Before that day only a
message of nothing but one line of up to twelve emoji and no picture
moved, an emoji among words or beside a picture was still, and emoji
were large wherever the words were emoji alone. Seen in an observer
copy: a message of a picture and an emoji, the emoji small and moving.
Not done: a tenant's custom emoji keep their size and stillness, and a
reaction's badge is still.

Typing `:` and two letters in a composer lists the emoji they name
(`src/ui/app/emoji_complete.rs`: an emoticon's names are its shortcuts without
their brackets and its id without leading code points), and a `:name:` closed
by hand becomes its emoji; a custom emoji stays its `:name:`.

### Mentions

A mention is a name in the composer's text that the box's list of
mentioned people has (`composer_mentions`; `util::mention_spans` finds
each `@name`, the styler draws it as a chip and the send tags it). A chip
is T3 Code's since its pull request 25066: no box, a picture as tall as
the text and the name at medium weight, in a colour of its own. The
colour is its kind's (`Theme::chip`, `src/theme/chip.rs`): T3 Code's
accent for the kind (its table, `mention` for a person, `image` for a
picture's token) with only the lightness moved until it reads at 5:1 on
the canvas, the composer, a card and our own bubble, by its solver. Its
own tests of this are ported beside it (every built-in palette and every
kind on every surface with the hue kept, a medium-gray text, and a bubble
of the opposite shade of the canvas, which is left out of the solve). A
sent message's mention is drawn the same by the transcript's renderer
(`patches/gpui-component-mention-unboxed.patch`, the tone handed to it as
its `link_hover`); in a bubble of the opposite shade it takes the
bubble's text colour, as T3 Code's does (its link marked `#text`). One
that names you keeps a box, which is ours: T3 Code has no reader to tell
from the rest. Before 2026-12-01 a chip was T3 Code's older tinted,
outlined pill,
whose words T3 Code had measured under 4.5:1 on coloured themes. Picking
from the `@` list puts someone in it, and so does pasting: words pasted
with `@Julian Ashford` in them, or a first name only one person of the
chat has, mention those people (`mentions_named` in
`src/ui/app/composer.rs`, among the chat's own members). The list is
emptied by a send, so before 2026-12-01 pasted names tagged only whoever
had been picked into the same box earlier. The official client tags no
one from pasted text; this is ours.

### The stash

A message being written can be set aside and brought back later, in any
chat, as T3 Code's prompt stash does it (`teams_model::stash`,
`src/ui/app/stash.rs`; its `promptStashStore.ts`, `useComposerStash.ts`,
`ComposerStashBadge` and `ComposerStashMenu`). The shortcut
(`composer.stash`, Ctrl+S, in Settings' Keybindings) stashes the box's
words with its pictures, files and mentions and empties it; in an empty
box it brings the one stashed message back, or opens the list where there
is another number of them. A tab at the box's right shoulder says how
many are set aside and opens the list: a row a message (its words, what
it holds, how long ago, a cross that deletes it), the arrows and Enter,
Mod+Backspace to delete, Escape or a click elsewhere to close. A message
brought back goes after what the box already has, a blank line between,
its picture tokens counting on from the box's pictures. The stash holds
twenty, the oldest discarded for the twenty-first, and is kept in
`stash.json` in the cache directory with each entry's files in `stash/`
beside it (T3 Code re-encodes pictures into the browser's storage and
drops what does not fit; here they are kept whole). A message being
edited is not stashed, and a reply's banner stays with its chat. What
T3 Code's has and this does not: the tab's pulse as a message lands in
it. Seen 2026-12-02 in an observer copy, dark and light: stashing two,
the list, the arrows, Enter, Mod+Backspace, the tab, a row, the cross and
a click elsewhere, and a pasted picture and a file there and back. Not
seen: the tab beside a reply's banner, and the thread and meeting panes.

### Suggested drafts

Something outside the app can suggest a message for a chat, and the app
shows it where it would be sent: a *draft feed* (`teams_model::suggested`
has its JSON, version 1; `teams_core::draft_feed` its address, token and
requests; `src/ui/app/suggested.rs` the rest). The feed is asked every
ten seconds (its ETag sent back, so an unchanged list costs little; a
minute until 2026-12-03), and a
draft for the open chat stands over its box as a card: the feed's name,
the draft's title or first words, Insert and a cross. Insert puts it in
the box after what is there, to be read, changed and sent by hand;
emptied out of the box, or stashed, it is suggested again. The people
its words name with an `@` are tagged as pasted words' are
(`note_pasted_mentions`, among the chat's own members; before 2026-12-03
an inserted `@Miles Carrington` was words alone, and Augie's draft went
untagged). A channel's members are asked for as the channel opens, so a
draft inserted before they have come names no one. A draft's files
(`attachments`: a name and an address under the feed's own) are fetched
at Insert with the feed's token and staged as dropped ones are, a
picture set in the message after the words and any other file a card in
the box, under the names the feed gave; one file not had and nothing
goes in, the reason said (`fetch_suggested_files`, `Source::file`). The
token is sent to no address but one under the feed's
(`Source::file_url`), whatever the list names. A row says how many files
a draft has, and its words shown whole name them. (It was "Use"
until 2026-12-03, which Augie read as something that might send; its tip
says nothing is sent.) The cross is for good: the feed is told, and its
tip says so. The feed is told when one is
sent (`POST <feed>/<id>` with `{"status": "done"}`, after the send has
succeeded) or dismissed (`"dismissed"`). Which draft is in which box is
kept between runs (`suggested-in-box.json` in the cache directory, beside
the boxes' words in `drafts.json`), and at a run's first list a draft
whose words a box was left holding is taken for that box's
(`SuggestedDraft::box_holding`). Before 2026-12-03 it was kept in memory
alone: a draft inserted and not sent stood over its own words after a
restart (Augie's screenshot), and its send was not told to the feed.
Written from that report and its rule tested; not seen across a restart
of the app itself, a test copy keeping nothing. A draft that answers a message
(`reply_to`) goes in as a reply to it and only as one: where the message
is not loaded the transcript is taken back to it first (as to a
forward's original, eight pages at most) and the draft waits on its card
meanwhile; if the message is not reached the draft stays on its card and
a toast says why, and Insert once more puts it in as a new message, said
as such (`use_suggested`, `settle_suggested_reply`). A reply to a
channel's post goes in its thread's box, the thread opened for it, never
the channel's own, where it would be a new post
(`place_suggested_reply`); the feed names the post by `reply_to`, or
the thread whole as `conversation` (`<channel>;messageid=<post>`), and a
thread's pane shows the drafts that are its own (`SuggestedDraft::is_for`).
A `reply_to` that is a reply inside a thread is not found among the
channel's posts, and takes the not-reached path. Before that a reply
whose message was not on screen went in as a new message with nothing
said (the Mac Studio's orchestrator, 2026-12-02: most of Augie's drafts
are replies to messages of earlier in the day). No toast tells of a
draft: the sidebar's Drafts lists it and its chat's box carries it (one
did until 2026-12-03, and stood over the card it told of where the
draft's chat was on screen in another pane than the one last drawn;
Augie asked what it was for). Nothing is sent by the feed or for it, as
with every tool here.

A chat's one draft is offered in its empty box as T3 Code offers a
predicted prompt (`AppRoot::suggested_hint`, `ComposerView::set_hint`;
its `usePromptSuggestion.ts`, the placeholder and `placeholderSuffix` in
`ChatComposer.tsx`, Tab and Escape in `composerCommandKey.ts`): the
draft's words whole in the placeholder's place, wrapped, their
paragraphs kept, "⇥ Tab" after them; Tab puts the draft in the box as
Insert does, Escape puts the hint away until the app next starts (the
banner stays, the feed is told nothing). T3 Code's own has no limit of
length or lines and draws the words uncut over its whole editor; ours
are set where typed words would be (the field lies over their first
line, and they give the box its height, to sixteen lines). The hint is
offered only where nothing is half done: no reply or edit begun, nothing
staged, nothing on its way out; several drafts for a chat are a list,
and none is the hint. Nothing is in the box until Tab. A draft put in
(by Tab or Insert) is an edit of the box, so Ctrl+Z takes it out and the
hint comes back, and Redo puts it in again as the box's draft
(`prefill_undoable`, `suggested_back_in_box`); at first it went in as the
box's starting text, which cleared the history, and Augie could not undo
it (2026-12-03). T3 Code's Tab goes through its editor's `setContent`,
which its undo history keeps as far as its code shows; not run to see.
Files a draft brought stay staged when it is undone. For a few hours
of 2026-12-03 a chat's one draft went into its box unasked as the chat
opened (Augie: "why not just put that message in the composer
already?"), where Enter would send it and anything typed landed after
it; he proposed T3 Code's way the same day. A single draft's banner no
longer opens its words (the hint has them): its row goes to the message
a reply answers, and keeps Insert and the cross. The sidebar's Drafts
lists a draft that is in its box too, since it is still to be sent.
"⇥ Tab" stands in the words' own last line, after the last word, as
T3 Code's does (its suffix is an inline box after the placeholder's
text): the words are followed by letters that are not drawn and are as
wide as the chip, and the chip is drawn where they fell
(`hint_with_chip` in `src/ui/composer.rs`). Where it does not fit there
the last word goes to the next line with it, so it never stands alone
(T3 Code's own can); after a last word ending in a mark gpui would part
from it ("up?") it is a word of its own. Until 2026-12-03 it was a box
beside the words' box, and stood alone under them whenever they wrapped
(Augie's screenshot). Seen in a test copy, dark: a draft of four lines,
one ending in "?", one line, and two paragraphs.
Seen in an observer copy against the stand-in feed, dark and light: a
draft of several paragraphs as the hint, its words where Tab then put
them, a one-line one with the chip beside it, and Escape bringing the
placeholder back. Not seen: a reply or a thread's draft taken with Tab,
and the hint in the thread and meeting panes.

A draft its feed changes after it has gone into a box changes there
too (`take_changes_to_placed`, `SuggestedDraft::swapped_into`): the box
takes the new words in place of the ones it was given, what else was
typed staying, and a toast says so. The words each was given are kept
(`suggested-placed.json`), so that holds across a restart. Where those
words were edited by hand nothing is overwritten: a line over the box
says the draft has changed, shows it when pressed, and offers Replace
(all the box) or a cross (keep what is there). A draft put in its box by
a build that kept no such record is held against its words as they are
now. Before 2026-12-03 a box kept whatever it was first given: Augie's
"why didn't the draft update?", of one changed at Studio a minute after
it had gone into his box; the app had read the change nineteen seconds
after it was made and shown it nowhere. Seen against a stand-in feed
whose draft changed mid-run, in an observer copy: an untouched box
taking the new words with the toast, and an edited one keeping its own
under the line, the changed words shown and Replace putting them in.

A draft its feed withdraws while it is in a box (removed there, or
sent or dismissed from somewhere else) is taken out of the box
(`take_withdrawn`): its words, where they are still there as they were
put, with the reply it set, what else was typed staying, and a toast
says so. Where they were edited by hand, or no record of them was kept,
the box is left and a line over it says the draft was withdrawn, with
Clear and a cross. Before 2026-12-03 the box kept the words and the app
forgot whose they were (Augie: "why did you keep the draft to todd in
my composer?"); that draft's box had to be emptied by hand, the build
running then having already dropped its record. Seen against a stand-in
feed whose draft went away mid-run, in an observer copy: an untouched
box emptied with the toast, and an edited one left under the line, then
Clear.

The card is one banner over the box, pressed whole. A chat's one draft
shows its words whole under its row, in the same banner, at one press
(and the message it answers is gone to); several open as a list, as the
stash's tab opens the stash (`render_suggested_list`; the card says "+N
more"), the first draft's words already shown: a row a draft with its
own Insert and cross, closed by its head, Escape or a click elsewhere,
and by Insert. A card and a row say where the draft would go
(`suggested_kind`: "Reply", "New post" in a channel, "New message" in a
chat), and a row pressed shows the draft's words whole under it, drawn
as they would be sent; one that answers a message also takes the
transcript to that message and opens a post's thread
(`show_suggested_target`). The words stand on the banner itself, with
no frame of their own, and a reply's banner under a draft's has square
top corners so the two read as one panel (`render_composer_dock`). The
small tabs (who is typing, the stash's) stand on that panel's top edge,
clear of its corners and taking no height; left in the row under it,
the wide banner hung over a tab a quarter its width (Augie's screenshot,
2026-12-03: "weird and fucked up"). Until 2026-12-03 the words took three presses (card,
list, row) and sat in a box, in a row, under a head, over the reply's
banner, whose round corners left the card's sides hanging: Augie's
"looks like shit". A draft emptied out of the box by hand takes the
reply it set with it (`suggested_emptied`); the banner had stayed over
the empty box. Before 2026-12-03 a draft that
answered nothing did nothing when pressed and said nowhere that it was a
post of its own, and Augie pressed two such in a channel looking for
their thread; he did again once the row said "New post", so a channel's
draft that answers nothing says in a line over its words that it is a
new post with no thread yet, and where Insert puts it. Where to go is the sidebar's:
"Drafts", a section of its list over Pinned and folded as one
(`with_drafts` in `shell.rs`, `SideRow::Draft`), a row a chat with
drafts for it, drawn as a chat's row with its first draft's words where
the last message's would be and "+N" for the rest; it opens that chat,
at the message its one draft answers. It heads the list beside the
Activity feed too. Augie asked for these on 2026-12-03: the "+1 more"
had been words, then a button of its own, and Drafts a box over the list
that scrolled by itself, each of which he turned down.

A feed may also propose a change to a message already sent (its
`edits`, beside `drafts`: `SuggestedEdit`, `src/ui/app/suggested_edit.rs`;
the shape agreed with Larkspur Studio's own thread, 2026-12-03, and never
among the drafts, so a build that knows none cannot send one as a new
message). It is shown under the message, as Augie chose of three
layouts prototyped for him: "Suggested edit", the reason, a check and a
cross, then the proposed words whole with what is new in them marked
(`added_ranges`, a word diff of the two as plain words) and, where the
message names people, a line that they will be told again. The check
edits the message at once (his choice, over opening it to be confirmed)
as an edit by hand sends it: its quote, title, files and link previews
kept, its pictures after the words, the people it named tagged and any
of the chat the new words name; then the feed is told `done`. The cross
tells it `dismissed`. A proposal is shown only for a message of ours
that has no reaction and no reply (a later message quoting it, or a
post's replies in its thread): his rule, of a correction offered for a
message Elliot had already reacted to. One that becomes too late is
dismissed here and the feed told (`retire_late_edits`), and the check
looks again before it edits. The sidebar's Drafts lists its chat
("Edit: ..."), and the row goes to the message. Seen in an observer copy
against a stand-in feed, on throwaway notes since deleted: a proposal
under its message, the cross (the feed told), and the check (the message
changed, bold and all, the feed told). Not seen: the too-late rule, the
line about people named, a message with pictures, a channel's post or a
thread's reply, the sidebar's row going to the message, the light look,
and Larkspur Studio's own feed, which listed no edit yet.

What a feed is told of a draft, past its outcome (`draft_feed::Told`;
asked for by Larkspur Studio's thread and wanted by Augie, 2026-12-03, whose
agents are told what he changed in a draft before sending it): the
message it went out as, `sent_message_id`, which is the id the service
answers a post with (`sent_message_id` in `client.rs`: its
`OriginalArrivalTime`, the same number the transcript then has), so the
feed reads that message and does not look for one by the time; and a
note of his own, `feedback`. The note is typed in a line over the box of
the chat where a draft was just sent, or dismissed by its cross
(`src/ui/app/suggested_note.rs`): "Draft sent" or "Draft dismissed", a
field, "Send feedback" (Enter in the field), a cross (Escape). It is a
second report of the same outcome with the note, which Studio takes for
a draft it has closed; a failure is said with the words left in the
field. The line is a row of the drafts' own banner, over whatever else
is said there (the list stays open under it), goes by itself after a
minute with nothing typed, and is not replaced while it has words. Tab
does nothing in it: left alone, it moved the keyboard to the box under
it, and the rest of a note with Enter went to the chat as a message (a
test copy, the notes chat). Once a note is sent the keyboard goes back
to the box. Only what a feed takes is sent (an id of digits, a note of
1 to 5000 characters), since Studio refuses the whole report for one
bad field. A proposed edit dismissed or applied offers no note. Seen in
an observer copy against a stand-in feed, dark and light, on throwaway
notes since deleted: a draft dismissed from its card and from the list
with the note sent, a refusal (HTTP 500) and the second try, a draft
sent with its id (the one the push then named) and the line after it,
Tab, and Escape. Not seen: Studio's own feed taking a note, the line in
the thread and meeting panes, and a note longer than the limit.

A draft in its box keeps its files in step with the feed
(`keep_suggestion_files`, `settle_suggestion_files` in the Rune app's
`composer/suggested/mod.rs`, since 2026-12-11). Until then they were
fetched at Insert alone, and staged files are kept in memory alone, so:
a draft the feed gave its pictures after it had gone in kept none
(Augie, of five screenshots Studio attached a minute after the draft's
first words: "seems like the images aren't attached that I asked for"),
and after a restart a box held its draft's `[image N]` words with no
pictures behind them, which a send would have posted as those words.
Now, each time the feed is asked, the draft in the open chat's box is
held against what this run staged for it: with nothing staged and a
token for each picture in the words, the pictures go back behind their
tokens; with nothing staged and no tokens, they are set after the words
as Insert sets them; where the feed's files changed and the box is as
the draft was put, the draft goes in afresh; where the box was edited,
the line over it says the draft was updated and Replace brings words
and files both. A send pressed while files are being fetched waits and
says so. Files that cannot be had are said once and asked for again
every fifteen seconds. Seen in an observer copy of Augie's own account
against Studio's feed: the chat's box restored from disk with its five
pictures fetched back (nothing sent); and against a stand-in feed in
the notes chat: five pictures of 0.4 to 2.5 MB inserted, sent, and the
note deleted. The GPUI app has none of this.

The same morning's crash was the box pushed out of its pane: five
pictures in a narrow or short pane stand a row each, their banner grew
taller than the pane had room for, and the box under it went out under
the pane's foot. rune (fac59e4) goes down drawing a text field wholly
outside its clip: its spelling pass slices the text by the bytes of the
paragraphs shown, which are none, from past the text's end to 0 ("byte
range starts at 788 but ends at 0", read out of the core's memory; the
core's own trace is winit's teardown after the panic, `wl_proxy_destroy`
on a session-lock global). The banners over a box now give way to it
(`composer::view`'s `composer-banners`: they shrink and scroll, and the
composer is no taller than its pane), checked at seven window sizes that
went down before (`draft_feed.rs`). A panic is now written to the log
before the process goes (`main.rs`); that one left no line anywhere.

It went down again that afternoon with those changes in, eleven seconds
into a start: the box was in its pane, and the same slice failed. The
painter goes by the paragraphs in the part of the field on screen, and
there can be none with the field in view: the box came back from disk
with its draft's words, the feed's first answer staged the five
pictures, and at some heights of a narrow window what was left of the
field showed no paragraph (a test window 640 wide went down so at 547
and at 550 high, and at neither 544 nor 553; what size Augie's window
was is not known). So no layout of ours keeps that line from
being reached. For two hours the box ran no spelling pass at all
(43bb9bb1). rune had guarded the slice the day of our pin, 35 commits
after it ("guard empty visible clip band in paint_text_field", #3573),
and the app moved to 73e878f with spelling back on.
`a_restored_drafts_pictures_come_into_a_narrow_window_of_any_height_and_it_draws_on`
in `draft_feed.rs` is the afternoon's crash, and failed with its panic
at the old pin. The sweep by hand understated it: tear's first test
(`ui-rune/examples/tear.rs`, the same evening), built against the old
pin, went down in eleven seeds of eleven within a few dozen trials each,
at 720 by 562 and 560 by 547 too, at the step where the staged pictures
go (start, insert the draft, restart), with no files coming from the
feed at all.

The address and token are in Settings, Agents, kept as `draft-feed.url`
and `draft-feed.token` (0600) beside `session.json`;
`TEAMS_DRAFT_FEED_URL` and `TEAMS_DRAFT_FEED_TOKEN` stand in for them in a
test copy. The address is `https`, or `http` on this computer; the token
goes to it alone. It is generic by Augie's wish (2026-12-02: other people
should be able to build on it): Larkspur Studio's Needs you page is the first
feed, at `https://studio.larkspur.example/api/needs-you/feed`, its shape agreed with
the Mac Studio's orchestrator that day. A plugin runtime was weighed for
this and left for a second use to ask for (OpenCode's Rune client runs
Luau plugins, its terminal client psychoscript ones; see the notes on the
rune port).

Seen 2026-12-02 against a stand-in feed on this computer, in an observer
copy on the notes chat: the card, Use, the card back once the box was
emptied, dismiss (reported), the next draft, a send (reported as done; the
test message then deleted), the toast, Settings in dark and light, and a
refused token said there; and a draft that answers a message, which
set the reply's banner, went out as a reply and was reported. Against
Larkspur Studio's own feed that evening, in an observer copy: its six drafts
read and matched to their chats, the card over a chat with two, a
throwaway draft dismissed from its card and gone from the feed, and
"done" taken by Studio for another (posted by hand: nothing was sent to
anyone). Studio's feed lists chats and channels only (`19:` ids), so the
notes chat cannot be a draft's. A reply to a message eighty-five back in
the notes chat was set as a reply with the transcript taken to it, and
one to a message that does not exist was refused with its reason, then
put in as a new message by a second Use (the stand-in feed again; nothing
sent). The list and the sidebar's Drafts were seen 2026-12-03 the same
way: the card pressed open, a reply's row taking the transcript to its
message, Insert's tip, a reply inserted from the list, the list closed
by Escape and a click elsewhere, a draft dismissed from it, the section
over Pinned open and folded, and its row opening a chat. In a channel of
Augie's (an observer copy, so nothing could be written): a reply draft's
card pressed, which opened the post's thread with the card over the
thread's box, and Insert from the channel, which put the words in the
thread's box and left the channel's empty. Larkspur Studio's drafts carried
no `reply_to` that morning; by 09:40 three of its seven did (asked of the
Mac Studio's orchestrator). Files, the same day, against the stand-in
feed in the notes chat: a draft with a picture and a text file put in
the box with both, one whose file answered 404 and one whose file was
at another host both refused with the reason and the box left empty.
Studio's own feed had no draft with a file then (its agent had tried
one and removed it), so its files have not been fetched from here, and
no draft's file has been sent. Not
yet: a real draft inserted and sent from the app Augie runs, the list's
rows by the arrow keys (the stash's have them), and a chat's own row in
the sidebar says nothing of a draft waiting.

### Spelling

The composer underlines misspelled words (`crates/core/src/spell.rs`, drawn by
the styler in `src/ui/app/rich_composer.rs`, the right-click rows in
`src/ui/app/spelling.rs`). The word list is Chromium's en-US one, bundled in
`assets/spell` (what Discord and the official client check with, through
Electron), read by `spellbook`; nothing is downloaded. Added words go to
`dictionary.txt` in the data directory. The box's menu is built while the box
is being updated, so what a right-click was on is worked out at mouse down
(`note_composer_right_click`): reading the box in the menu builder panics.

### Followed threads

The threads of channels you follow are a stream of their own, `48:threads`
(`src/ui/app/follow.rs`): one row a thread, with its post's words, its last
reply and the read mark the lists go by. It is read as the app starts (the
official client reads it beside the activity feed's), when a push on it says
it changed, and on a reconnect. The sidebar lists a channel's threads that
are still going under it (`active_threads`: a reply in the last week, or one
unread; five at most). Beside the Activity feed the sidebar lists what is
unread alone, as the calendar has its agenda there (`unread_rows` in
`src/ui/app/shell.rs`): the chats with something unread or waiting on you,
then each team's such channels with every thread holding unread replies; a
row opens as it does in the full list, which comes back with it. A channel's
posts come without follow states, so the thread panel's Follow button goes
by this stream too (`following_thread`). `TEAMS_DEBUG_UNREAD_THREADS=<n>`
shows the newest n unread in a test copy, and `TEAMS_DEBUG_UNREAD_CHATS=<n>`
lists the first n chats as unread beside the feed.

### Accessibility tree

gpui gives each window an AccessKit adapter, which on Linux publishes to the
AT-SPI bus while the session's `org.a11y.Status` says `IsEnabled`
(`patches/zed-accesskit-unix.patch` takes accesskit_unix to 0.22.1 for this:
the pinned 0.21 waited for a property at-spi2-core no longer has). Only
elements given an id and a role are in the tree, named by their label;
`src/ui/a11y.rs` gives both in one call (`a11y_button`, `a11y_toggle`,
`a11y_fold`, `a11y_row`, `a11y_menu_item`, `a11y_message`), and one with an
`on_click` can be pressed through the tree. Named so far: the sidebar (the
strip, sections, chats, channels, threads, the foot's buttons), the top bar
and a chat's header, messages in both layouts (who, when and the words, worked
out only while the tree is read: `AppRoot::a11y_on`) with their bar, reactions
and thread line, the thread panel, the composer's buttons, every context
menu's rows (`menu::row` and its kin), the Activity rows, the calendar's
events, the recordings, the call bar. Not yet: a settings page's controls,
the event and new-event dialogs past Join and Close, the pickers (emoji, GIF,
people), search results, a call's tiles. A name is what the screen shows, so
a scrambled one under streamer mode. A named element hangs under the
nearest element around it that has a role too, so what holds others has one
(`a11y_group`, `a11y_list`, `a11y_toolbar`, `a11y_menu`): the strip, the
sidebar and its list, the top bar, the view shown (named by it, a chat by its
title) with its messages' list and message box, the thread panel, Settings,
and every menu (`menu::panel`, whose id is where it was asked for). Without
those everything hung off the window in one run. A place is in the window's
own coordinates, and what a list has scrolled out of view is still in it,
placed outside the window. Two named
elements with one id in a frame panic a debug build while the tree is read
(gpui's check; a release build drops the second), so give each its own id.
To look at it without touching the desktop's bus, run a test copy under
`dbus-run-session` with its own `XDG_RUNTIME_DIR`, set `IsEnabled` there,
start Xvfb and then `/usr/lib/at-spi2-registryd` by hand (that bus cannot
activate it without systemd), and walk it from `org.a11y.atspi.Registry`.

### Numbered lists

The composer's `1. ` lines go out as an `<ol>`, whose markup carries no
numbers: it counts from 1 wherever it is. So they are lists only where every
list they make shows the numbers typed (1, 2, 3, or every one typed 1);
where one would not, every numbered line of the message goes as the text
typed (`wrap_blocks`, `shown_as_typed` in `crates/core/src/util.rs`).
Numbered headings with lines between them had each gone out as a list of one
that read "1." (2026-11-23). The service keeps `<ol start="3">` and
`<li value="7">` as sent (`api-probe list-start`, the notes chat only);
whether the official client draws them is not known, so nothing sends them.
A received `start` is drawn and read (`patches/gpui-component-list-start.patch`,
`html_to_text`); an item's own `value` is not.

### Quotes

A message's `> ` lines go out as the official client's own Quote
formatting, a plain `<blockquote>` (a run of them one block, a line break
a line; `blocks` in `crates/core/src/util.rs`), and a blockquote read back
for an edit is `> ` lines again. An answer typed under each point of a
quoted list parts the quote there, which is what the official client
sends for the same (the fixture in `compose_tests`, from a message of its
own). A reply's quote (`itemtype` Reply) and a forward's are other
things, lifted out of the body before it is drawn.

Since 2026-12-09, in the Rune app, for Augie's way of answering a long
message point by point ("a way to make messages a different color ... so
it's easy to differentiate what's the original message and what our
answer is"): a quote is drawn in colours of its own, the accent down its
left over a wash of it and its words stepped back (`Look::quote_edge` and
its kin), in a message (`html_view::render`'s `quote`, whose shape is
still the official client's) and in the box as it is typed
(`composer::view`: rune's `LineFill` over each run of `quote_runs`, each
line's `>` drawn clear under the edge). Ctrl+Shift+9 (or Ctrl+Shift+.)
and the box's menu make the lines the selection touches a quote and take
it off again (`toggle_quote`, one undo step). Words copied out of a
message here (a selection's copy, the menu's Copy and Copy message:
`TranscriptUi::copied`) and pasted into a box go in as a quote on lines
of their own when they read as one (`reads_as_quote`: more than one
line, or six words; a link or a name copied to be used is pasted as it
is), and one undo leaves them as pasted. Words copied in another app
are pasted as they are: the toggle quotes them. Checked by
`ui-rune/tests/app/quotes.rs` and the `quotes` scene, dark, light, both
layouts and a palette. Not done: the GPUI app's box draws no quote, and
its quotes keep the grey. Not seen: the official client drawing a
message sent this way since the colours changed (the markup sent has not
changed).

A reply's own quote (the card over a reply) is sent as the official
client sends it since 2026-12-10, when Augie's reply to Henry's
screenshots showed in the official client as a bare name with no time
or picture: the quote of a message with no words is the camera the
official client writes (`ReplyTo::preview_of`, `QUOTED_PICTURE`; a
file's name for files alone, which is ours, its quote of a file not
seen), and every reply goes with `qtdMsgs` naming the message quoted
(`util::quoted_messages`, added to a post's and an edit's properties by
`post_message_to` and `edit_properties`), which the service checks and
answers with `validationResult: Valid` and `hasValidMsgReferences`.
Without it the official client marks the card unverified; with an empty
preview besides, it drops the time. Held against the official web
client's own reply to a picture among the test accounts, and seen there
beside it (`api-probe note-html`, a fourth word a file of properties).

### Answers in red, under the points of a list

2026-12-10, the day after the quotes: Augie saw a draft that answered
Julian's nested checklist with `> ` quotes in the official client and
turned the quotes down for this ("the reply is actually for the NEXT
quote instead of the one above it ... This is why I wanted to use red
text"; the nesting was lost too). What an answer under a list is now, in
the box's text and in a feed's draft:

- `==words==` are red: sent as `<span style="color:#B6424C">`, which is
  what the official client's font colour writes (his own test message of
  that morning), at a word's edge only, so `a == b` stays as typed
  (`marks` and `RED` in `crates/core/src/util.rs`). Ctrl+Shift+R wraps the
  selection. The Rune app draws that red, and no other font colour, in
  the theme's red, in a message, in the box and in a draft's preview; it
  is no forced colour (no note, and Remove leaves it). The GPUI app sends
  it and does not draw it.
- A line right under a list item and indented past the item's marker is
  more of that item (`blocks`): the list goes on, so its numbers and
  nesting stay whole, and the line is drawn under its item. Read back
  for an edit it is indented again.
- A line's indent is kept on send as non-breaking spaces (paragraphs and
  quotes), so numbered lines that go as the text typed keep their
  nesting.
- A draft's preview is drawn as it would be sent (`suggested::view`'s
  `preview`), not as the text typed.

Several drafts for one chat (the same day: "it's difficult to tell
which draft is which ... I can't swap the text by clicking on a
different draft ... the oldest message should get a reply first"), in
the Rune app: every draft is a row of the banner, in the order of the
messages they answer, oldest first, numbered, each with the message it
answers under its title (who, when, its words); a press shows it whole
under its row, as it would be sent, and takes the transcript to that
message; Insert puts it in the box, in place of another draft still
there as it was put (the one in the box stays listed, as "In the box"),
after anything typed otherwise (`suggestion_list`, `picker_row`,
`place_suggestion`). Seen in an observer copy on the Julian and Henry chat
with its three drafts from a stand-in feed.

Seen in the official web client, light and dark, on the test accounts'
own chat (`api-probe note-text`, `scripts/callharness`): Julian's list as
nested lists (1., a., i.), each answer red under its item; and Augie's
own red in his official app, dark. Quotes stay for quoting.

### Forwarding

Forward opens a dialog after the official client's (`src/ui/app/forward.rs`):
a To field that finds chats and channels already known and holds the picks
as chips, a message of your own, and the message beneath as the transcript
draws it. The message is typed in a chat pane's composer, `Pane::Forward`'s:
a pane with no conversation, there so that every box a message is typed in
is the same one (`ComposerView`, with its emoji picker, `:name` list and
spelling; `Pane::words_only` leaves out what only a conversation has, and
no one can be mentioned in it, since how the official client sends a mention
with a forward has not been seen). Each chat picked gets its own request,
the one captured from the official client on 2026-11-23: the message goes
as `additionalMessage.content`, the forwarded one's `cards` as its
`originalMessageContext` (`api-probe forward-note` checks it in the notes
chat). The service answers with the message's own words and then what was
forwarded in a `<blockquote itemtype="http://schema.skype.com/Forward">`,
which the transcript draws as a box headed by who it is from
(`html::split_forward`, `body_pieces`).

### Camera backgrounds

The camera's background is cut as the official web client cuts it: by what
Microsoft's SlimCV does, the WebAssembly module Teams runs in a browser (a
small network on the CPU for every frame, the mask cleaned and brought to
the frame's size along the picture's own edges, the blur or the picture
laid in). `crates/slimcv/src/native` is that work written in Rust, and
`crates/call/src/call/background/official.rs` puts each camera frame
through it in the camera loop: about 15 ms a blurred 720p frame on one
core and 12 with a picture, no GPU, every frame and mask byte for byte
what the module gives. Nothing of the module runs for it; its file is read
once (`native/model.rs`) for the two networks' layers and weights, which
are in its data as an archive ("SLIM_ARCHIVE_1_0", "SLIM_MODEL_2_0_0").

The port, piece by piece (`native/`): `convert` (the frame to brightness
and colour planes and back), `track` (the whole of a frame, and where the
caller was: the network is shown only the part of the picture around the
last boxes, the whole frame every 150 passes and when nobody is found),
`pre` (the network's input), `net` and `model` (the kernels, each sum in
the order the module's code makes it, and the models read from the file:
the caller's, and a second that looks at a whole frame every 150 passes
and gives the first 208 channel factors), `post` (the mask as bytes,
steadied over time, softened, the caller's box), `refine` (a guided
filter: the mask fitted to the picture over windows at a quarter size and
laid back at full size), `blur` (the room shrunk eight to thirty-two times
without the caller, filled in, grown back and mixed; or a picture). It was written by
reading the module (decompiled with wabt, never copied) and holding each
piece against the running module's own buffers: `scripts/slimcv` has the
tools and `NOTES.md` there what was learnt, function by function.
`examples/native_check.rs` checks the pieces and `examples/native_run.rs`
whole runs (192 frames, an empty room, other sizes) against the module's
answers. Sums must stay in the module's order: a change that reorders one
is a change in the last bit, and the whole-run check says so.

The module itself still runs, on Wasmtime (`crates/slimcv`'s root, about
8 ms a frame: faster than the port so far), where the port does not take a
frame (its blur knows frames from 225 to 1649 pixels on the shorter side;
sides must be multiples of four),
where the file is a build the port can't read, and when
`TEAMS_CAMERA_MODULE` is set. Nothing of Microsoft's is in the
repository: the module and the script the web client loads it with are a
pack (`OFFICIAL_SEGMENTATION` in `crates/matting/src/pack.rs`), fetched
from the web client's CDN under their hashes, by Augie's decision
(2026-11-24). The names are of one build of the client; a new build means
new URLs and hashes there.

The module is an Emscripten build whose 31 imports and its exports are
single letters that change with each build, so nothing names them: the
loader script is read (`crates/slimcv/src/glue.rs`) for its import table
and each import is told by its type and by what its function's body
mentions, a fingerprint (`Glue::import`). Most do nothing here; the host
records the bound class's constructor and methods as the module registers
them (`SegmentationApi`: `GetFramePointer`, `SegmentFrame`, `SetVideoEffect`
1 for blur and 16 for a picture, `GetBackgroundPointer`, `UpdateBackground`)
and calls them through the module's table, and takes the frame's result
from the one piece of inline script the module has (mask, frame, width,
height, error). From a wide shot with someone small and far off the module
gives an empty mask, and so does the port: it is a webcam's segmenter.

The choice is a gallery of tiles, as the official client and other meeting
apps have it (`background_gallery` in `src/ui/app/backgrounds.rs`, in
Settings' camera card and the call's camera menu; the pre-join screen
lists the same entries): none, blur, each picture added, and a tile that
adds one. A picture added is copied to `backgrounds` in the data directory
and listed in `prefs.camera_pictures`, so it stays to be picked again
until the cross on its tile removes it (blur takes over if it was on).

Things in front of the caller that the module takes for the room (a
microphone on an arm: it knows people and nothing else) can be kept with
them, which the official client can't do. "Keep an object" in Settings'
camera card or the call's camera menu turns the preview into a picker
(`src/ui/app/keep.rs`): the camera's picture as it is, the room unblurred
(shown in the app alone; what a call sends keeps its background), each
thing found in it outlined, the one under the pointer filled in. A click
keeps a thing, a click on a kept one lets it go, a click where nothing is
outlined outlines what is there. The finding and following is
`crates/call/src/call/background/keep.rs`: SAM 2 (the tracker of
`crates/matting`, its fp16 weights on WebGPU, so the control shows only
where that pack is) outlines from a 10 by 6 grid of points over the
picture, leaving out what is the caller's, the room's (over a fifth of the
picture), a speck's or another's again; each thing kept is a track of its
own on the one tracker (`sam2::Object`, a frame's features made once for
all), followed on a thread of its own, a frame every 150 ms while a thing
moves and every 600 ms while it rests (a frame is about 117 ms of an RTX
3070 Ti on WebGPU); and the
outlines together, fitted to the frame's edges, are added to the caller's
mask in the port before the room is laid in (`Segmenter::set_kept`; with
nothing kept the port's frames are the module's still). The matting's
alpha is sure of people only (a bag comes out at a half), so a thing is
where it passes a half, in the outline and in what is kept alike. Six
things at most. They last while the app runs; the tracker is let go 20 s
after the last camera frame and picks them up again. Only the port keeps:
where the module itself runs, nothing is. Checked on the build server on
the CPU (the ignored test in `keep.rs`: a still of Augie's camera, nine
things found in 12 s, one kept and followed), and on the desktop's GPU in
a test copy with that still as its camera (`TEAMS_DEBUG_CAMERA=<a
picture>`): the tracker ready in 4.3 s, the look done in a few more, the
microphone picked and kept over a picture. On a live camera, with things
that move, not yet as of 2026-11-25.

Where neither can be run, the log says so and the earlier pipeline mattes
instead: SAM2Matting tracked SAMURAI's way (`crates/matting`), on its own
thread, the camera loop keeping each frame it hands in and sending out the
newest one whose own alpha has come back (`Held`, `Matted::frame`). On an
NVIDIA card that model runs in the `teams-matting-nv` helper on TensorRT
for RTX, found beside the app's binary; `scripts/remote-build.sh --release`
builds and fetches it. `teams.log` says every ten seconds what is cutting
the background and its time for a frame. Trying any of it on the camera
needs the desktop: not while Augie is in a call. The port and the module
can be run anywhere (the build server has no GPU): the ignored test in
`official.rs` says how, and holds the port's frame against the module's.

### A meeting's media offer

We sign in and are configured as the web client, so a meeting's media
offer is written to read as the web client's does, line for line
(`sdp::to_meeting_offer` in `crates/call/src/call/sdp.rs`, held against its
join of 2026-11-30): eleven video sections (`media::VideoSlots::MEETING`:
nine cameras, the last three receive-only, one that stands for eight more
streams, the share), its six kinds of H264 and AV1 on each, its twelve
header extensions, its feedback and receive capabilities, its mids, its
audio codecs. The engine takes what it offers: H264 at baseline, main and
high on any offered payload type (OpenH264), AV1 by dav1d
(`crates/call/src/call/av1.rs`; a share that comes as AV1 is recorded as
H264). What differs, knowingly: three payload type numbers (the engine
sends and receives a codec on one number, and the server wants ours on
107), the first camera's simulcast form, and Satin and redundant audio,
which nothing here decodes and an offer naming them is sent. Until
2026-11-30 the offer was the stack's own with a few Teams lines, and the
server granted one camera section of six in every meeting. To compare:
`api-probe offer` prints ours (nothing is joined); the web client's is in
any capture's join (`mediaContent.blob`), its answer gzipped in the
websocket frames. A join that fails before connecting sends the next one
with the old six-camera offer (`PLAIN_MEETING_OFFER` in `session.rs`), and
the log's `video slots the answer names` line says which was offered (11
or 7) and what the server granted. First run against the meeting server
on 2026-12-01: all eleven sections granted. On 2026-12-03 three cameras
drew at once in a meeting of five (Augie's screenshot of the App Dev
Scrum).

### Joining a meeting: preheat

A join of ours (a meeting by its link, a call running in a chat:
`JoinRequest` in `crates/call/src/call/join.rs`) goes in *preheated*,
as the web client's does (`endpointState.endpointProperties.preheatProperties: 1`):
the endpoint is in the roster, its transport and the control plane's
channel connect, the dominant speaker is told, and the meeting server
sends it no media and forwards none of its own. What takes it out is its
first state after the join, `preheatProperties: 0`
(`updateEndpointState`; the web client's join of a test meeting,
2026-12-11, its fifth request). A call we answered or placed to a person
is another conversation, which answers a state naming
`preheatProperties` with a 500 (see Answering a call), so the state's
form goes by how the call was entered (`session::Entered`).

From 2026-12-04 (the change for calls between two people) to 2026-12-11
every joined meeting stayed preheated: Augie's scrum that morning
connected in 2.9 s, showed everyone and who was speaking, and had no
audio, no cameras, no share, and nobody heard him. Nothing had joined a
meeting among the test accounts since the change. Now
`scripts/callharness/meeting.sh` does (its README): the web client and
our client in one test meeting, audio heard, the camera and the shared
screen decoding; and that day about fifty audio packets a second were
counted each way on the server. Run it after any change to a join, the
endpoint's state or a meeting's offer.

Seen the same morning and left alone, since none was the cause: the web
client's offer has changed since ours was matched to it on 2026-11-30
(its share section says `a=x-multi-stream:2 <ssrc> 99` in place of a
range and `max-mbps=135000`, and its data section is mid 20, not 19);
its control plane's `syn` names `dsh, bwe, sr, ssbwe, leave, vdclc,
heartbeat` where ours names `dsh` and `sr`, and it sends
`{"type":"heartbeat","state":0}` each second; its
`clientEndpointCapabilities` is 248477418 (ours 63928042); and the
meeting server's candidate is on port 3480 some joins, 3478 others. A
meeting carries media both ways without any of them matched.

### Answering a call

An incoming call's offer is answered by the engine (`ring_until_answered`
in `session.rs`; `sdp::from_teams_offer` makes it standard first,
`sdp::to_teams_answer` shapes the answer). The web client answers every
offer as the DTLS client (`a=setup:active` in each of its captured
acceptances and answers), and gives a section that names no role
`actpass` before its browser sees it; ours gives it `passive`, which the
engine answers `active`. A call rung by the conference server (a group
call, a meeting's ring) comes with the server's own offer: thirteen
sections on `RTP/AVP`, no direction and no role
(`tests/fixtures/server-ring-offer.sdp`, 2026-12-01). Answered `passive`
that day, the service ended the call within a second, 410
SdpParsingFailure, and again on 2026-12-04 with the role already
`active`. The server's ring is now answered in the web client's own form
(`sdp::as_the_web_client_answers`, held against its captured acceptance
of the same ring): the offer's names for the codecs (`OPUS`), its plain
audio codecs after ours, the feedback once for every payload,
`a=rtcp-rsize`, the extensions spelt as the offer spells them, and of the
ten camera sections the last four receive-only (ssrc 1, the last one
stream of many). Which of those the server would not parse was not told
apart. A person's client's offer (one camera section) is answered as
before.

Both rings are checked end to end among the test accounts by
`scripts/callharness/scenario.sh 1to1` and `scenario.sh group` (its
README): the official web client rings our client (`call-probe answer`
on a test account's own session), and the run passes or fails on the
ring, the answer, the call kept, audio each way at both ends. Both
passed on 2026-12-04, the first native answers seen to hold. On
2026-12-09 a ring from `ask` (`ring-owner.sh`) was answered in the Rune
app Augie runs, on his own account and devices: connected in 4.3 s and
held the 68 s until the caller hung up, audio decoded throughout, his
microphone's packets counted at the caller, and the caller's later offer
answered in place (`teams-rune.log`). Not yet done there: the conference
server's ring (a group call), and a ring from a desktop client.

The conversation is told our endpoint's state and metadata by a task of
its own (`endpoint_notes`): a call a person's client placed to us answers
`updateEndpointState` with a 500 after ten seconds, and the call's loop
waited on it, so an answered call sat "connecting" for ten seconds with
its media up and a mute did nothing for as long. The 500 was for the
state's `endpointProperties.preheatProperties`, which the web client's
own state does not have (its calls of 2026-12-01: `additionalEndpointProperties`
alone); sent in its form the state is taken in 0.2 s and the caller's
roster shows our mute (`scenario.sh 1to1 mute`, and a group's).

A call we answered is told our camera and share as one we joined is, by
`updateMediaDescriptions` and `applyChannelParameters`, whose links come
in the answer to our acceptance (`acknowledged_media_links`; a joined
call's come in the other side's acceptance), with each section named by
the offerer's mid (`RustMedia::wire_mid`: the server's ring numbers them
2, 5 to 13 and 3, where ours are 1 to 9, 17 and 18), and the acceptance
itself says what the seven sections that can send are doing, as the web
client's does (`mediaContent.mediaDescriptions`, all receiving, request
1). The streams to ask for (`x-source-streamid`) are read from the
ring's offer. Before 2026-12-04 none of that was done, so nobody saw a
camera or a share turned on in an answered group call, and no camera in
it was asked for. Nor was the control plane's data channel there to ask
on: the server's offer has the section and opens no channel, so ours is
opened as in a join (`main-channel`, made as the offer is answered).
Sent with our own mids the server ended the call,
InvalidUpdatedMediaDescriptions. Checked by `scenario.sh group video
share mute` (2026-12-09, all fourteen lines): each end decoding the
other's camera, the caller decoding our camera and our share at once,
and its roster showing our mute.

A call between two people adds video by an offer from whichever side
has something new, and since 2026-12-09 both ways work in a call we
answered (`scenario.sh 1to1 video share mute`, all lines). Theirs: the
web client's offer with its camera on rejects its share's section (port
0, no mid: it does in every offer it makes while it shares nothing).
`from_teams_offer` had written that section's role and direction into
the camera's section before it, the engine refused the offer and it went
unanswered, so their camera never came. The engine would also stop a
rejected section for good, so it is handed over as an inactive one under
the engine's own mid (`sdp::revive_rejected`) and rejected again in the
answer on the wire (`sdp::reject_sections`). Ours: `offer_video` in
`session.rs` posts a `mediaNegotiation` to the link the answer to our
acceptance gives (`mediaRenegotiation`), as the web client does (its
one to one call of that day, as the one who answered): the whole
description, the share's section sending, `ScreenSharer` among the
modalities; the answer comes as a POST to our `mediaAnswer` link and is
acknowledged where it says. The web client uses the share's section anew
under a new mid; ours keeps its mid, which the web client takes (under a
new one on the wire the packets, which name the engine's, were dropped).
Nothing of this has been pressed in the app's own window.

A call we place to a person had worse wrong with it than no video, and
all of it is the names of its sections (2026-12-09, `scenario.sh place`).
The engine makes its sections' mids up (`fTs`, `K3v`; nothing lets us
choose them) and our offer goes out numbered by place, as every Teams
client's does (`sdp::shape`). So every packet we sent named a section
the other person's browser did not know, and a browser drops such a
packet: they heard nothing of us (their transport counted our packets,
no stream of them ever appeared), where a meeting's server never looks.
And every offer of theirs after the first was refused by the engine
("Changed order for m-line with mid: 0"), which a browser sends as soon
as its camera goes on. Now a description is put in the engine's names
before the engine reads it and in the wire's before it is sent, by the
sections' places (`RustMedia::for_engine`, `RustMedia::on_the_wire`,
`sdp::with_section_mids`; the wire's names are kept as the peer last
gave them, the web client naming its share's section anew each time it
shares), and where the two differ the engine is shown no way to name a
packet's section (`sdp::without_mid_extension`), so it sends none and
the browser goes by the ssrc. Their packets name the wire's sections, so
their streams are declared to the engine by the ssrcs their descriptions
give (`expect_peer_streams`). The answer the engine is given for our
first offer carries their directions for the video
(`sdp::with_answered_directions`) and keeps the share's section they
reject as an inactive one, and our share is offered as in a call we
answered, at the link their acceptance gives (`accepted_renegotiation`);
one path tells a call of our camera and share whichever kind it is
(`VideoTold`). Our camera needs no offer there: their client answers our
first offer's camera section `recvonly`, and shows it when frames come.

A screen someone else shares reaches us in all three (`scenario.sh ...
watch`). In a group call we answered it had been taken for the first
camera's: the server's streams are told apart by the ssrc range its
offer gives each section, which an answered call never looked at
(`MediaOptions::remote_ranges`, `sdp::ssrc_ranges`).

### Finding people

The palette's people (`src/ui/app/search.rs`, New chat and the rest) come
from three places. The directory's search (`users/searchV2`) answers for
the tenant's own accounts and its guests, by name or address. Someone of
another organisation it does not know by name, so those already in a chat
here are matched by the palette itself, from what the directory answered
about each this session (`outside_people_matching`; an account that is gone
gets no answer and is not offered). And an address is also asked of the
organisation it belongs to (`fetchFederatedByEmails`, read from the web
client's code, its answer checked live with `api-probe federated-email`):
where the tenant has a guest for an address, the search and
`fetchShortProfile` give the guest, and the person reads their messages at
their own account. That one heads the list, with its organisation under
the name. On 2026-12-01 a colleague at a partner company could not be found
at all: one old 1:1 chat was with an account since deleted (sending there
is refused, 403 with error code 209), and the working one is outside the
tenant. How the official client's picker lists such people by name has not
been captured.

A chat with one person that nobody has written in yet is not on the
service: reading it answers 404 `LocationLookupFailed`, which the
transcript takes for an empty chat. The web client makes the chat before
its first message (`POST v1/threads`, both people Admins, `fixedRoster` and
`uniquerosterthread`; captured 2026-09-17 and 2026-10-06, both with
colleagues). Ours posts the message, and where that finds no chat makes it
that way and posts again (`post_message_to`, `create_one_on_one`). Not yet
run against the service as of 2026-12-01: whether a post alone makes a
colleague's chat, and whether someone of another organisation's is made by
the same request, are both unknown.

### Teams links from outside the app

A Teams link clicked elsewhere opens in the app (`TeamsLink` in
`crates/model/src/link.rs`, `src/handoff.rs`, `src/ui/app/links.rs`): a
chat or a channel (`/l/chat/<id>/...`, `/l/channel/<id>/...`), a message
(`/l/message/<id>/<message id>`, the post it is under in a channel) and
a meeting's join link, under `https` on either of Teams' hosts or under
`msteams:`. The launcher entry claims the `msteams:` scheme
(`scripts/install-desktop.sh`; teams-for-linux had it until 2026-12-02),
so what to write in a page is `msteams:/l/chat/<conversation id>/0` or
`msteams:/l/message/<conversation id>/<message id>`
(`TeamsLink::msteams`). An `https` Teams link stays in the browser it is
clicked in: a desktop gives a browser's own scheme to nothing else.

The desktop starts the binary with the link; that copy hands it to the
one running over a socket (`$XDG_RUNTIME_DIR/teams-client-open.sock`) and
ends, and the running one comes forward and opens it, as a notification's
click does. With none running it starts and opens the link once the
sidebar has loaded. A test copy uses no socket unless given its own
(`TEAMS_OPEN_SOCKET`), so it never opens a chat in the user's app.
Checked 2026-12-02 in an observer copy on its own socket: the chat, a
message of it, the notes chat, a start with a link, and `xdg-open` through
the launcher entry. Not yet: a click in a browser on the desktop itself,
and whether the window comes forward on GNOME (Wayland lets an app raise
itself only with a token from the click, which is not passed on).

### Profile cards

A person's card (`src/ui/app/profile.rs`) is gathered as the official
client's card in a chat gathers it. Its head (name, title, department,
office, address, phone) is Teams' own record of the person, the directory's
(`users/fetch`, `models::Profile`; looked up on the hover for someone the
sidebar never asked about). Its dot and "Last seen" are Teams' presence,
the sidebar's, so a person out of office by their calendar alone is out of
office on both. The card service (Loki) is asked for four things: working
hours and next availability, the manager, automatic replies, and its
person record (`v2/person`), which the official card asks for on "Show
more" (captured 2026-11-30; ours has no such fold and asks with the rest).
That record has phone numbers the directory has not: a mobile someone put
in their Microsoft 365 profile comes labelled "SharePoint", the
directory's "Organisation". The card template and a presence
(`v3/personacards`, `v2/presence`) are asked for by the official client
from its calendar's card alone (77 captures), so nothing here asks for
them.

### Transcripts of recorded calls

A recorded call is transcribed on this machine when it ends
(`crates/call/src/transcribe.rs`), never during it, and never during
another: while any call is on (`call::media::in_call`, held by the call's
engine whether it is recorded or not) the transcript stops, the stretch
being heard given up and the model let go, and goes on from that stretch
when the call ends (a card says "Paused for the call"). Before 2026-12-02
nothing stopped it, and on the MacBook a transcript ran 39 minutes into
the meetings after its call. A call's start cancels the run through the
engine's cancel token (`stop_for_call`). Sending the audio to another
machine was weighed and left out as too much for the app (Augie,
2026-12-02).

The model is NVIDIA's Parakeet (Unified English, 731 MB as a GGUF file,
fetched once into `models` in the data directory) run by transcribe.cpp
(the `transcribe-cpp` crate), which is what Hex and Handy transcribe with:
on the GPU through Vulkan, Metal on Apple silicon, and the processor on an
Intel Mac (`TEAMS_TRANSCRIBE_DEVICE=cpu` keeps any machine to its
processor). It is told the participants' names and first names as its
vocabulary, without which it writes a name by its sound ("Aggie" three
times of five for Augie; with them, Augie every time). It is English only;
the engine runs other models for other languages, none wired in.

The model is downloaded when "Record calls on this computer" is turned
on (and at a start that finds it missing), and said: a toast as it starts
and when it is here or has failed, and a row under the switch in Settings,
Calls with how far it is (`render_speech_model_row`,
`AppRoot::watch_speech_model`, `transcribe::model_state`), a failure there
with its reason and Try again. Before 2026-12-02 the download was silent
unless a recording's card was on screen. Seen in a test copy with an empty
`XDG_DATA_HOME`, a failure by making `models` a file.

Until 2026-12-02 this was whisper.cpp through `whisper-rs`: small.en
decoded greedily, which misheard fast speech (Julian's "I wouldn't rush it"
as "went to Russia"), then for a day large-v3-turbo with five beams. On
the App Dev Scrum of that day (26 minutes), words differing from a
large-v3 reference: small.en 15.4% of the others' and 22.3% of ours,
large-v3-turbo 14.3% and 19.0%, Parakeet 12.8% and 16.4%. Time for the
whole call on the desktop's RTX 3070 Ti: about 30 s, 84 to 90 s, and 20 to
60 s (the first run after a start is the slow one). On the 2019 MacBook
Pro three minutes of it took whisper 88 s (small.en) and 343 s
(large-v3-turbo) on its Radeon through MoltenVK, 103 s and 428 s on its
processor, and Parakeet 18 s on its processor in a trial program
(transcribe-cpp 0.4.1, seven cores busy; asking for fewer threads changed
nothing). Whisper's models left in `models` are removed when Parakeet's
is there.

Known of the GPU path: after a transcript the process keeps about 1.1 GB
of the card's memory (0.4 GB if the model was let go early in a run), the
same after a second and a third transcript; whisper kept about 0.5 GB.
Dropping the model and its session does not give it back, the engine has
no call that does, and neither `GGML_VK_SUBALLOCATION_BLOCK_SIZE` nor
`GGML_VK_DISABLE_HOST_VISIBLE_VIDMEM` changes it. Running the transcript
in a process of its own would; not done. Building the Vulkan backend needs
`spirv-headers` (in `scripts/remote-build.Dockerfile`).

Who said what on the others' track comes from the audio itself: the
mixer names the talkers in each packet (its CSRCs are their audio source
ids), which a recording keeps as `talkers.jsonl` with the ids' names in
`meta.json`'s `sources`, and a segment is cut where its words pass from
one talker to another (`cut_by_talkers`). The dominant speaker the SFU
names (`speakers.jsonl`) runs 0.4 to 4 s behind the speech, so it names
only a recording made before 2026-12-02, a segment at a time. Checked on
the App Dev Scrum of 2026-12-02 with its talkers rebuilt from the log's
CSRC lines to the second (kept beside it as `talkers-from-log.jsonl`); no
call has been recorded with `talkers.jsonl` yet. `transcribe-probe <a copy
of a recording>` runs it and says how long it took, and `--call-at 20 15`
stands a call in to try the pause (checked: paused, the run stopped within
a second, the transcript the same as an uninterrupted one).

### Testing the microphone and speaker

Settings, Calls, Devices has a test with no call (`MicTest` in
`crates/call/src/call/media.rs`, the row in `src/ui/settings.rs`): the
chosen microphone is heard for five seconds through the call's own noise
removal and voice gate, then that is played back on the chosen speaker, so
what is heard is what a call would send. Nothing passing the gate is said
as such instead of five seconds of silence. The official client's test
call is a real call to an echo bot, which has not been captured. Written
on the build server, which has no sound devices: not yet heard as of
2026-11-24.

### Forced colours

Text pasted into Teams from a dark app can carry that app's text colour
(`<span style="color:#f9f8fb">`), near-white on a light theme. The transcript
draws no such colour, so a message that has one says so under its words
(`util::forced_colors`, `render_forced_color_note`), with Remove on your own
(`TeamsClient::remove_forced_colors`, also `api-probe uncolor`). An edit of a
message that mentions people notifies them again.

## Conventions & constraints

- **Colors come from `theme.rs`** (`Theme::current(cx)`), the vendored Waku
  palette — not from `cx.theme()` (gpui-component's). gpui-component is still set
  to dark so *its* widgets (Input, Scrollbar, TextView, Icon) render dark, but
  chrome you write should use the Waku `Theme`.
- **Why gpui-component is still here:** it provides HTML message rendering
  (`TextView::html`), virtualization for 800+ chats (`v_virtual_list`), and icon
  assets — things Waku's code doesn't give us on our gpui. The sidebar must stay
  virtualized; don't swap it for a component that renders all rows eagerly.
- **Real-time = Trouter push + polling backstop.** Push handles immediacy; the
  poller in `AppRoot::new` is the fallback (every 15s for the open chat, 30s for
  the sidebar). Keep both.
- Message HTML is Teams-flavored: `sanitize_message_html` maps emoji `<img>` to
  Unicode and drops authenticated AMS images (they need a token to fetch).
- Keep changes minimal and match existing style. No `unwrap`/`expect` on live
  paths; errors as values where practical.
- **No real people, chats or employer.** The repository is public. Code,
  tests, fixtures, docs, screenshots and commit messages use the invented
  cast (Theo Hartley is you; Clara Whitmore, Sloane Avery, Felix Calder,
  Julian Ashford, Henry Langford, Nora Ellison and the rest of the
  fixtures) and the invented company Larkspur (`larkspur.example`). Never a
  colleague's name, a real chat's words, a real conversation, user or
  tenant id, or the employer's name or domain, even to record who asked
  for something. Write "a colleague" or use the cast. Test accounts'
  addresses and the like go in the git-ignored `.remote-build.env`.
- **Git:** never add AI/agent attribution to commits or PRs. Terse,
  subject-first messages describing the code change. Don't commit the HAR
  (`teams.cloud.microsoft.har`) or `session.json` — both are git-ignored.

## The MCP server

The running app serves MCP (Streamable HTTP) on `127.0.0.1:7325/mcp` from
`src/mcp.rs`. It reads (Teams, the calendar, mail through Graph in
`crates/core/src/api/mail.rs`, and the calls recorded on this computer with
their transcripts, `crates/call/src/call/record.rs` and
`crates/call/src/transcribe.rs`), and its writes are drafts, filing and
inbox rules. Files in SharePoint and OneDrive (`src/mcp/files.rs`):
`channel_files` lists a channel's Files tab, `read_file` reads a file by its
link through the shares API (a spreadsheet as its cells, rows numbered as
Excel numbers them, via `src/sheet.rs`), and `file_link` gives the file's
short-lived download link for the agent to fetch itself (by Augie's choice;
it is a credential for about an hour, so nothing else prints it). Only
`*.sharepoint.com` links are taken (`sharepoint_host`), so no token is
minted for another host; `read_messages` lists a message's attached files.
`api-probe channel-files` and `api-probe share-file` check the same calls
live. `mail_create_draft` saves an email to Drafts (new, or a reply quoting the
original, with local files attached, and pictures shown in an HTML body by
`cid:` as inline attachments) for Augie to review and send, and
`mail_update_draft` changes one in place as Graph's PATCH does (on a reply,
a new body replaces only the text above the quote; anything that isn't a
draft is refused). `mail_move` moves messages to a folder (`archive` among
them), `mail_delete` moves them to Deleted Items (nothing is deleted for
good) and `mail_mark_read` marks them, up to 100 a call, four requests at a
time, each failure reported beside the rest (`src/mcp/filing.rs` over
`crates/core/src/api/mail_filing.rs`; `api-probe mail-filing-roundtrip`
checks them live on a draft of its own). `mail_rules`, `mail_create_rule`, `mail_update_rule` and
`mail_delete_rule` manage Outlook's inbox rules (Graph `messageRules`, under
`MailboxSettings.ReadWrite`; `src/mcp/rules.rs` over
`crates/core/src/api/mail_rules.rs`), and `mail_create_folder` makes a folder
for mail to be filed into; `api-probe mail-rule-roundtrip` checks them live on
one disabled rule of its own. Nothing is ever sent,
by Augie's decision: no tool posts to Teams or sends mail (the Graph token
has no Mail.Send). Sign-in is the app's own
OAuth server in `src/mcp/auth.rs` (dynamic registration, PKCE, a card in the
app instead of a web page; the `/authorize` request is held until the user
answers it); tokens never expire and their hashes live in
`~/.local/share/teams-client/mcp-auth.json`, listed and revoked from
Settings, where the server can also be turned off (a pref; stopping drops
the listener and every connection). A headless copy (`TEAMS_NO_PERSIST=1`) does not serve unless given
its own `TEAMS_MCP_PORT`, and `TEAMS_MCP_STORE` moves its store, so a test
copy never takes the user's port or their agents. Questions about in-app
state go to the UI thread over a channel (`src/ui/app/mcp.rs`); everything
else calls the client directly on the tokio runtime.

## Interactive control (click / type)

`scripts/shot.sh` launches-grabs-kills for one-off shots. To actually *drive* the
app (click rows, type, open menus), start a persistent session and use xdotool:

```sh
# 1. Start a long-lived Xvfb + app (launch via the harness run_in_background):
scripts/session.sh
# 2. Wait ~13s for auth/load, then drive it (ABSOLUTE screen coords — gpui
#    ignores window-relative synthetic events but honors absolute ones):
scripts/xdo.sh mousemove 200 308 click 1   # click a sidebar row
scripts/xdo.sh type 'hello'; scripts/xdo.sh key Return
scripts/grab.sh out.png                     # screenshot the running session
# To paste a picture into the composer (no xclip here): serve one on the
# headless clipboard, then `scripts/xdo.sh key ctrl+v`:
DISPLAY=:99 python3 scripts/xclip-serve.py pic.png   # run_in_background
```

Animated pictures (emoji, GIFs) hold still in a headless copy: gpui plays them
only in an active window, and with no window manager on Xvfb the window never
is one. `DISPLAY=:99 xdotool windowfocus "$(DISPLAY=:99 xdotool search
--onlyvisible --name 'Microsoft Teams' | head -1)"` makes it active; grabs a
few tenths of a second apart then differ.

Framebuffer is 1280x820; the 1100x760 window is centered (~92,30 offset), so a
sidebar row at screen y≈308 is Julian's row, etc. Read coords off a `grab.sh` PNG.
Verified: hover highlights, clicks select chats, the composer accepts typing.
