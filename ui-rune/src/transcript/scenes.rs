//! Scenes of the message area's states the other scenes don't reach, for
//! the stills and tests that hold the Rune transcript against the GPUI
//! app's (`tests/app/parity_messages.rs`): invented messages added to the
//! fixtures' chats.

use teams_model::MessageVm;

use crate::state::{History, Pane, Teams};

/// The messages [`messages`] adds to the design review.
pub const QUOTES_ME: &str = "1793185800040";
pub const RUN_LATER: &str = "1793187000041";
pub const LINKS: &str = "1793187120042";
pub const FORWARD: &str = "1793187300044";
pub const FORCED: &str = "1793187600043";
pub const ON_ITS_WAY: &str = "pending-1793187660000";
/// The long address [`QUOTES_ME`] gives bare (drawn as
/// "design-review-preview-build-fixtures.example.com/chat/…e7d7f").
pub const LONG_ADDRESS: &str = "https://design-review-preview-build-fixtures.example.com/chat/00000000-0000-4000-8000-0000000e7d7f";

/// `added` after `pane`'s messages.
pub(crate) fn add(s: &mut Teams, pane: Pane, added: serde_json::Value) {
    match serde_json::from_value::<Vec<MessageVm>>(added) {
        Ok(added) => {
            if let Some(conv) = s.m.write().panes[pane.ix()].conv.as_mut()
                && let History::Known(messages) = &mut conv.history
            {
                messages.extend(added);
            }
            s.m.write().panes[pane.ix()].rev += 1;
        }
        Err(e) => log::warn!("a scene's messages didn't parse: {e}"),
    }
}

/// The design review with what the small parity fixes are about: Mira
/// answering a message of ours (its quote headed "You") with a mention of
/// us and of Lena and a long bare address; a later message of her run
/// (its time in the gutter under the pointer only); Lena's with two link
/// previews of a title and a site alone, one whose address her words
/// give; her forward of a note of Clara's with a file, boxed under who it
/// is from; ours with a forced colour, a mention and a reaction; and one
/// of ours on its way.
pub fn messages(s: &mut Teams) {
    *s = crate::scenes::compose();
    s.m.write().sidebar.names.insert("fx-priya".to_owned(), "Clara Novak".to_owned());
    add(
        s,
        Pane::Main,
        serde_json::json!([
            {
                "id": QUOTES_ME, "sender": "Mira Okafor", "sender_id": "fx-mira", "time": "Oct 28, 11:10 AM", "iso": "2026-10-28T11:10:00.000Z",
                "html": format!(r#"<p>Agreed. <a href="mention:0">Alex Brandt</a> can you and <a href="mention:1">Lena Hoffmann</a> check <a href="{LONG_ADDRESS}">{LONG_ADDRESS}</a> before then?</p>"#),
                "from_me": false, "reactions": [], "images": [],
                "reply": {"author": "Alex Brandt", "author_id": "fx-me", "preview": "Let's keep it and revisit with the theme work."}
            },
            {
                "id": RUN_LATER, "sender": "Mira Okafor", "sender_id": "fx-mira", "time": "Oct 28, 11:30 AM", "iso": "2026-10-28T11:30:00.000Z",
                "html": "<p>One more thing for the same review.</p>", "from_me": false, "reactions": [], "images": []
            },
            {
                "id": LINKS, "sender": "Lena Hoffmann", "sender_id": "fx-lena", "time": "Oct 28, 11:32 AM", "iso": "2026-10-28T11:32:00.000Z",
                "html": r#"<p>The notes are at <a href="https://www.example.com/notes">https://www.example.com/notes</a> and the handbook has the rest.</p>"#,
                "from_me": false, "reactions": [], "images": [],
                "links": [
                    {"url": "https://www.example.com/notes", "title": "Release notes", "description": "", "image_url": ""},
                    {"url": "https://docs.example.com/handbook/review", "title": "Design review handbook: how we run them, what to bring and who decides", "description": "", "image_url": ""}
                ]
            },
            {
                "id": FORWARD, "sender": "Lena Hoffmann", "sender_id": "fx-lena", "time": "Oct 28, 11:35 AM", "iso": "2026-10-28T11:35:00.000Z",
                "html": "<p>For Thursday.</p>\r\n<blockquote itemtype=\"http://schema.skype.com/Forward\">\r\n<p>The palette notes are final: two greys go, the accent stays.</p>\r\n</blockquote>",
                "from_me": false, "reactions": [], "images": [],
                "forwarded": {"sender_id": "fx-priya", "time": "2026-10-20T14:00:00.000Z", "thread_id": "19:fx-design-review@thread.v2", "message_id": "1793178000000"},
                "files": [{"name": "palette-notes.pdf", "ext": "pdf", "url": ""}]
            },
            {
                "id": FORCED, "sender": "Alex Brandt", "sender_id": "fx-me", "time": "Oct 28, 11:40 AM", "iso": "2026-10-28T11:40:00.000Z",
                "html": r#"<p>Pasted from a dark app, <a href="mention:0">Mira Okafor</a>.</p>"#, "from_me": true,
                "reactions": [["like", 2, false]], "images": [], "forced_colors": ["#f9f8fb"],
                "mentions": [{"itemid": "0", "mri": "8:orgid:fx-mira", "kind": "person"}]
            },
            {
                "id": ON_ITS_WAY, "sender": "Alex Brandt", "sender_id": "fx-me", "time": "Oct 28, 11:41 AM", "iso": "2026-10-28T11:41:00.000Z",
                "html": "<p>This one is on its way.</p>", "from_me": true, "reactions": [], "images": [], "pending": true
            }
        ]),
    );
}

/// [`messages`] in the flat column (Settings, Appearance, "Message
/// bubbles" off).
pub fn messages_flat(s: &mut Teams) {
    messages(s);
    s.m.write().prefs.own_bubbles = Some(false);
}

/// The post [`channel`] adds: its first bold line reads as its title.
pub const TITLED_POST: &str = "1761750800000";

/// The fixtures' channel with a post more, written with a bold first
/// line and no subject: each post a card under its author (ours too),
/// its replies' footer under its words.
pub fn channel(s: &mut Teams) {
    *s = crate::panel_scenes::channel();
    add(
        s,
        Pane::Main,
        serde_json::json!([{
            "id": TITLED_POST, "sender": "Mira Okafor", "sender_id": "fx-mira", "time": "Oct 29, 11:13 AM", "iso": "2025-10-29T15:13:20.000Z",
            "html": "<p><strong>Release notes for today</strong><br>The build is out and the docs are current.</p>",
            "from_me": false, "reactions": [], "images": [], "thread_root": TITLED_POST
        }]),
    );
}

/// [`channel`] in the flat column.
pub fn channel_flat(s: &mut Teams) {
    channel(s);
    s.m.write().prefs.own_bubbles = Some(false);
}
