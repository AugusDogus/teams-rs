//! The transcript as the GPUI app draws it, on the synthetic showcase
//! chat (`tests/fixtures/msg-19_fx_showcase_thread_v2.json`): every message
//! with its own header, day dividers, the "New messages" line, landing on
//! the first unread message, the jump back to the newest, the typing line,
//! links, reactions, replies and files.

use rune::{ElementInfo, Runtime};
use teams_core::realtime::{PushKind, PushMessage, TrouterEvent};
use teams_rune::testing::{self, SHOWCASE, element, settle, showcase, tap};
use teams_rune::{Pane, Teams};

/// The showcase's messages, by their place in it.
const MEMBER_ADDED: &str = "1761663600000";
const TOMAS: &str = "1761663900000";
const MIRA_PICTURE: &str = "1761664800000";
const MIRA_EMOJI: &str = "1761665100000";
const LENA_SUBJECT: &str = "1761665400000";
const FIRST: &str = "1761577200000";

fn shown(state: Teams) -> Runtime<Teams> {
    let mut rt = testing::runtime(state);
    settle(&mut rt);
    rt
}

/// Bring message `id`'s row into view and let it settle.
fn reveal(rt: &mut Runtime<Teams>, id: &str) {
    let key = format!("m-{id}");
    rt.update(|_, tx| tx.scroll_into_view(key.clone()));
    settle(rt);
}

/// The built elements of message `id`'s row.
fn row_elements(rt: &Runtime<Teams>, id: &str) -> Vec<ElementInfo> {
    let row = element(rt, &format!("m-{id}")).path;
    rt.elements().into_iter().filter(|e| e.path == row || e.path.starts_with(&format!("{row}/"))).collect()
}

/// The text keyed `key` in message `id`'s row.
fn text_in(rt: &Runtime<Teams>, id: &str, key: &str) -> ElementInfo {
    row_elements(rt, id).into_iter().find(|e| e.key.as_deref() == Some(key)).unwrap_or_else(|| panic!("no {key} in m-{id}"))
}

#[test]
fn every_message_keeps_its_own_header_as_the_gpui_app_draws_it() {
    let rt = shown(showcase());
    // Two in a row from Mira: no grouping, each has her name and its time.
    for id in [MIRA_PICTURE, MIRA_EMOJI] {
        assert_eq!(text_in(&rt, id, "hdr").text.as_deref(), Some("Mira Okafor"));
        assert!(row_elements(&rt, id).iter().any(|e| e.key.as_deref() == Some("hdr.time")));
    }
    // Ours has no name, its time under the bubble.
    let mine = text_in(&rt, "1761665700000", "hdr");
    assert_eq!(mine.text.as_deref(), Some("Oct 28, 10:35 AM"));
    let bubble = text_in(&rt, "1761665700000", "b0.0").rect;
    assert!(mine.rect[1] >= bubble[1] + bubble[3], "under it: {:?} {bubble:?}", mine.rect);
}

#[test]
fn each_day_is_divided_once_above_its_first_message() {
    let mut rt = shown(showcase());
    let mut days = Vec::new();
    let ids: Vec<String> = rt.state.m.panes[0].conv.as_ref().map(|c| c.messages().iter().map(|m| m.id.clone()).collect()).unwrap_or_default();
    for id in &ids {
        reveal(&mut rt, id);
        if let Some(day) = row_elements(&rt, id).into_iter().find(|e| e.key.as_deref() == Some("day")) {
            let label = rt.elements().into_iter().filter(|e| e.path.starts_with(&format!("{}/", day.path))).find_map(|e| e.text);
            days.push((id.clone(), label));
        }
    }
    assert_eq!(days, vec![(FIRST.to_owned(), Some("Oct 27, 2025".to_owned())), (MEMBER_ADDED.to_owned(), Some("Oct 28, 2025".to_owned()))]);
}

