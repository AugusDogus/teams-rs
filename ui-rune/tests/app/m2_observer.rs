//! The observer's data path, offline: pushes, `/updates` payloads, pages and
//! write refusals fed through the named methods the network calls, over the
//! synthetic fixtures. Nothing here reaches the network (the backend is
//! offline, so nothing the methods ask for goes out).

use rune::Runtime;
use serde_json::json;
use teams_core::api::Refused;
use teams_core::api::models::{MessagesPage, PostsResponse, UpdatesResponse};
use teams_core::realtime::{PushKind, PushMessage, TrouterEvent};
use teams_rune::testing::{self, DESIGN_REVIEW, element, fixture_me, fixtures, keys, settle, tap};
use teams_rune::{Fetch, Link, Older, Pane, Status, Teams, Write};
use teams_model::SideRow;

const MIRA: &str = "19:fx-me_fx-mira@unq.gbl.spaces";
const TOMAS: &str = "19:fx-me_fx-tomas@unq.gbl.spaces";
const BUILDS: &str = "19:fx-eng-builds@thread.tacv2";
/// Newer than every fixture message (2026-10-29, ids are send times in ms).
const NEW_ID: i64 = 1_793_300_000_000;

/// The fixtures' window, signed in as the fixtures' user.
fn window() -> Runtime<Teams> {
    let mut state = fixtures();
    state.m.write().me = fixture_me();
    testing::runtime(state)
}

fn push(conv: &str, id: i64, from: &str, html: &str) -> TrouterEvent {
    let message = PushMessage {
        id: id.to_string(),
        sender_name: "Someone".to_owned(),
        sender_mri: format!("8:orgid:{from}"),
        content: html.to_owned(),
        message_type: "RichText/Html".to_owned(),
        mentions: Vec::new(),
        reply_to: None,
    };
    TrouterEvent { conversation_id: conv.to_owned(), kind: PushKind::Message(message) }
}

fn updates(value: serde_json::Value) -> UpdatesResponse {
    serde_json::from_value(value).unwrap_or_else(|e| panic!("an /updates payload: {e}"))
}

/// A 1:1 chat with `who` (`name`) as `/updates` names it, its last message
/// `id`.
fn chat_json(conv: &str, who: &str, name: &str, id: i64, read: bool) -> serde_json::Value {
    json!({
        "id": conv, "isRead": read, "isOneOnOne": true,
        "members": [{"mri": "8:orgid:fx-me"}, {"mri": format!("8:orgid:{who}")}],
        "lastMessage": {
            "id": id.to_string(), "content": "<p>See you there</p>", "imDisplayName": name,
            "composeTime": "2026-10-29T10:00:00.000Z", "messageType": "RichText/Html", "from": format!("8:orgid:{who}")
        }
    })
}

fn message_json(id: i64, who: &str, text: &str) -> serde_json::Value {
    json!({
        "id": id.to_string(), "type": "Message", "messagetype": "RichText/Html",
        "from": format!("https://x/v1/users/ME/contacts/8:orgid:{who}"), "imdisplayname": "Sloane Avery",
        "content": format!("<p>{text}</p>"), "composetime": "2026-10-29T10:00:00.000Z"
    })
}

fn page(messages: Vec<serde_json::Value>) -> MessagesPage {
    let messages = serde_json::from_value(json!(messages)).unwrap_or_else(|e| panic!("messages: {e}"));
    MessagesPage { messages, sync_state: Some("https://x/sync".to_owned()), backward_link: Some("https://x/older".to_owned()) }
}

/// The chat rows in Recent, in order.
fn recent_rows(rt: &Runtime<Teams>) -> Vec<String> {
    let rows = &rt.state.m.read().sidebar.rows;
    let start = rows.iter().position(|r| matches!(r, SideRow::Section { key, .. } if key == "__recent")).unwrap_or(rows.len());
    rows[start..].iter().filter_map(|r| if let SideRow::Conv(c) = r { Some(c.id.clone()) } else { None }).collect()
}

fn chat(rt: &Runtime<Teams>, id: &str) -> teams_model::ChatVm {
    rt.state.m.read().sidebar.find(id).cloned().unwrap_or_else(|| panic!("{id} isn't listed"))
}

/// How far the transcript's content ends below its viewport's bottom.
fn below_bottom(rt: &Runtime<Teams>) -> f32 {
    let viewport = element(rt, "transcript").rect;
    let content = element(rt, "messages").rect;
    (content[1] + content[3]) - (viewport[1] + viewport[3])
}

#[test]
fn revisiting_a_direct_chat_draws_its_page_before_the_refresh() {
    for role in [teams_rune::Role::Observer { live_refused: None }, teams_rune::Role::Live] {
        // Keep the requests queued. No response can reach the window until
        // this test supplies it.
        let (state, _net) = testing::online_as(fixtures(), role);
        let mut rt = testing::runtime(state);
        tap(&mut rt, &format!("c-{TOMAS}"));
        let first = page(vec![message_json(NEW_ID, "fx-tomas", "Already loaded")]);
        rt.update_if(|s, _| s.on_page(Pane::Main, TOMAS, false, Ok(first)));
        settle(&mut rt);
        tap(&mut rt, &format!("c-{MIRA}"));
        assert_eq!(rt.state.open_id(Pane::Main).as_deref(), Some(MIRA));
        // The observer never wrote a file. Evict the live fixture's copy
        // to prove it doesn't need to read one either.
        if let teams_rune::Cache::Fixtures(files) = &mut rt.state.svc.cache {
            assert_eq!(files.remove(&teams_rune::Cache::messages_file(TOMAS)).is_some(), rt.state.writes_caches());
        }
        tap(&mut rt, &format!("c-{TOMAS}"));
        let key = format!("m-{NEW_ID}");
        assert!(rt.elements().iter().any(|e| e.path.contains(&key) && e.text.as_deref() == Some("Already loaded")), "message visible in the click frame");
        assert!(rt.state.m.read().panes[0].conv.as_ref().is_some_and(|c| c.net.fetch == Fetch::Busy));
        let updated = page(vec![message_json(NEW_ID, "fx-tomas", "The edit")]);
        rt.update_if(|s, _| s.on_page(Pane::Main, TOMAS, false, Ok(updated)));
        rt.frame(1.0 / 60.0);
        assert!(rt.elements().iter().any(|e| e.path.contains(&key) && e.text.as_deref() == Some("The edit")));
    }
}

