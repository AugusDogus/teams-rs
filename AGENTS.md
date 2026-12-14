# AGENTS.md

`teams-client` is a native Microsoft Teams client. The desktop app is
`teams-rune` in `ui-rune/`. The root Cargo workspace contains the shared
Rust crates, probes and NVIDIA helper.

## Rune workflow

- Read [the Rune guide](ui-rune/docs/app.md) for UI conventions, Rune-kit
  components, keyboard and motion rules, known gaps and the upstream pin log.
  Update the guide when the window's appearance, motion or shortcuts change.
- Prefer styled Anomaly UI and Rune-kit controls and their default design. Use a headless
  primitive or custom control only for a specific requirement the styled
  component cannot meet. Document that gap in the guide and revisit it
  when updating Rune. Read the UI code, its shared helpers and the pinned
  Kit and Anomaly implementations directly. Verify behavior with headless tests.
  Inspect affected fixture scenes in light and dark, including narrow layouts.
  Keep new Rune modules below 600 lines, unit tests in sibling `*_tests.rs`
  files and re-exports explicit. Check fixed geometry with const assertions.
  Take colours from `Look` and its Kit.
  Keep the sidebar and transcripts virtualized. Give interactive elements unique
  keys and accessible labels. Check that streamer mode masks private
  content in labels and tooltips as well as on screen.
- Build and test on the build machine. Never run Cargo on the desktop.
  Configure `TEAMS_BUILD_HOST` and `TEAMS_BUILD_DIR` in the git-ignored
  `.remote-build.env`. The script syncs with deletion, so concurrent
  checkouts need distinct remote directories. The nightly in
  `rust-toolchain.toml` supports the per-package profile flags.
- `scripts/remote-build.sh --rune` fetches the release into `ui-rune/target/`.
  Run `scripts/remote-build.sh --rune test --workspace --locked` and repeat with
  `--no-default-features` for the build without calls. Run
  `scripts/remote-build.sh --rune clippy --workspace --locked --all-targets -- -D warnings`
  for both configurations and with `--features desktop-launch`. The Rune workspace
  has its own lockfile. Plain `scripts/remote-build.sh test --locked`
  tests the root default members. Build a probe with
  `scripts/remote-build.sh --release --locked -p teams-probes --bin api-probe`.
  Build `teams-matting-nv` separately to avoid unifying TensorRT and WebGPU
  features. See [native packaging](ui-rune/docs/platforms.md) for macOS
  and Windows, including offline checks and unverified hardware paths.
- The build wrappers run `scripts/prepare-anomaly.sh`. Run it before raw
  Cargo commands on the build host. Keep the desktop, web and Anomaly pins
  aligned. CI runs the patched library and showcase tests and strict Clippy
  as well as the Teams suites and WebAssembly lint. Avoid unsafe code,
  unchecked unwraps and expects in app code. Keep native FFI exceptions local.
- Verify UI changes with Rune's headless runtime tests, scripted input and
  synthetic fixtures. For example, run
  `scripts/rune-snap.sh /tmp/teams-chat.png --scene chat`.
  The workspace tests include interactive scenes and the full layout sweep.
  Write new UI checks in Rust using `App::headless_runtime`, fixture input and
  explicit frame times. Use `scripts/rune-snap-all.sh --sweep chat` for a
  specific scene. `--tree` shows the element hierarchy. For native behavior that the
  headless runtime cannot exercise, `scripts/rune-xshot.sh` runs a fixture
  on its own Xvfb display, D-Bus and runtime directory. Never drive the
  user's display or share their desktop bus for tests.