#[test]
fn the_new_messages_line_is_over_the_first_unread_message_from_someone_else() {
    let mut rt = shown(showcase());
    let ids: Vec<String> = rt.state.m.panes[0].conv.as_ref().map(|c| c.messages().iter().map(|m| m.id.clone()).collect()).unwrap_or_default();
    let mut lines = Vec::new();
    for id in &ids {
        reveal(&mut rt, id);
        if row_elements(&rt, id).iter().any(|e| e.key.as_deref() == Some("new-messages")) {
            lines.push(id.clone());
        }
    }
    assert_eq!(lines, vec![TOMAS.to_owned()]);

    // Read up to Lena's last: the only message after it is ours, so no line.
    let mut s = showcase();
    if let Some(conv) = s.m.panes[0].conv.as_mut() {
        conv.unread_after = LENA_SUBJECT.parse().ok();
    }
    let rt = shown(s);
    assert!(rt.elements().iter().all(|e| e.key.as_deref() != Some("new-messages")));
}

#[test]
fn a_chat_opened_unread_lands_on_its_first_unread_message_with_context_above() {
    let mut s = showcase();
    s.jump_to_first_unread(Pane::Main);
    let rt = shown(s);
    let viewport = element(&rt, "transcript").rect;
    let row = element(&rt, &format!("m-{TOMAS}")).rect;
    assert!((row[1] - viewport[1] - teams_rune::JUMP_CONTEXT).abs() < 1.0, "48 pt under the top: {row:?} in {viewport:?}");
    assert!(!rt.state.jumping(Pane::Main));
}

#[test]
fn tapping_an_unread_chat_in_the_sidebar_lands_on_where_it_was_read_to() {
    let chat = "19:fx-me_fx-mira@unq.gbl.spaces";
    let mut s = testing::fixtures();
    // Read up to its third message.
    let read_to = s.svc.cache.load::<Vec<teams_model::MessageVm>>(&teams_rune::Cache::messages_file(chat)).and_then(|m| m.get(2).map(|m| m.id.clone()));
    let read_to: Option<i64> = read_to.and_then(|id| id.parse().ok());
    for c in s.m.sidebar.rows_of_mut(chat) {
        c.unread = true;
        c.read_until = read_to;
    }
    let mut rt = shown(s);
    tap(&mut rt, &format!("c-{chat}"));
    settle(&mut rt);
    let conv = rt.state.m.panes[0].conv.as_ref().map(|c| (c.unread_after, c.messages().iter().find(|m| !m.from_me && m.id.parse::<i64>().ok() > read_to).map(|m| m.id.clone())));
    let Some((after, Some(first))) = conv else { panic!("no unread message from someone else") };
    assert_eq!(after, read_to);
    assert!(row_elements(&rt, &first).iter().any(|e| e.key.as_deref() == Some("new-messages")));
    let viewport = element(&rt, "transcript").rect;
    let row = element(&rt, &format!("m-{first}")).rect;
    let content = element(&rt, "messages").rect;
    let at_end = (content[1] + content[3] - viewport[1] - viewport[3]).abs() < 1.0;
    // On it with context above, unless the end of the chat stops it short.
    assert!((row[1] - viewport[1] - teams_rune::JUMP_CONTEXT).abs() < 1.0 || at_end, "{row:?} in {viewport:?}");
    assert!(row[1] >= viewport[1] && row[1] < viewport[1] + viewport[3], "in view: {row:?} in {viewport:?}");
}

#[test]
fn far_from_the_bottom_a_button_goes_back_to_the_newest() {
    let mut rt = shown(showcase());
    assert!(rt.find("jump-to-latest").is_none(), "at the bottom, no button");
    let (x, y) = rt.find("transcript").unwrap_or_default();
    for _ in 0..12 {
        rt.wheel(x, y, 200.0);
        rt.frame(1.0 / 60.0);
    }
    settle(&mut rt);
    assert!(rt.state.ui.transcript.far[0], "far from the bottom");
    tap(&mut rt, "jump-to-latest");
    settle(&mut rt);
    let viewport = element(&rt, "transcript").rect;
    let content = element(&rt, "messages").rect;
    assert!((content[1] + content[3] - viewport[1] - viewport[3]).abs() < 1.0, "back at the bottom");
    assert!(rt.find("jump-to-latest").is_none(), "and the button is gone");
}