#[test]
fn a_push_for_an_edit_or_delete_invalidates_the_previous_chat() {
    let mut rt = window();
    tap(&mut rt, &format!("c-{TOMAS}"));
    let first = page(vec![message_json(NEW_ID, "fx-tomas", "Old words")]);
    rt.update_if(|s, _| s.on_page(Pane::Main, TOMAS, false, Ok(first)));
    settle(&mut rt);
    tap(&mut rt, &format!("c-{MIRA}"));
    rt.update_if(|s, _| s.on_pushes(vec![TrouterEvent { conversation_id: TOMAS.into(), kind: PushKind::Update }]));
    tap(&mut rt, &format!("c-{TOMAS}"));
    assert!(rt.find(&format!("m-{NEW_ID}")).is_none());
}

#[test]
fn a_push_appended_since_the_last_page_is_not_cached_as_a_settled_page() {
    let mut rt = window();
    tap(&mut rt, &format!("c-{TOMAS}"));
    let first = page(vec![message_json(NEW_ID, "fx-tomas", "Old words")]);
    rt.update_if(|s, _| s.on_page(Pane::Main, TOMAS, false, Ok(first)));
    settle(&mut rt);
    rt.update_if(|s, _| s.on_pushes(vec![push(TOMAS, NEW_ID + 1, "fx-tomas", "<p>Still waiting for the refresh</p>")]));
    let count = |rt: &Runtime<Teams>| rt.state.m.read().panes[0].conv.as_ref().map_or(0, |c| c.messages().len());
    assert_eq!(count(&rt), 2);
    tap(&mut rt, &format!("c-{MIRA}"));
    tap(&mut rt, &format!("c-{TOMAS}"));
    assert_eq!(count(&rt), 0);
}

#[test]
fn a_direct_chat_preview_cannot_outlive_an_authoritative_refresh() {
    for replacement in [vec![], vec![message_json(NEW_ID + 1, "fx-tomas", "Only this remains")]] {
        let mut s = fixtures();
        s.open(Pane::Main, TOMAS, None);
        s.on_page(Pane::Main, TOMAS, false, Ok(page(vec![message_json(NEW_ID, "fx-tomas", "Removed")])));
        s.open(Pane::Main, MIRA, None);
        s.open(Pane::Main, TOMAS, None);
        let ids = |s: &Teams| s.m.read().panes[0].conv.as_ref().expect("open").messages().iter().map(|m| m.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&s), [NEW_ID.to_string()]);
        let expected = replacement.iter().map(|m| m["id"].as_str().expect("message id").to_owned()).collect::<Vec<_>>();
        let mut latest = page(replacement);
        latest.backward_link = None;
        s.on_page(Pane::Main, TOMAS, false, Ok(latest));
        assert_eq!(ids(&s), expected, "the previous page is just a preview");
    }
}

#[test]
fn a_direct_chat_refresh_keeps_new_pushes_and_pending_sends_but_drops_the_preview() {
    let mut s = fixtures();
    s.m.write().me = fixture_me();
    s.open(Pane::Main, TOMAS, None);
    s.on_page(Pane::Main, TOMAS, false, Ok(page(vec![message_json(NEW_ID, "fx-tomas", "Removed")])));
    s.composer_mut(Pane::Main).set_text("My draft");
    s.open(Pane::Main, MIRA, None);
    s.open(Pane::Main, TOMAS, None);
    assert_eq!(s.composer(Pane::Main).text(), "My draft");
    s.svc.offline_mode = teams_core::api::Mode::Live;
    assert!(s.send_now(Pane::Main));
    s.on_pushes(vec![push(TOMAS, NEW_ID + 1, "fx-tomas", "<p>Unedited</p>"), push(TOMAS, NEW_ID + 2, "fx-tomas", "<p>Pushed</p>")]);
    s.on_page(Pane::Main, TOMAS, false, Ok(page(vec![message_json(NEW_ID + 1, "fx-tomas", "Edited")])));
    let m = s.m.read();
    let rows = m.panes[0].conv.as_ref().expect("open").messages();
    assert_eq!(rows.len(), 3);
    assert!(rows[0].html.contains("Edited"));
    assert!(rows[1].html.contains("Pushed"));
    assert!(rows[2].pending && rows[2].html.contains("My draft"));
}