- For bugs that depend on event order or window size, extend the actions
  and invariants in `ui-rune/examples/tear.rs`. `scripts/tear.sh` exercises
  the headless window in seeded orders, checks the rules after each step
  and shrinks failures. Use `scripts/tear.sh --test NAME --replay <token>` to reproduce
  one. See [tear](ui-rune/docs/app.md#tear).
- For calls and meetings, start with [the call harness](scripts/callharness/README.md).
  It uses dedicated test accounts. For auth changes use the shared core
  tests first. The `probe` binary can exercise read paths on a test account.

## Account and data safety

- Every headless test copy must set `TEAMS_NO_PERSIST=1`. For ordinary
  test runs against an account also set `TEAMS_OBSERVER=1`. Use
  `TEAMS_OFFLINE=1` and a fixture scene to avoid the service entirely.
  Observers can read the service. The write gate in
  `crates/core/src/api/gate.rs` still permits Notes chat writes.
- Rune AppDirs for `teams-client` holds preferences in config and drafts,
  reply targets, suggestion state and the stash in data. Only the locked
  live copy imports legacy cache files. Preserve the import marker and
  never copy stale cache files back over the durable profile.
- Use an absolute `RUNE_DIRS_ROOT` for an isolated development profile.
  It has its own account, cookies, feed files, lock, settings and media.
  The normal feed environment overrides do not apply there. Keep all
  fixture runs offline and non-persistent. For a packaged Linux window
  use `TEAMS_VERIFY_FRAME=1 RUNE_BIN=/absolute/path/to/teams scripts/rune-xshot.sh --`.
- Only the live copy holds `~/.cache/teams-client/live.lock` and writes
  shared drafts, preferences and the rotated session. Never restore stale
  copies of `drafts.json` or `prefs.json` over live ones. A stale test copy
  once put a sent draft back in the composer. Keep the process check for
  old Linux binaries that predate the lock. See `ui-rune/src/mode.rs`.
- On Linux the live log is `~/.local/share/teams-client/teams-rune.log`.
  Test copies with `TEAMS_NO_PERSIST` use `teams-rune-test.log`.
  `TEAMS_OPEN` selects a conversation, `TEAMS_VIEW` selects `calendar`
  or `activity`, and `TEAMS_REDUCED_MOTION` reduces motion.
- Reserve account sign-in for the user. A normal Linux launch needs
  `TEAMS_RUNE_LIVE=1`. `TEAMS_RUNE_SIGN_IN=1` requests interactive login
  in a live copy. Packaged macOS and Windows builds request Live by default.
  Treat the session and login cookies in `~/.config/teams-client/`, draft
  feed tokens, captures and signed file URLs as credentials.
- For an authorized, supervised live check use `scripts/rune-live-check.py`
  and a release built with `--no-default-features --features canary`.
  Close the live copy first. The check shares the account and live lock,
  keeps drafts and preferences in scratch storage, and allows writes only
  to Notes and a confirmed test group. See the
  [guarded live check](ui-rune/docs/app.md#guarded-live-check).
- Never test the tenant custom emoji upload. Every test emoji becomes
  available to the whole organization.
- The interactive shell's job control is unreliable. Use the tool's own
  background execution or a script that owns its subprocesses. A
  `pgrep -f` search can match its own command line.

## Conventions and architecture

- Keep changes minimal and match existing style. Avoid `unwrap` and
  `expect` on live paths. Prefer errors as values.
- This repository is public. Use only the invented cast and company in
  code, tests, fixtures, docs, screenshots and commits. Theo Hartley is
  the signed-in user. Clara Whitmore, Sloane Avery, Felix Calder,
  Julian Ashford, Henry Langford and Nora Ellison work at Larkspur
  (`larkspur.example`). Never include a real colleague, chat, user or
  tenant ID, employer name or domain. Keep test addresses in the ignored
  `.remote-build.env`. Never commit a HAR or session file.
- Use terse, subject-first commits describing the code change. Never add
  agent attribution to commits.
- [README.md](README.md) covers the app. [API_NOTES.md](API_NOTES.md)
  documents the Teams middle-tier REST and WebSocket APIs, audiences,
  request shapes and MSAL token exchange. Preserve both Trouter push and
  the polling backstop in `ui-rune/src/sync/`.
- `crates/core` owns authentication, API clients, realtime, meeting notes,
  storage and message conversion. CSA uses camelCase and chatsvc uses
  lowercase. `crates/model` owns the view models, sidebar, calendar, HTML,
  composer logic and palettes. The Waku-derived palette in
  `crates/model/src/theme/` carries the project's GPL-3.0-only license.
- `crates/desktop` handles desktop integration, including notifications,
  the badge and Linux idle time. `crates/mcp` serves agents.
  `crates/call` owns signaling, media, recordings and transcripts.
  `crates/slimcv` and `crates/matting*` handle camera segmentation.
  `crates/probes` holds the headless tools.
- Preserve the root `tests/fixtures` for call negotiation and update
  parsing, `build/ort_dylibs.rs` for runtime staging, and the shared
  assets. Rune has its own synthetic fixtures in `ui-rune/tests/fixtures`.

### Emoji, mentions and spellcheck

Teams HTML uses `<span type="(key)" class="animated-emoticon-…">🙂</span>`.
The key is the CDN asset ID. `assets/emoji/shortcuts.tsv` maps shortcuts
to IDs and glyphs. One glyph can have several IDs. `GLYPH_MEANS` in
`crates/model/src/html.rs` holds the official defaults, and `marked_glyph`
uses an invisible variation selector in the composer to preserve another
choice. Keep it with its glyph through selection and send. The `:name`
list uses `teams_model::emoji_completion`. A tenant custom emoji stays
`:name:` until send, which builds the `CustomEmoji` image tag using its
`<name>;<asyncgw document id>`. Keep tenant uploads out of tests.

The official large-emoji rule is one to three emoji alone with no file,
card, other picture, table, forward or intervening line break. The client
intentionally loops animated emoji while active, subject to the user's
motion settings. See `ui-rune/src/html_view/`, `composer/art.rs` and
the inline emoji fixtures. Keep authenticated AMS pictures out of public
image fetches.

A mention combines text and the list of people tagged. Resolve pasted
`@name` text among the current chat's members, accepting a first name
only if unique (`teams_model::composer::mentions_named`). Keep the
picture and name together through editing. `Look::chip_ink` uses the
shared OKLCH solver in `crates/model/src/theme/chip.rs` to preserve hue
and target 5:1 contrast. A bubble of the opposite shade uses its own
text colour. The composer uses Rune's spellchecker and field menu.
Linux uses installed Hunspell dictionaries or `DICPATH`.

### Stash and suggested drafts

- `teams_model::stash` and `ui-rune/src/composer/stash.rs` keep up to
  twenty messages in `stash.json` and their files in `stash/`. Ctrl+S
  stashes the text, mentions and attachments. In an empty composer it
  restores a sole entry or opens the list. Restoring after other text
  separates the messages with a blank line and renumbers picture tokens.
  A reply stays with its chat. Never stash an edit.
- The optional draft feed uses `teams_model::suggested` (JSON version 1),
  `teams_core::draft_feed` and `ui-rune/src/composer/suggested/`.
  Settings > Agents stores `draft-feed.url` and `draft-feed.token`
  privately beside the session. Test overrides are `TEAMS_DRAFT_FEED_URL`
  and `TEAMS_DRAFT_FEED_TOKEN`. Use HTTPS or loopback HTTP. Never send
  the token to an attachment URL outside the feed's own path. The main
  window polls every ten seconds with the last ETag.
- A suggestion never sends itself. Tab or Insert puts it in the box as
  an undoable edit. Escape hides the hint for this run without reporting
  dismissal. Several suggestions are listed oldest target first. Preserve
  anything the user typed. Resolve `reply_to` before insertion and open
  a channel post's thread for a reply. If the target cannot be reached,
  explain that a second Insert would create a new message.
- Persist the draft ID and the words placed alongside the composer's own
  state (`suggested-in-box.json` and `suggested-placed.json`). Apply feed
  changes or withdrawals only to unedited content. If the user edited it,
  offer Replace or Clear and let them keep their work. A restored draft
  can have picture tokens but no staged files. Reconcile files after a
  restart or a feed update, block sending while files are owed, and never
  publish bare tokens. Failed file fetches retry after fifteen seconds.
  Keep `draft_feed.rs` and the tear `draft-box` scenario. Five pictures
  in a short pane exposed the spelling crash fixed upstream in `73e878f`.
- Report `done` after a successful send, with the numeric
  `sent_message_id` from `OriginalArrivalTime` when available. Explicit
  dismissal reports `dismissed`. Optional feedback repeats the outcome
  with 1 to 5000 characters. Tab in a feedback field must never put
  the next Enter into the chat. Test with a loopback feed.
- Suggested edits live under `edits`, separate from new messages. Offer
  them only on our own messages with no reaction or reply. Recheck at
  Apply, retire late proposals and warn that mentions notify again. See
  `composer/suggested/edits.rs`. Review reply targets, files and late
  edits with fixtures before a supervised live check.

### Followed threads

Use `48:threads` for follow state, since a channel's posts omit it.
`ui-rune/src/threads.rs` lists up to five followed threads per channel
with replies in the last week or unread replies. The Activity sidebar
shows every unread thread. Opening a row returns to the conversation.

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
A received `start` is drawn and read by `ui-rune/src/html_view/parse.rs`
and `html_to_text`. An item's own `value` is ignored.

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
layouts and a palette. The colours are local. The markup on the wire
has not changed.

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
  is no forced colour (no note, and Remove leaves it).
- A line right under a list item and indented past the item's marker is
  more of that item (`blocks`): the list goes on, so its numbers and
  nesting stay whole, and the line is drawn under its item. Read back
  for an edit it is indented again.
- A line's indent is kept on send as non-breaking spaces (paragraphs and
  quotes), so numbered lines that go as the text typed keep their
  nesting.
- A draft's preview is drawn as it would be sent (`suggested::view`'s
  `preview`), not as the text typed.