#[test]
fn the_typing_line_names_who_types_until_they_send() {
    let mut s = showcase();
    s.note_typing(SHOWCASE, "8:orgid:fx-sam", "", false);
    let mut rt = shown(s);
    assert!(rt.find("typing").is_none());
    let typing = |mri: &str, name: &str| TrouterEvent {
        conversation_id: SHOWCASE.to_owned(),
        kind: PushKind::Typing { sender_mri: mri.to_owned(), sender_name: name.to_owned(), active: true },
    };
    rt.update_if(|s, _| s.on_pushes(vec![typing("8:orgid:fx-tomas", "Tomas Varga"), typing("8:orgid:fx-mira", "Mira Okafor")]));
    settle(&mut rt);
    assert_eq!(element(&rt, "typing").text.as_deref(), Some("Tomas and Mira are typing…"));
    let sent = PushMessage {
        id: "1761666000000".into(),
        sender_name: "Tomas Varga".into(),
        sender_mri: "8:orgid:fx-tomas".into(),
        content: "<p>done</p>".into(),
        message_type: "RichText/Html".into(),
        mentions: Vec::new(),
        reply_to: None,
    };
    rt.update_if(|s, _| s.on_pushes(vec![TrouterEvent { conversation_id: SHOWCASE.to_owned(), kind: PushKind::Message(sent) }]));
    settle(&mut rt);
    assert_eq!(element(&rt, "typing").text.as_deref(), Some("Mira is typing…"));
}

#[test]
fn links_open_their_chat_here_and_anything_else_outside() {
    let mut rt = shown(showcase());
    let channel = "19:fx-eng-general@thread.tacv2";
    rt.update(|s, tx| s.open_link(&format!("https://teams.microsoft.com/l/channel/{}/General?groupId=fx", channel.replace(':', "%3a").replace('@', "%40")), tx));
    settle(&mut rt);
    assert_eq!(rt.state.open_id(Pane::Main), Some(channel), "a channel in the sidebar opens here");
    assert!(rt.take_url_requests().is_empty());
    let meeting = "https://teams.microsoft.com/l/meetup-join/19%3ameeting_fx%40thread.v2/0";
    rt.update(|s, tx| s.open_link(meeting, tx));
    rt.update(|s, tx| s.open_link("mention:0", tx));
    rt.update(|s, tx| s.open_link("https://example.com/build/42", tx));
    settle(&mut rt);
    assert_eq!(rt.take_url_requests(), vec![meeting.to_owned(), "https://example.com/build/42".to_owned()]);
}

#[test]
fn reactions_replies_and_files_are_drawn_read_only() {
    let mut rt = shown(showcase());
    reveal(&mut rt, FIRST);
    let texts: Vec<String> = row_elements(&rt, FIRST).into_iter().filter_map(|e| e.text).collect();
    assert!(texts.iter().any(|t| t == "👍") && texts.iter().any(|t| t == "3") && texts.iter().any(|t| t == "❤️"), "{texts:?}");
    reveal(&mut rt, LENA_SUBJECT);
    let texts: Vec<String> = row_elements(&rt, LENA_SUBJECT).into_iter().filter_map(|e| e.text).collect();
    assert!(texts.iter().any(|t| t == "2 replies") && texts.iter().any(|t| t == "Design sync moved"), "{texts:?}");
    reveal(&mut rt, "1761664500000");
    let texts: Vec<String> = row_elements(&rt, "1761664500000").into_iter().filter_map(|e| e.text).collect();
    assert!(texts.iter().any(|t| t == "avatar-sizes.fig") && texts.iter().any(|t| t == "FIG") && texts.iter().any(|t| t == "[Image]"), "{texts:?}");
}