#[test]
fn a_direct_chat_refresh_missing_a_new_push_is_not_itself_a_settled_page() {
    let mut s = fixtures();
    s.open(Pane::Main, TOMAS, None);
    s.on_page(Pane::Main, TOMAS, false, Ok(page(vec![message_json(NEW_ID, "fx-tomas", "Removed")])));
    s.open(Pane::Main, MIRA, None);
    s.open(Pane::Main, TOMAS, None);
    s.on_pushes(vec![push(TOMAS, NEW_ID + 2, "fx-tomas", "<p>New push</p>")]);
    s.on_page(Pane::Main, TOMAS, false, Ok(page(vec![message_json(NEW_ID + 1, "fx-tomas", "Older response")])));
    assert_eq!(s.m.read().panes[0].conv.as_ref().expect("open").messages().len(), 2);
    s.open(Pane::Main, MIRA, None);
    s.open(Pane::Main, TOMAS, None);
    assert!(s.m.read().panes[0].conv.as_ref().expect("open").messages().is_empty());
}

#[test]
fn a_direct_chat_changed_while_open_cannot_be_reused_after_an_empty_delta() {
    let mut s = fixtures();
    s.m.write().me = fixture_me();
    s.open(Pane::Main, TOMAS, None);
    s.on_page(Pane::Main, TOMAS, false, Ok(page(vec![message_json(NEW_ID, "fx-tomas", "Stale")])));
    let changed = chat_json(TOMAS, "fx-tomas", "Tobias Lindgren", NEW_ID + 1, false);
    s.on_updates(false, Ok(updates(json!({"chats": [changed], "teams": [], "metadata": {"syncToken": "t2"}}))));
    s.on_page(Pane::Main, TOMAS, true, Ok(page(vec![])));
    s.open(Pane::Main, MIRA, None);
    s.open(Pane::Main, TOMAS, None);
    assert!(s.m.read().panes[0].conv.as_ref().expect("open").messages().is_empty());
}

#[test]
fn a_new_message_moves_its_chat_to_the_top_as_unread() {
    let mut rt = window();
    assert_ne!(recent_rows(&rt).first().map(String::as_str), Some(TOMAS));
    assert!(!chat(&rt, TOMAS).unread);
    rt.update_if(|s, _| s.on_pushes(vec![push(TOMAS, NEW_ID, "fx-tomas", "<p>Are we still on for Friday?</p>")]));
    rt.frame(1.0 / 60.0);

    assert_eq!(recent_rows(&rt).first().map(String::as_str), Some(TOMAS), "first in Recent");
    let row = chat(&rt, TOMAS);
    assert!(row.unread, "unread");
    assert_eq!(row.preview, "Are we still on for Friday?");
    assert_eq!(row.last_id.as_deref(), Some(NEW_ID.to_string().as_str()));
    // And it draws there: right under Recent's heading, once it has slid
    // there from where it was drawn (rune slides reordered rows since
    // 9802277, the kit look's "what the service changes moves" rule).
    settle(&mut rt);
    let heading = element(&rt, "h-__recent").rect;
    let drawn = element(&rt, &format!("c-{TOMAS}")).rect;
    assert!((drawn[1] - (heading[1] + heading[3])).abs() < 1.0, "under the heading: {drawn:?} vs {heading:?}");
}

#[test]
fn our_own_message_and_one_in_the_focused_open_chat_stay_read() {
    let mut rt = window();
    rt.update_if(|s, _| s.on_pushes(vec![push(TOMAS, NEW_ID, "fx-me", "<p>On my way</p>")]));
    assert!(!chat(&rt, TOMAS).unread, "ours");
    assert_eq!(chat(&rt, TOMAS).preview, "You: On my way");

    tap(&mut rt, &format!("c-{DESIGN_REVIEW}"));
    rt.state.on_focus(true);
    rt.update_if(|s, _| s.on_pushes(vec![push(DESIGN_REVIEW, NEW_ID + 1, "fx-lena", "<p>Pushed</p>")]));
    assert!(!chat(&rt, DESIGN_REVIEW).unread, "seen in the open chat");
}

#[test]
fn an_open_chat_appends_a_pushed_message_and_stays_at_the_bottom() {
    let mut rt = window();
    tap(&mut rt, &format!("c-{DESIGN_REVIEW}"));
    settle(&mut rt);
    assert!(below_bottom(&rt).abs() < 0.5, "at the bottom: {}", below_bottom(&rt));
    let before = rt.state.m.read().panes[0].conv.as_ref().map_or(0, |c| c.messages().len());

    rt.update_if(|s, _| s.on_pushes(vec![push(DESIGN_REVIEW, NEW_ID, "fx-lena", "<p>One more thing before Friday</p>")]));
    settle(&mut rt);

    let model = rt.state.m.read();
    let conv = model.panes[0].conv.as_ref().unwrap_or_else(|| panic!("nothing open"));
    assert_eq!(conv.messages().len(), before + 1);
    let key = format!("m-{NEW_ID}");
    assert_eq!(conv.messages().last().map(|m| format!("m-{}", m.id)), Some(key.clone()), "last");
    drop(model);
    let viewport = element(&rt, "transcript").rect;
    let row = element(&rt, &key).rect;
    assert!(row[1] >= viewport[1] && row[1] + row[3] <= viewport[1] + viewport[3] + 0.5, "it shows: {row:?} in {viewport:?}");
    assert!(below_bottom(&rt).abs() < 0.5, "still at the bottom: {}", below_bottom(&rt));
    let texts: Vec<String> = rt.elements().into_iter().filter(|e| e.path.contains(&key)).filter_map(|e| e.text).collect();
    assert!(texts.iter().any(|t| t == "One more thing before Friday"), "{texts:?}");

    // The same message from the service (the refresh after the burst)
    // doesn't show twice.
    rt.update_if(|s, _| s.on_pushes(vec![push(DESIGN_REVIEW, NEW_ID, "fx-lena", "<p>One more thing before Friday</p>")]));
    assert_eq!(rt.state.m.read().panes[0].conv.as_ref().map_or(0, |c| c.messages().len()), before + 1);
}