Seen in the official web client, light and dark, on the test accounts'
own chat (`api-probe note-text`, `scripts/callharness`): Julian's list as
nested lists (1., a., i.), each answer red under its item; and Augie's
own red in his official app, dark. Quotes stay for quoting.

### Forwarding

The Forward dialog (`ui-rune/src/forward.rs`) keeps the text and any
failed destinations selected, so retrying skips successful ones.
Each chat gets its own request, the one captured from the official client on 2026-11-23: the message goes
as `additionalMessage.content`, the forwarded one's `cards` as its
`originalMessageContext` (`api-probe forward-note` checks it in the notes
chat). The service answers with the message's own words and then what was
forwarded in a `<blockquote itemtype="http://schema.skype.com/Forward">`,
which the transcript draws as a box headed by who it is from
(`html::split_forward`).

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
apps have it (`ui-rune/src/call/backgrounds/gallery.rs`, in
Settings' camera card and the call's camera menu; the pre-join screen
lists the same entries): none, blur, each picture added, and a tile that
adds one. A picture added is copied to `backgrounds` in the data directory
and listed in `prefs.camera_pictures`, so it stays to be picked again
until the cross on its tile removes it (blur takes over if it was on).

Things in front of the caller that the module takes for the room (a
microphone on an arm: it knows people and nothing else) can be kept with
them, which the official client can't do. "Keep an object" in Settings'
camera card or the call's camera menu turns the preview into a picker
(`ui-rune/src/call/keep.rs`): the camera's picture as it is, the room unblurred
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
fetches it into `target/release`. Stage it and its runtime libraries
beside `teams-rune` when using it. `teams-rune.log` says what is cutting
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

