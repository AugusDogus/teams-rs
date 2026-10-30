//! A channel post's thread in the panel beside the channel, offline over
//! the synthetic fixtures: the replies pill and Reply open it on the
//! thread's own conversation, its composer takes the keyboard and, as an
//! observer's, sends nowhere but the notes chat; its edge drags within
//! its limits and never squeezes the channel under 400 pt, a narrow window
//! giving it the whole area; Escape closes it last, after its reply; the
//! channel opening another chat closes it; Follow is a held write.

use rune::{Key, Mods, Runtime};
use teams_core::api::Change;
use teams_rune::composer::{Context, Note};
use teams_rune::testing::{self, DESIGN_REVIEW, INCIDENT_POST, INCIDENTS, channel, element, keys, settle, tap, thread};
use teams_rune::{Escape, Pane, Teams};

/// The Incidents thread's own conversation.
const THREAD: &str = "19:fx-eng-incidents@thread.tacv2;messageid=1761740000000";
/// Lena's reply in it.
const LENA_REPLY: &str = "1761740300000";
/// The thread's newest reply.
const NEWEST_REPLY: i64 = 1_761_741_200_000;

fn shown(state: Teams) -> Runtime<Teams> {
    let mut rt = testing::runtime(state);
    settle(&mut rt);
    rt
}

fn press(rt: &mut Runtime<Teams>, key: Key) {
    testing::press(rt, key, Mods::default());
    settle(rt);
}

/// Whether an element keyed `key` is built inside the one keyed `scope`.
fn under(rt: &Runtime<Teams>, scope: &str, key: &str) -> bool {
    rt.elements().into_iter().any(|e| e.key.as_deref() == Some(key) && e.path.split('/').any(|seg| seg == scope))
}

/// The text drawn inside the element keyed `key`.
fn text_in(rt: &Runtime<Teams>, key: &str) -> Option<String> {
    let path = element(rt, key).path;
    rt.elements().into_iter().filter(|e| e.path.starts_with(&format!("{path}/"))).find_map(|e| e.text)
}

#[test]
fn the_replies_pill_opens_the_posts_thread_beside_the_channel() {
    let mut rt = shown(channel());
    assert!(rt.find("thread-header").is_none(), "no thread until one is opened");
    assert_eq!(text_in(&rt, &format!("th-{INCIDENT_POST}")).as_deref(), Some("3 replies"));
    tap(&mut rt, &format!("th-{INCIDENT_POST}"));
    settle(&mut rt);
    assert_eq!(rt.state.open_id(Pane::Thread), Some(THREAD), "the chain's own conversation");
    assert_eq!(rt.state.thread_root(), Some(INCIDENT_POST));
    assert_eq!(rt.state.open_id(Pane::Main), Some(INCIDENTS), "the channel stays open beside it");
    // Its cached messages, the post and its three replies, in the thread's
    // own transcript; the channel's transcript still shows its posts.
    let in_thread: Vec<String> = keys(&rt, "m-").into_iter().filter(|k| k != &format!("m-{INCIDENT_POST}")).collect();
    assert!(in_thread.contains(&format!("m-{LENA_REPLY}")), "{in_thread:?}");
    assert!(rt.find("pane-thread/composer").is_some() && rt.find("pane-main/composer").is_some());
    assert!(under(&rt, "pane-thread", &format!("m-{LENA_REPLY}")) && !under(&rt, "pane-main", &format!("m-{LENA_REPLY}")));
    assert!(rt.state.composer(Pane::Thread).edit.focused && !rt.state.composer(Pane::Main).edit.focused, "the thread's box has the keyboard");
    // A followed thread opened from its pill: an observer leaves its
    // replies unread on the service, and here.
    assert_eq!(rt.state.m.follows.get(INCIDENT_POST).map(|f| f.read_until), Some(0));
}

#[test]
fn a_followed_threads_replies_are_read_when_its_pill_opens_it_where_the_copy_may() {
    let mut s = channel();
    s.svc.offline_mode = teams_core::api::Mode::Live;
    let mut rt = shown(s);
    tap(&mut rt, &format!("th-{INCIDENT_POST}"));
    assert_eq!(rt.state.m.follows.get(INCIDENT_POST).map(|f| f.read_until), Some(NEWEST_REPLY));
}