#[test]
fn a_read_elsewhere_clears_the_badge_once_it_covers_the_last_message() {
    let mut rt = window();
    rt.update_if(|s, _| s.on_pushes(vec![push(TOMAS, NEW_ID, "fx-tomas", "<p>Hi</p>")]));
    let read = |id: i64| TrouterEvent { conversation_id: TOMAS.to_owned(), kind: PushKind::Read { last_read_id: id } };
    rt.update_if(|s, _| s.on_pushes(vec![read(NEW_ID - 1)]));
    assert!(chat(&rt, TOMAS).unread, "read up to an older one");
    rt.update_if(|s, _| s.on_pushes(vec![read(NEW_ID)]));
    assert!(!chat(&rt, TOMAS).unread, "read up to the last");
}

#[test]
fn a_partial_updates_payload_never_empties_a_populated_sidebar() {
    let mut rt = window();
    rt.state.m.write().status = Status::Observer(Link::default());
    let before = rt.state.m.read().sidebar.rows.clone();
    assert!(before.len() > 20);

    // Plainly partial: no chats and no teams, though not flagged.
    rt.update_if(|s, _| s.on_updates(true, Ok(updates(json!({"chats": [], "teams": [], "metadata": {"syncToken": "t1"}})))));
    rt.frame(1.0 / 60.0);
    assert!(rt.state.m.read().sidebar.rows == before, "the sidebar is as it was");
    assert!(rt.find(&format!("c-{MIRA}")).is_some());
    // Not a real cold refresh: the next is cold again.
    assert!(rt.state.m.read().sync.updates.token.is_none() && rt.state.m.read().sync.updates.cold_due.is_none());
    let line = element(&rt, "status-text").text.unwrap_or_default();
    assert!(line.contains("online") && line.contains("partial list at") && !line.contains("refreshed"), "{line}");

    // Flagged partial, with one chat: that chat is folded in, the rest kept.
    let flagged = json!({"chats": [chat_json(MIRA, "fx-mira", "Sloane Avery", NEW_ID, true)], "teams": [], "metadata": {"isPartialData": true}});
    rt.update_if(|s, _| s.on_updates(true, Ok(updates(flagged))));
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.m.read().sidebar.recent.len(), 24, "every chat kept");
    assert_eq!(rt.state.m.read().sidebar.teams.len(), 2, "and the teams");
    assert_eq!(chat(&rt, MIRA).preview, "See you there", "the chat it named is folded in");
    assert!(!chat(&rt, MIRA).unread);
}

#[test]
fn a_cold_refresh_rebuilds_the_sidebar_and_a_failed_one_keeps_it() {
    let mut rt = window();
    rt.state.m.write().status = Status::Observer(Link::default());
    rt.update_if(|s, _| s.on_updates(true, Err(anyhow::anyhow!("updates request failed"))));
    rt.frame(1.0 / 60.0);
    assert!(rt.find(&format!("c-{MIRA}")).is_some(), "kept");
    let line = element(&rt, "status-text").text.unwrap_or_default();
    assert!(line.starts_with("Observer, read-only") && line.contains("offline: updates request failed"), "{line}");

    let cold = json!({
        "chats": [chat_json(MIRA, "fx-mira", "Sloane Avery", NEW_ID, false), chat_json(TOMAS, "fx-tomas", "Tobias Lindgren", NEW_ID - 5, true)],
        "teams": [],
        "conversationFolders": {"conversationFolders": [], "conversationFolderOrder": []},
        "metadata": {"syncToken": "t2"}
    });
    rt.update_if(|s, _| s.on_updates(true, Ok(updates(cold))));
    rt.frame(1.0 / 60.0);
    assert_eq!(recent_rows(&rt), vec![MIRA.to_owned(), TOMAS.to_owned()], "the service's list");
    assert_eq!(chat(&rt, MIRA).title, "Sloane Avery", "titled from the name its last message came with");
    assert_eq!(chat(&rt, TOMAS).title, "Tobias Lindgren");
    assert_eq!(rt.state.m.read().sync.updates.token.as_deref(), Some("t2"));
    let line = element(&rt, "status-text").text.unwrap_or_default();
    assert!(line.contains("online") && line.contains("refreshed") && !line.contains("offline") && !line.contains("partial"), "{line}");

    // An empty delta is nothing changed, not a partial list, and does not
    // redraw an already-online window.
    let before_line = element(&rt, "status-text").text.unwrap_or_default();
    assert!(!rt.update_if(|s, _| s.on_updates(false, Ok(updates(json!({"chats": [], "teams": [], "metadata": {"syncToken": "t3"}}))))));
    rt.frame(1.0 / 60.0);
    assert_eq!(recent_rows(&rt).len(), 2, "kept");
    assert_eq!(rt.state.m.read().sync.updates.token.as_deref(), Some("t3"), "the next is a delta from it");
    let line = element(&rt, "status-text").text.unwrap_or_default();
    assert_eq!(line, before_line, "unchanged status line");
    assert!(line.contains("refreshed") && !line.contains("partial"), "{line}");
}