The palette's people (`ui-rune/src/palette/mod.rs`, New chat and the rest) come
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
`crates/model/src/link.rs`, `ui-rune/src/desktop.rs`,
`ui-rune/src/transcript/links.rs`): a
chat or a channel (`/l/chat/<id>/...`, `/l/channel/<id>/...`), a message
(`/l/message/<id>/<message id>`, the post it is under in a channel) and
a meeting's join link, under `https` on either of Teams' hosts or under
`msteams:`. The Linux launcher entry claims the `msteams:` scheme
(`scripts/install-desktop.sh`; teams-for-linux had it until 2026-12-02),
so what to write in a page is `msteams:/l/chat/<conversation id>/0` or
`msteams:/l/message/<conversation id>/<message id>`
(`TeamsLink::msteams`). An `https` Teams link stays in the browser it is
clicked in: a desktop gives a browser's own scheme to nothing else.

Rune's single-instance service forwards launches and activation tokens to
the running live profile. The URL hook handles double-slash links. The raw
argument hook accepts single-slash Teams links. Observer, offline and
canary launches stay separate. Only an explicitly supplied
`TEAMS_OPEN_SOCKET` uses the Unix test listener. An absolute
`RUNE_DIRS_ROOT` also isolates the session, lock, feed, logs and media.
Never combine it with a supervised canary.