#[test]
fn reply_on_a_post_opens_its_thread_and_reply_inside_the_thread_quotes() {
    let mut rt = shown(channel());
    rt.update(|s, _| s.open_msg_menu(Pane::Main, INCIDENT_POST, (600.0, 300.0), None));
    settle(&mut rt);
    tap(&mut rt, "msg-menu-reply");
    settle(&mut rt);
    assert_eq!(rt.state.thread_root(), Some(INCIDENT_POST));
    assert_eq!(rt.state.composer(Pane::Main).context, Context::New, "nothing quoted in the channel's box");
    // Inside the thread, Reply quotes the reply in the thread's box.
    rt.update(|s, _| s.start_reply(Pane::Thread, LENA_REPLY));
    settle(&mut rt);
    assert!(matches!(&rt.state.composer(Pane::Thread).context, Context::Reply(r) if r.author == "Lena Hoffmann"), "{:?}", rt.state.composer(Pane::Thread).context);
    assert!(under(&rt, "pane-thread", "compose-context") && !under(&rt, "pane-main", "compose-context"));
}

#[test]
fn an_observers_thread_box_sends_nowhere_but_the_notes_chat() {
    let mut rt = shown(thread());
    assert!(!rt.state.can_send_here(Pane::Thread), "a thread isn't the notes chat");
    assert!(rt.state.svc.permits(Change::Message("48:notes")), "the notes chat takes an observer's messages");
    rt.update(|s, _| s.composer_mut(Pane::Thread).set_text("Rerun is green"));
    let before = rt.state.m.panes[Pane::Thread.ix()].conv.as_ref().map(|c| c.messages().len());
    rt.update(|s, tx| s.send(Pane::Thread, tx));
    settle(&mut rt);
    let c = rt.state.composer(Pane::Thread);
    assert!(matches!(c.note, Some(Note::Refused(_))), "the box says why: {:?}", c.note);
    assert_eq!(c.edit.text, "Rerun is green", "the text stays");
    assert!(c.sending.is_none());
    assert_eq!(rt.state.m.panes[Pane::Thread.ix()].conv.as_ref().map(|c| c.messages().len()), before, "no pending row");

    // The live copy's thread box sends to the thread's conversation.
    let mut s = thread();
    s.svc.offline_mode = teams_core::api::Mode::Live;
    let mut rt = shown(s);
    rt.update(|s, _| s.composer_mut(Pane::Thread).set_text("Rerun is green"));
    rt.update(|s, tx| s.send(Pane::Thread, tx));
    settle(&mut rt);
    let went = match &rt.state.composer(Pane::Thread).sending {
        Some(teams_rune::Sending::Message { outgoing, .. }) => outgoing.conv_id.clone(),
        _ => String::new(),
    };
    assert_eq!(went, THREAD);
    assert!(rt.state.m.panes[Pane::Thread.ix()].conv.as_ref().is_some_and(|c| c.messages().last().is_some_and(|m| m.pending)));
    assert!(rt.state.m.panes[Pane::Main.ix()].conv.as_ref().is_some_and(|c| c.messages().iter().all(|m| !m.pending)), "nothing in the channel's own transcript");
}

/// The thread panel's drawn width.
fn panel_w(rt: &Runtime<Teams>) -> f32 {
    element(rt, &format!("thread-{INCIDENT_POST}")).rect[2]
}

fn drag_edge(rt: &mut Runtime<Teams>, dx: f32) {
    let (x, y) = rt.find("thread-resize").expect("the panel's edge");
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    for step in 1..=10 {
        rt.pointer_move(x + dx * step as f32 / 10.0, y);
        rt.frame(1.0 / 60.0);
    }
    rt.pointer_up(x + dx, y);
    settle(rt);
}

#[test]
fn the_panels_edge_drags_within_its_limits_and_leaves_the_channel_room() {
    let mut rt = shown(thread());
    assert_eq!(rt.state.ui.thread_w, 400.0, "prefs.json's width, the GPUI app's default");
    assert_eq!(panel_w(&rt), 400.0);
    // Far left widens it, but no further than leaves the channel 400 pt:
    // the window's 1100 less the sidebar's 280 is 820, so 420.
    drag_edge(&mut rt, -600.0);
    assert_eq!(rt.state.ui.thread_w, 420.0);
    assert_eq!(panel_w(&rt), 420.0);
    let channel = element(&rt, "chat-main").rect[2];
    assert!(channel >= 400.0, "the channel keeps 400 pt: {channel}");
    // Far right narrows it to its narrowest.
    drag_edge(&mut rt, 900.0);
    assert_eq!(rt.state.ui.thread_w, 280.0);
    assert_eq!(panel_w(&rt), 280.0);
}