#[test]
fn offline_there_is_no_status_bar() {
    let rt = window();
    assert!(rt.find("status").is_none());
}

#[test]
fn a_refused_read_mark_leaves_the_chat_read_here_and_is_not_asked_again() {
    let mut rt = window();
    assert!(chat(&rt, MIRA).unread);
    tap(&mut rt, &format!("c-{MIRA}"));
    assert!(!chat(&rt, MIRA).unread, "opening it reads it here");
    let cached = rt.state.m.read().panes[0].conv.as_ref().map_or(0, |c| c.messages().len());
    assert!(cached > 0);

    // Its newest page lands: the chat is marked read up to it.
    let messages = vec![message_json(NEW_ID - 20, "fx-mira", "Earlier"), message_json(NEW_ID - 10, "fx-mira", "Newest")];
    rt.update_if(|s, _| s.on_page(Pane::Main, MIRA, false, Ok(page(messages))));
    settle(&mut rt);
    assert!(rt.find(&format!("m-{}", NEW_ID - 10)).is_some(), "the page shows");
    assert_eq!(rt.state.m.read().sync.read_marked.get(MIRA), Some(&(NEW_ID - 10)));
    let model = rt.state.m.read();
    let conv = model.panes[0].conv.as_ref().unwrap_or_else(|| panic!("nothing open"));
    assert_eq!(conv.net.read_sent, Some(NEW_ID - 10));
    assert_eq!(conv.net.older, Older::Next("https://x/older".to_owned()));
    drop(model);

    // The observer's client refuses it.
    let refused = Refused { what: "marking a chat read", conv: None, canary: false };
    rt.update_if(|s, _| s.on_read_mark(MIRA, NEW_ID - 10, Err(refused.into())));
    assert!(!rt.state.svc.writes.allowed(Write::ReadMark), "not asked for again");
    assert!(!chat(&rt, MIRA).unread, "still read here");

    // A delta that lags the read still says unread: it stays read.
    let lagging = json!({"chats": [chat_json(MIRA, "fx-mira", "Sloane Avery", NEW_ID - 10, false)], "metadata": {}});
    rt.update_if(|s, _| s.on_updates(false, Ok(updates(lagging))));
    assert!(!chat(&rt, MIRA).unread, "what was read here stays read");
    // A newer message is unread again.
    let newer = json!({"chats": [chat_json(MIRA, "fx-mira", "Sloane Avery", NEW_ID, false)], "metadata": {}});
    rt.update_if(|s, _| s.on_updates(false, Ok(updates(newer))));
    assert!(chat(&rt, MIRA).unread, "a newer message");

    // The next page marks nothing more: the gate refused read marks.
    let messages = vec![message_json(NEW_ID - 10, "fx-mira", "Newest"), message_json(NEW_ID, "fx-mira", "Newer")];
    rt.update_if(|s, _| s.on_page(Pane::Main, MIRA, false, Ok(page(messages))));
    assert_eq!(rt.state.m.read().sync.read_marked.get(MIRA), Some(&NEW_ID), "read here up to it");
    assert!(!rt.state.svc.writes.allowed(Write::ReadMark));
    // And the page that brought the newer message read it here: no read
    // push will come back for a mark that was never sent.
    assert!(!chat(&rt, MIRA).unread, "read here once its page shows it");
    // The cached history and the earlier message kept under the service's
    // newest window, the newer one added.
    let model = rt.state.m.read();
    let conv = model.panes[0].conv.as_ref().unwrap_or_else(|| panic!("nothing open"));
    let ids: Vec<&str> = conv.messages().iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids.len(), cached + 3, "{ids:?}");
    assert_eq!(ids[cached..], [(NEW_ID - 20).to_string(), (NEW_ID - 10).to_string(), NEW_ID.to_string()].each_ref().map(String::as_str));
}

#[test]
fn a_cold_refresh_keeps_what_was_read_here_read() {
    let mut rt = window();
    rt.state.m.write().status = Status::Observer(Link::default());
    // Tobias's chat read here and left, Sloane's read here and open.
    rt.update(|s, tx| s.select(Pane::Main, TOMAS, tx));
    rt.update_if(|s, _| s.on_page(Pane::Main, TOMAS, false, Ok(page(vec![message_json(NEW_ID - 30, "fx-tomas", "Earlier")]))));
    rt.update(|s, tx| s.select(Pane::Main, MIRA, tx));
    rt.update_if(|s, _| s.on_page(Pane::Main, MIRA, false, Ok(page(vec![message_json(NEW_ID - 10, "fx-mira", "Newest")]))));

    // The service never heard either read mark: it says both are unread,
    // Tobias's with a message newer than the one read here.
    const INES: &str = "19:fx-me_fx-ines@unq.gbl.spaces";
    let cold = json!({
        "chats": [
            chat_json(MIRA, "fx-mira", "Sloane Avery", NEW_ID - 10, false),
            chat_json(TOMAS, "fx-tomas", "Tobias Lindgren", NEW_ID - 5, false),
            chat_json(INES, "fx-ines", "Inés Sterling", NEW_ID - 1, false)
        ],
        "teams": [],
        "conversationFolders": {"conversationFolders": [], "conversationFolderOrder": []},
        "metadata": {"syncToken": "t1"}
    });
    rt.update_if(|s, _| s.on_updates(true, Ok(updates(cold))));
    assert!(!chat(&rt, MIRA).unread, "the open chat, read here, stays read");
    assert!(chat(&rt, TOMAS).unread, "a message after the one read here");
    assert!(chat(&rt, INES).unread, "never read here");
}