### Profile cards

A person's card (`ui-rune/src/profile/mod.rs`) is gathered as the official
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
Calls with how far it is (`ui-rune/src/settings/audio.rs` and `transcribe::model_state`), a failure there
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
`crates/call/src/call/media.rs`, the row in `ui-rune/src/settings/audio.rs`): the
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
(`util::forced_colors`, `forced_color_note`), with Remove on your own
(`TeamsClient::remove_forced_colors`, also `api-probe uncolor`). An edit of a
message that mentions people notifies them again.

## The MCP server

The running app serves MCP (Streamable HTTP) on `127.0.0.1:7325/mcp` from
`crates/mcp/src/lib.rs`. It reads (Teams, the calendar, mail through Graph in
`crates/core/src/api/mail.rs`, and the calls recorded on this computer with
their transcripts, `crates/call/src/call/record.rs` and
`crates/call/src/transcribe.rs`), and its writes are drafts, filing and
inbox rules. Files in SharePoint and OneDrive (`crates/mcp/src/files.rs`):
`channel_files` lists a channel's Files tab, `read_file` reads a file by its
link through the shares API (a spreadsheet as its cells, rows numbered as
Excel numbers them, via `crates/model/src/sheet.rs`), and `file_link` gives the file's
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
time, each failure reported beside the rest (`crates/mcp/src/filing.rs` over
`crates/core/src/api/mail_filing.rs`; `api-probe mail-filing-roundtrip`
checks them live on a draft of its own). `mail_rules`, `mail_create_rule`, `mail_update_rule` and
`mail_delete_rule` manage Outlook's inbox rules (Graph `messageRules`, under
`MailboxSettings.ReadWrite`; `crates/mcp/src/rules.rs` over
`crates/core/src/api/mail_rules.rs`), and `mail_create_folder` makes a folder
for mail to be filed into; `api-probe mail-rule-roundtrip` checks them live on
one disabled rule of its own. Nothing is ever sent,
by Augie's decision: no tool posts to Teams or sends mail (the Graph token
has no Mail.Send). Sign-in is the app's own
OAuth server in `crates/mcp/src/auth.rs` (dynamic registration, PKCE, a card in the
app instead of a web page; the `/authorize` request is held until the user
answers it); tokens never expire and their hashes live in
`~/.local/share/teams-client/mcp-auth.json`, listed and revoked from
Settings, where the server can also be turned off (a pref; stopping drops
the listener and every connection).
An observer serves only with both its own `TEAMS_MCP_PORT` and a separate
`TEAMS_MCP_STORE`. Never use the user's port or list of authorized agents
for a test. See `ui-rune/src/mcp.rs` and the headless tests in
`ui-rune/tests/app/m6_mcp.rs`.