#[test]
fn a_window_too_narrow_for_both_gives_the_thread_the_whole_area() {
    let mut rt = testing::runtime_sized(thread(), (760.0, 600.0));
    settle(&mut rt);
    assert!(rt.find("chat-main").is_none(), "the channel gives way");
    assert!(rt.find("thread-resize").is_none(), "no edge to drag");
    let area = 760.0 - rt.state.ui.shell.sidebar_w;
    assert_eq!(panel_w(&rt), area);
    // Closing it brings the channel back.
    tap(&mut rt, "thread-close");
    settle(&mut rt);
    assert!(rt.find("chat-main").is_some() && rt.state.thread_root().is_none());
}

#[test]
fn escape_lets_the_threads_reply_go_then_closes_the_thread_after_the_files_tab() {
    let mut rt = shown(thread());
    rt.update(|s, _| s.start_reply(Pane::Thread, LENA_REPLY));
    settle(&mut rt);
    assert_eq!(rt.state.escape_target(), Some(Escape::ComposeContext(Pane::Thread)), "the thread's box has the keyboard");
    press(&mut rt, Key::Escape);
    assert_eq!(rt.state.composer(Pane::Thread).context, Context::New);
    assert_eq!(rt.state.escape_target(), Some(Escape::OpenThread(Pane::Main)));
    press(&mut rt, Key::Escape);
    assert!(rt.state.thread_root().is_none() && rt.find("thread-header").is_none());
    assert!(rt.state.composer(Pane::Main).edit.focused, "the channel's box takes the keyboard back");
    assert_eq!(rt.state.escape_target(), None);

    // The Files tab over the channel goes first, the thread after it.
    let mut s = thread();
    s.toggle_channel_files();
    let mut rt = shown(s);
    assert_eq!(rt.state.escape_target(), Some(Escape::ChannelFiles(Pane::Main)));
    press(&mut rt, Key::Escape);
    assert!(rt.state.ui.files.is_none() && rt.state.thread_open());
    press(&mut rt, Key::Escape);
    assert!(!rt.state.thread_open());
}

#[test]
fn the_channel_opening_another_chat_closes_its_thread_and_keeps_the_threads_draft() {
    let mut rt = shown(thread());
    rt.update(|s, _| s.composer_mut(Pane::Thread).set_text("half a thought"));
    rt.update(|s, tx| s.open_from_sidebar(DESIGN_REVIEW, tx));
    settle(&mut rt);
    assert!(!rt.state.thread_open());
    assert!(rt.find("thread-header").is_none());
    assert_eq!(rt.state.m.compose.drafts.get(THREAD), Some("half a thought"), "the thread's draft is kept for it");
    // Back to the channel and its thread: the draft comes back.
    rt.update(|s, tx| s.open_from_sidebar(INCIDENTS, tx));
    rt.update(|s, _| s.open_thread(INCIDENT_POST));
    settle(&mut rt);
    assert_eq!(rt.state.composer(Pane::Thread).edit.text, "half a thought");
}

#[test]
fn follow_is_a_change_the_offline_window_holds() {
    let mut rt = shown(thread());
    assert_eq!(text_in(&rt, "thread-follow").as_deref(), Some("Following"));
    tap(&mut rt, "thread-follow");
    settle(&mut rt);
    assert!(rt.state.thread_followed(), "nothing changed");
    assert_eq!(rt.state.notice_text(), Some(teams_rune::Held::Offline.notice("Unfollowing a thread").as_str()));
}

#[test]
fn a_post_the_channels_page_no_longer_has_closes_its_thread_unless_a_jump_seeks_it() {
    let mut rt = shown(thread());
    let empty: teams_core::api::models::PostsResponse = serde_json::from_str(r#"{"posts": []}"#).expect("an empty page");
    rt.update_if(|s, _| {
        s.jump_to_message(Pane::Main, INCIDENT_POST);
        s.on_channel_posts(Pane::Main, INCIDENTS, Ok(empty.clone()))
    });
    assert!(rt.state.thread_open(), "a jump still looks for its post");
    rt.update(|s, _| s.ui.transcript.jumps[Pane::Main.ix()] = None);
    rt.update_if(|s, _| s.on_channel_posts(Pane::Main, INCIDENTS, Ok(empty)));
    assert!(!rt.state.thread_open());
}