#[test]
fn a_cold_refresh_asked_for_while_a_delta_is_on_its_way_follows_it() {
    let mut rt = window();
    rt.state.m.write().status = Status::Observer(Link::default());
    let cold = json!({
        "chats": [chat_json(MIRA, "fx-mira", "Sloane Avery", NEW_ID - 10, true)],
        "teams": [],
        "conversationFolders": {"conversationFolders": [], "conversationFolderOrder": []},
        "metadata": {"syncToken": "t1"}
    });
    rt.update_if(|s, _| s.on_updates(true, Ok(updates(cold))));
    assert!(!rt.state.m.read().sync.updates.next_is_cold(), "deltas from here");

    // A delta is on its way when a push names a group the sidebar lacks.
    rt.state.m.write().sync.updates.fetch = Fetch::Busy;
    rt.update_if(|s, _| s.on_pushes(vec![push("19:fx-new-group@thread.v2", NEW_ID, "fx-lena", "<p>Welcome</p>")]));
    assert_eq!(rt.state.m.read().sync.updates.fetch, Fetch::BusyThenAgain, "one at a time");
    // The delta lands with a token of its own: the one after it is cold.
    rt.update_if(|s, _| s.on_updates(false, Ok(updates(json!({"chats": [], "metadata": {"syncToken": "t2"}})))));
    assert!(rt.state.m.read().sync.updates.next_is_cold(), "the cold refresh still follows");
}

#[test]
fn a_failed_older_page_is_asked_for_again() {
    let mut rt = window();
    tap(&mut rt, &format!("c-{DESIGN_REVIEW}"));
    rt.update_if(|s, _| s.on_page(Pane::Main, DESIGN_REVIEW, false, Ok(page(vec![message_json(NEW_ID, "fx-lena", "Newest")]))));
    let older = |rt: &Runtime<Teams>| rt.state.m.read().panes[0].conv.as_ref().map(|c| c.net.older.clone());
    let link = Older::Next("https://x/older".to_owned());
    assert_eq!(older(&rt), Some(link.clone()));

    // On its way (as load_older leaves it online), then failed.
    if let Some(conv) = rt.state.m.write().panes[0].conv.as_mut() {
        conv.net.older = Older::Loading;
    }
    rt.update_if(|s, _| s.on_older(Pane::Main, DESIGN_REVIEW, "https://x/older".to_owned(), Err(anyhow::anyhow!("timed out"))));
    assert_eq!(older(&rt), Some(link), "kept for the next scroll near the top");
}

#[test]
fn an_older_page_goes_in_above_without_moving_what_the_reader_sees() {
    let mut rt = window();
    tap(&mut rt, &format!("c-{DESIGN_REVIEW}"));
    settle(&mut rt);
    let (x, y) = rt.find("transcript").unwrap_or_else(|| panic!("no transcript"));
    for _ in 0..60 {
        rt.wheel(x, y, 400.0);
        rt.frame(1.0 / 60.0);
    }
    settle(&mut rt);
    let oldest = rt.state.m.read().panes[0].conv.as_ref().and_then(|c| c.messages().first()).map(|m| format!("m-{}", m.id)).unwrap_or_default();
    let at = element(&rt, &oldest).rect[1];
    assert!(at >= element(&rt, "transcript").rect[1] - 0.5, "the oldest shows");

    let older: Vec<serde_json::Value> = (1..=3).map(|i| message_json(1_793_000_000_000 + i, "fx-lena", &format!("Older {i}"))).collect();
    let older = page(older);
    rt.update_if(|s, _| s.on_older(Pane::Main, DESIGN_REVIEW, "https://x/older".to_owned(), Ok(older)));
    settle(&mut rt);
    let model = rt.state.m.read();
    let conv = model.panes[0].conv.as_ref().unwrap_or_else(|| panic!("nothing open"));
    assert_eq!(conv.messages().first().map(|m| m.id.as_str()), Some("1793000000001"), "in above");
    assert_eq!(conv.net.older, Older::Next("https://x/older".to_owned()), "and the next older page named");
    drop(model);
    let moved = element(&rt, &oldest).rect[1] - at;
    assert!(moved.abs() < 0.5, "the row the reader saw moved {moved}");
}

#[test]
fn a_wheel_reversal_keeps_its_distance_as_older_rows_arrive() {
    let mut reference = Vec::new();
    for arrival in [None, Some(4), Some(9), Some(15)] {
        let mut rt = window();
        tap(&mut rt, &format!("c-{DESIGN_REVIEW}"));
        settle(&mut rt);
        let (x, y) = rt.find("transcript").unwrap_or_else(|| panic!("no transcript"));
        rt.pointer_move(x, y);
        rt.frame(1.0 / 60.0);
        let mut path = Vec::new();
        for frame in 0..28 {
            // Three clicks each way, both edges of each X11 click in one frame.
            if frame < 18 && frame % 3 == 0 {
                let dir = if frame < 9 { 1.0 } else { -1.0 };
                for _ in 0..2 {
                    rt.wheel_event(rune::WheelEvent::new(0.0, 120.0 * dir).at(x, y).notch(true).ticks(Some(dir)));
                }
            }
            if Some(frame) == arrival {
                let older = page((1..=24).map(|i| message_json(1_793_000_000_000 + i, "fx-lena", &format!("Older {i}"))).collect());
                rt.update_if(|s, _| s.on_older(Pane::Main, DESIGN_REVIEW, "https://x/older".to_owned(), Ok(older)));
            }
            rt.frame(1.0 / 60.0);
            path.push(below_bottom(&rt));
        }
        assert!(path[8] > 120.0 && path[27].abs() < 0.5, "lost the return trip: {path:?}");
        if arrival.is_none() {
            reference = path;
        } else {
            assert!(path.iter().zip(&reference).all(|(a, b)| (a - b).abs() < 0.5), "page at {arrival:?}: {path:?} vs {reference:?}");
        }
    }
}

