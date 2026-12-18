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

/// The design review with what the small parity fixes are about: Sloane
/// answering a message of ours (its quote headed "You") with a mention of
/// us and of Clara and a long bare address; a later message of her run
/// (its time in the gutter under the pointer only); Clara's with two link
/// previews of a title and a site alone, one whose address her words
/// give; her forward of a note of Camille's with a file, boxed under who it
/// is from; ours with a forced colour, a mention and a reaction; and one
/// of ours on its way.
pub fn messages(s: &mut Teams) {
    *s = crate::scenes::compose();
    s.m.write().sidebar.names.insert("fx-priya".to_owned(), "Camille Durand".to_owned());
    add(
        s,
        Pane::Main,
        serde_json::json!([
            {
                "id": QUOTES_ME, "sender": "Sloane Avery", "sender_id": "fx-mira", "time": "Oct 28, 11:10 AM", "iso": "2026-10-28T11:10:00.000Z",
                "html": format!(r#"<p>Agreed. <a href="mention:0">Theo Hartley</a> can you and <a href="mention:1">Clara Whitmore</a> check <a href="{LONG_ADDRESS}">{LONG_ADDRESS}</a> before then?</p>"#),
                "from_me": false, "reactions": [], "images": [],
                "reply": {"author": "Theo Hartley", "author_id": "fx-me", "preview": "Let's keep it and revisit with the theme work."}
            },
            {
                "id": RUN_LATER, "sender": "Sloane Avery", "sender_id": "fx-mira", "time": "Oct 28, 11:30 AM", "iso": "2026-10-28T11:30:00.000Z",
                "html": "<p>One more thing for the same review.</p>", "from_me": false, "reactions": [], "images": []
            },
            {
                "id": LINKS, "sender": "Clara Whitmore", "sender_id": "fx-lena", "time": "Oct 28, 11:32 AM", "iso": "2026-10-28T11:32:00.000Z",
                "html": r#"<p>The notes are at <a href="https://www.example.com/notes">https://www.example.com/notes</a> and the handbook has the rest.</p>"#,
                "from_me": false, "reactions": [], "images": [],
                "links": [
                    {"url": "https://www.example.com/notes", "title": "Release notes", "description": "", "image_url": ""},
                    {"url": "https://docs.example.com/handbook/review", "title": "Design review handbook: how we run them, what to bring and who decides", "description": "", "image_url": ""}
                ]
            },
            {
                "id": FORWARD, "sender": "Clara Whitmore", "sender_id": "fx-lena", "time": "Oct 28, 11:35 AM", "iso": "2026-10-28T11:35:00.000Z",
                "html": "<p>For Thursday.</p>\r\n<blockquote itemtype=\"http://schema.skype.com/Forward\">\r\n<p>The palette notes are final: two greys go, the accent stays.</p>\r\n</blockquote>",
                "from_me": false, "reactions": [], "images": [],
                "forwarded": {"sender_id": "fx-priya", "time": "2026-10-20T14:00:00.000Z", "thread_id": "19:fx-design-review@thread.v2", "message_id": "1793178000000"},
                "files": [{"name": "palette-notes.pdf", "ext": "pdf", "url": ""}]
            },
            {
                "id": FORCED, "sender": "Theo Hartley", "sender_id": "fx-me", "time": "Oct 28, 11:40 AM", "iso": "2026-10-28T11:40:00.000Z",
                "html": r#"<p>Pasted from a dark app, <a href="mention:0">Sloane Avery</a>.</p>"#, "from_me": true,
                "reactions": [["like", 2, false]], "images": [], "forced_colors": ["#f9f8fb"],
                "mentions": [{"itemid": "0", "mri": "8:orgid:fx-mira", "kind": "person"}]
            },
            {
                "id": ON_ITS_WAY, "sender": "Theo Hartley", "sender_id": "fx-me", "time": "Oct 28, 11:41 AM", "iso": "2026-10-28T11:41:00.000Z",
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
            "id": TITLED_POST, "sender": "Sloane Avery", "sender_id": "fx-mira", "time": "Oct 29, 11:13 AM", "iso": "2025-10-29T15:13:20.000Z",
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

/// The design review with its members listed beside its messages (the
/// header's members button opened the panel): Sloane and us around, Clara
/// busy, Felix offline.
pub fn members(s: &mut Teams) {
    *s = crate::scenes::compose();
    s.m.write().prefs.extra.insert("members_panel".to_owned(), serde_json::Value::Bool(true));
    for (id, availability) in [("fx-mira", "Available"), ("fx-lena", "Busy"), ("fx-sam", "Offline")] {
        s.m.write().people.presence.insert(id.to_owned(), availability.to_owned());
    }
    s.m.write().people.mine = Some("Available".to_owned());
}

/// The fixtures' meeting chat, its meeting five minutes off on the
/// calendar: when it next is beside its name, Join, Meeting details and
/// its members' count at the bar's edge.
pub const MEETING_CHAT: &str = "19:meeting_fx-weekly-planning@thread.v2";
pub fn meeting_header(s: &mut Teams) {
    *s = crate::scenes::compose();
    s.open(Pane::Main, MEETING_CHAT, None);
    let now = s.ui.cal.now;
    let (start, end) = (now + chrono::Duration::minutes(5), now + chrono::Duration::minutes(40));
    let mut event = crate::cal_scenes::event("fx-ev-weekly-planning", "Weekly planning", start, end);
    event.online = true;
    event.join_url = Some("https://teams.microsoft.com/l/meetup-join/19%3ameeting_fx-weekly-planning%40thread.v2/0".to_owned());
    event.chat_id = Some(MEETING_CHAT.to_owned());
    s.m.write().calendar.events.push(event);
}

/// A person's chat: their presence by their name, Call and Add people at
/// the bar's edge.
pub fn person_header(s: &mut Teams) {
    *s = crate::scenes::compose();
    s.open(Pane::Main, "19:fx-me_fx-mira@unq.gbl.spaces", None);
    s.m.write().people.presence.insert("fx-mira".to_owned(), "Available".to_owned());
}

/// A new 1:1 starts with a service event naming the creator and us.
pub fn new_dm(s: &mut Teams) {
    person_header(s);
    let mut model = s.m.write();
    let Some(conv) = model.conv_mut(Pane::Main) else { return };
    let Some(first) = conv.messages().first().cloned() else { return };
    let mut notice = first.clone();
    notice.id = "1793195999999".into();
    notice.html.clear();
    notice.member_event = Some(teams_model::MemberEvent {
        added: true, initiator: Some("fx-mira".into()), targets: vec!["fx-mira".into(), "fx-me".into()], history: None,
    });
    conv.history = History::Known(vec![notice, first]);
}