#[test]
fn a_channel_shows_its_roots_with_their_reply_counts() {
    let mut rt = window();
    let posts: PostsResponse = serde_json::from_value(json!({"posts": [
        {"id": "1793100000000", "message": message_json(1_793_100_000_000, "fx-lena", "Build 412 is red"),
         "replies": {"messages": [message_json(1_793_100_100_000, "fx-tomas", "Looking"), message_json(1_793_100_200_000, "fx-lena", "Fixed")]}},
        {"id": "1793200000000", "message": message_json(1_793_200_000_000, "fx-tomas", "Release branch cut")}
    ]}))
    .unwrap_or_else(|e| panic!("posts: {e}"));
    rt.update(|s, _| s.open(Pane::Main, BUILDS, None));
    rt.update_if(|s, _| s.on_channel_posts(Pane::Main, BUILDS, Ok(posts)));
    settle(&mut rt);
    assert_eq!(keys(&rt, "m-"), vec!["m-1793100000000".to_owned(), "m-1793200000000".to_owned()], "roots only");
    let texts: Vec<String> = rt.elements().into_iter().filter(|e| e.path.contains("m-1793100000000")).filter_map(|e| e.text).collect();
    assert!(texts.iter().any(|t| t == "View 2 replies"), "{texts:?}");
}

#[test]
fn offline_the_poll_and_the_network_start_ask_for_nothing() {
    let mut rt = window();
    tap(&mut rt, &format!("c-{DESIGN_REVIEW}"));
    assert!(!rt.update_if(|s, _| s.on_tick() | s.start_network()));
    assert_eq!(rt.state.m.read().sync.updates.fetch, Fetch::Idle, "nothing on its way");
}

#[test]
fn a_jump_into_a_chat_whose_newest_page_is_on_its_way_waits_for_it() {
    let mut rt = window();
    let target = NEW_ID.to_string();
    // A chat nothing is cached for, opened with its newest page asked for
    // (as a forward's header opens it online), and a jump into it.
    rt.update(|s, _| {
        s.open(Pane::Main, TOMAS, None);
        if let Some(conv) = s.m.write().panes[0].conv.as_mut() {
            conv.net.fetch = Fetch::Busy;
        }
        s.jump_to_message(Pane::Main, &target);
    });
    settle(&mut rt);
    assert!(rt.state.jumping(Pane::Main), "kept while the page is on its way");
    let messages = vec![message_json(NEW_ID - 60_000, "fx-tomas", "before it"), message_json(NEW_ID, "fx-tomas", "the one"), message_json(NEW_ID + 60_000, "fx-tomas", "after it")];
    rt.update_if(|s, _| s.on_page(Pane::Main, TOMAS, false, Ok(page(messages))));
    settle(&mut rt);
    assert!(!rt.state.jumping(Pane::Main), "landed once the page came");
    assert!(rt.find(&format!("m-{NEW_ID}")).is_some());

    // With nothing on its way and no history before what is loaded, a jump
    // to a message not there is given up at once.
    rt.update(|s, _| {
        if let Some(conv) = s.m.write().panes[0].conv.as_mut() {
            conv.net.older = Older::None;
        }
        s.jump_to_message(Pane::Main, "1700000000000");
    });
    settle(&mut rt);
    assert!(!rt.state.jumping(Pane::Main));
}

#[test]
fn the_people_messages_were_forwarded_from_are_asked_for_by_name() {
    let mut s = testing::showcase();
    s.m.write().sidebar.names.remove("fx-priya");
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    let forward = "1761664200000";
    rt.update(|_, tx| tx.scroll_into_view(format!("m-{forward}")));
    settle(&mut rt);
    // Who it is from, in the line over the forward (the GPUI app's
    // heading: the Forward glyph, their face, their name, the time).
    let line = |rt: &Runtime<Teams>| rt.elements().into_iter().find(|e| e.key.as_deref() == Some("forwarded-name")).and_then(|e| e.text);
    assert!(line(&rt).is_some_and(|l| l == "someone"), "{:?}", line(&rt));
    // A page lands (a delta with nothing new will do): the forwarder is
    // asked for, once.
    rt.update_if(|s, _| s.on_page(Pane::Main, testing::SHOWCASE, true, Ok(page(Vec::new()))));
    assert!(rt.state.m.read().sync.names_asked.contains("fx-priya"));
    let profile = teams_core::api::models::Profile { name: "Camille Durand".into(), title: String::new(), department: String::new(), email: None, organisation: None, ..Default::default() };
    rt.update_if(|s, _| s.on_profiles(Ok([("8:orgid:fx-priya".to_owned(), profile)].into())));
    settle(&mut rt);
    assert!(line(&rt).is_some_and(|l| l == "Camille Durand"), "{:?}", line(&rt));
}

#[test]
fn the_sidebar_shows_a_spinner_while_a_load_it_waits_on_takes_long() {
    let mut rt = window();
    rt.frame(1.0 / 60.0);
    rt.update(|s, _| s.begin_loading_updates());
    rt.frame(0.1);
    assert!(rt.find("sidebar-loading").is_none(), "a quick load shows nothing");
    // Past the GPUI app's 250 ms, its timer shows it, with nothing else
    // happening.
    rt.frame(0.2);
    rt.frame(1.0 / 60.0);
    let spinner = element(&rt, "sidebar-loading");
    assert_eq!([spinner.rect[2], spinner.rect[3]], [13.0, 13.0]);
    let title = rt.elements().into_iter().find(|e| e.text.as_deref() == Some("Teams")).map(|e| e.rect).unwrap_or_default();
    assert!(spinner.rect[0] >= title[0] + title[2] + 7.5, "beside the title: {:?} {title:?}", spinner.rect);
    rt.update_if(|s, _| s.on_updates(false, Ok(updates(json!({"chats": [], "teams": [], "metadata": {"syncToken": "t1"}})))));
    rt.frame(1.0 / 60.0);
    assert!(rt.find("sidebar-loading").is_none(), "gone once it lands");
}

/// `state` as the live copy, its writes taken and none of them going out:
/// the runtime they are on is never driven.
fn live(state: Teams) -> (Teams, tokio::runtime::Runtime) {
    let net = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
    let client = teams_core::api::TeamsClient::test_service(9, teams_core::api::Mode::Live).expect("client");
    (testing::online_with(state, client, teams_rune::Role::Live, net.handle().clone()), net)
}

#[test]
fn a_chat_marked_unread_stays_unread() {
    let (state, _net) = live(fixtures());
    let mut rt = testing::runtime(state);
    let newest = || page(vec![message_json(NEW_ID, "fx-tomas", "Hi")]);
    rt.update(|s, tx| s.select(Pane::Main, TOMAS, tx));
    rt.update_if(|s, _| s.on_page(Pane::Main, TOMAS, false, Ok(newest())));
    rt.update(|s, _| s.mark_chat_unread(TOMAS));
    rt.update_if(|s, _| s.on_page(Pane::Main, TOMAS, false, Ok(newest())));
    assert!(chat(&rt, TOMAS).unread, "still open");
    rt.update(|s, tx| s.select(Pane::Main, MIRA, tx));
    rt.update(|s, _| s.mark_chat_unread(TOMAS));
    let delta = json!({"chats": [chat_json(TOMAS, "fx-tomas", "Tobias Lindgren", NEW_ID, false)], "metadata": {}});
    rt.update_if(|s, _| s.on_updates(false, Ok(updates(delta))));
    assert!(chat(&rt, TOMAS).unread, "left");
}

#[test]
fn hiding_the_open_chat_takes_it_off_the_list() {
    let (state, _net) = live(fixtures());
    let mut rt = testing::runtime(state);
    rt.update(|s, tx| s.select(Pane::Main, MIRA, tx));
    rt.update(|s, _| s.hide_chat(MIRA));
    let cold = json!({
        "chats": [chat_json(TOMAS, "fx-tomas", "Tobias Lindgren", NEW_ID, true)], "teams": [],
        "conversationFolders": {"conversationFolders": [], "conversationFolderOrder": []}, "metadata": {"syncToken": "t1"}
    });
    rt.update_if(|s, _| s.on_updates(true, Ok(updates(cold))));
    assert!(rt.state.m.read().sidebar.find(MIRA).is_none());
}

#[test]
fn a_late_push_of_a_message_read_here_leaves_the_chat_read() {
    let mut rt = window();
    rt.update(|s, tx| s.select(Pane::Main, TOMAS, tx));
    rt.update_if(|s, _| s.on_page(Pane::Main, TOMAS, false, Ok(page(vec![message_json(NEW_ID, "fx-tomas", "Hi")]))));
    rt.update(|s, tx| s.select(Pane::Main, MIRA, tx));
    assert!(!chat(&rt, TOMAS).unread);
    rt.update_if(|s, _| s.on_pushes(vec![push(TOMAS, NEW_ID, "fx-tomas", "<p>Hi</p>")]));
    assert!(!chat(&rt, TOMAS).unread, "it was read here before its push came");
    rt.update_if(|s, _| s.on_pushes(vec![push(TOMAS, NEW_ID + 1, "fx-tomas", "<p>And another</p>")]));
    assert!(chat(&rt, TOMAS).unread, "a newer one was not");
}

#[test]
fn a_whole_refresh_that_failed_is_still_wanted() {
    let mut rt = window();
    rt.update_if(|s, _| {
        let u = &mut s.m.write().sync.updates;
        (u.token, u.cold_at) = (Some("fx-token".into()), Some(std::time::Instant::now()));
        true
    });
    assert!(!rt.state.m.read().sync.updates.next_is_cold(true));
    rt.update_if(|s, _| s.on_updates(true, Err(anyhow::anyhow!("503"))));
    assert!(rt.state.m.read().sync.updates.next_is_cold(true));
}

#[test]
fn people_whose_lookup_failed_are_asked_for_again() {
    let mut rt = window();
    let asked = ["fx-tomas".to_owned(), "fx-mira".to_owned()];
    rt.update_if(|s, _| {
        s.m.write().sync.names_asked.extend(asked.clone());
        s.on_profiles_asked(&asked[..1], Err(anyhow::anyhow!("503")))
    });
    let model = rt.state.m.read();
    assert!(!model.sync.names_asked.contains("fx-tomas"), "a failed lookup is no answer");
    assert!(model.sync.names_asked.contains("fx-mira"));
}
