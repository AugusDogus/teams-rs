//! The Activity view and what counts towards the bell, offline over the
//! synthetic fixtures and an invented feed: its rows newest first, worded
//! by where each happened; opening one lands on its message (a reply
//! inside a thread with the thread open); what lights
//! the bell's dot; what waits on you, listed over the chats; and the read marks, which an
//! observer (as an offline window judges) never makes, a user's own being
//! held with a notice.

use rune::Runtime;
use teams_core::api::Mode;
use teams_model::AppView;
use teams_rune::testing::{self, DESIGN_REVIEW, INCIDENT_POST, INCIDENTS, activity, element, keys, settle, tap, with_activity};
use teams_rune::{Pane, Pic, Teams};

/// The feed's rows, newest first.
const MIRA_REACTION: &str = "1793242100000";
const LENA_MENTION: &str = "1793185390000";
const TOMAS_REPLY: &str = "1793180000000";
const INVITE: &str = "1793100000000";
const SAM_REPLY_READ: &str = "1792900000000";

fn shown(state: Teams) -> Runtime<Teams> {
    let mut rt = testing::runtime(state);
    settle(&mut rt);
    rt
}

fn unread(rt: &Runtime<Teams>, id: &str) -> bool {
    rt.state.m.read().activity.rows.iter().any(|a| a.id == id && !a.read)
}

/// The text drawn inside the element keyed `key`, in order.
fn texts_in(rt: &Runtime<Teams>, key: &str) -> Vec<String> {
    // A kit part by its path under ours (a segmented control's `segment2`).
    let suffix = format!("/{key}");
    let found = rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key) || (key.contains('/') && e.path.ends_with(&suffix)));
    let path = found.unwrap_or_else(|| panic!("no element keyed {key}")).path;
    rt.elements().into_iter().filter(|e| e.path.starts_with(&format!("{path}/"))).filter_map(|e| e.text).collect()
}

#[test]
fn a_row_opened_in_streamer_mode_keeps_the_chats_own_title() {
    const GONE: &str = "19:fx_unlisted@thread.v2";
    let mut s = activity();
    {
        let mut m = s.m.write();
        let row = m.activity.rows.iter_mut().find(|a| a.id == LENA_MENTION).expect("the mention");
        row.thread_id = GONE.into();
        row.topic = Some("Launch planning".into());
        m.prefs.streamer_mode = true;
    }
    let mut rt = shown(s);
    rt.update(|s, tx| s.open_activity(LENA_MENTION, tx));
    let m = rt.state.m.read();
    let conv = m.panes[Pane::Main.ix()].conv.as_ref().expect("a chat");
    assert_eq!((conv.id.as_str(), conv.title.as_str()), (GONE, "Launch planning"));
}

#[test]
fn the_feed_lists_its_rows_newest_first_worded_by_where_each_happened() {
    let rt = shown(activity());
    let ids: Vec<String> = rt.state.m.read().activity.rows.iter().map(|a| a.id.clone()).collect();
    assert_eq!(ids, [MIRA_REACTION, LENA_MENTION, TOMAS_REPLY, INVITE, SAM_REPLY_READ]);
    let drawn: Vec<String> = keys(&rt, "activity-1").into_iter().collect();
    assert_eq!(drawn, ids.iter().map(|id| format!("activity-{id}")).collect::<Vec<_>>(), "drawn in that order");
    // The first line says who did what; where it was heads the words
    // under it: a 1:1 is a chat with you, a group its title, a channel's
    // reply the channel (the GPUI app's rows).
    let words = |id: &str| texts_in(&rt, &format!("activity-{id}")).last().cloned().unwrap_or_default();
    assert_eq!(texts_in(&rt, &format!("activity-{MIRA_REACTION}"))[..2], ["Sloane Avery".to_owned(), "reacted".to_owned()]);
    assert_eq!(words(MIRA_REACTION), "Chat with you · Thanks. Ping me if anything moves.");
    assert_eq!(texts_in(&rt, &format!("activity-{LENA_MENTION}"))[1], "mentioned you");
    assert_eq!(words(LENA_MENTION), "Design review · can you check the spacing tokens?", "the mention's words start after your name");
    assert_eq!(texts_in(&rt, &format!("activity-{TOMAS_REPLY}"))[1], "replied");
    assert_eq!(words(TOMAS_REPLY), "Incidents · Yes, it times out at 30 s. Raising the limit for this one.");
    // The followed thread with an unread reply appears in the sidebar,
    // beside the feed: the view has no list of its own for it.
    assert!(rt.find(&format!("thread-{INCIDENTS}-{INCIDENT_POST}")).is_some());
}

#[test]
fn wrapping_a_preview_keeps_the_unread_dot_and_avatar_at_the_top() {
    let position = |rt: &Runtime<Teams>| {
        let item = element(rt, &format!("activity-{LENA_MENTION}"));
        let y = |key: &str| rt.elements().into_iter()
            .find(|e| e.path.starts_with(&item.path) && e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("missing {key}")).rect[1] - item.rect[1];
        (item.rect[3], y("activity-unread-dot"), y("activity-badge"))
    };
    let short = position(&shown(activity()));
    let mut s = activity();
    s.m.write().activity.rows.iter_mut().find(|a| a.id == LENA_MENTION)
        .expect("the mention").preview = "A long preview ".repeat(24);
    let tall = position(&shown(s));
    assert!(tall.0 > short.0 + 8.0, "{tall:?} should wrap beyond {short:?}");
    assert!((tall.1 - short.1).abs() < 1.0 && (tall.2 - short.2).abs() < 1.0, "{tall:?} vs {short:?}");
}

#[test]
fn a_reaction_row_draws_teams_own_art_as_its_message_s_chip_does() {
    let mut rt = shown(activity());
    // The row in view asks for its reaction's art (the classic heart is
    // the GPUI app's bundled own), then draws it once decoded.
    rt.state.m.read().media.wait_decoding();
    settle(&mut rt);
    assert!(rt.state.m.read().media.picture(&Pic::Reaction("heart".to_owned())).is_some(), "the heart's art was wanted and came");
    let row = element(&rt, &format!("activity-{MIRA_REACTION}")).path;
    let art: Vec<_> = rt.elements().into_iter().filter(|e| e.path.starts_with(&format!("{row}/")) && e.role == "image").filter_map(|e| e.label).collect();
    assert!(art.iter().any(|l| l == "heart"), "drawn as its picture, not the system's emoji: {art:?}");
}

#[test]
fn the_view_has_no_tabs_and_the_bell_counts_what_is_unread() {
    let rt = shown(activity());
    let unread_chats = rt.state.unread_chats().len();
    assert!(unread_chats > 0, "the fixtures have unread chats");
    assert_eq!(rt.state.activity_unread(), 4);
    // One list, as the GPUI app's: no Feed, Unread and Alerts tabs, and
    // with no reminder ringing nothing over the feed.
    assert!(rt.elements().iter().all(|e| e.role != "tab") && rt.find("activity-alerts").is_none());
    assert!(rt.find("activity").is_some());
    assert_eq!(rt.state.unread_badge_count(), (unread_chats + 4 + 1) as u64, "chats, activities and the followed thread");
    assert!(rt.find("activity-dot").is_some(), "the bell carries the dot");
    assert!(rt.find("activity-mark-read").is_some());

    // Nothing unread: no dot.
    let mut s = testing::channel();
    let mut model = s.m.write();
    let sidebar = &mut model.sidebar;
    for c in sidebar.folders.iter_mut().flat_map(|f| f.chats.iter_mut()).chain(sidebar.recent.iter_mut()).chain(sidebar.teams.iter_mut().flat_map(|t| t.channels.iter_mut())) {
        c.unread = false;
    }
    drop(model);
    let rt = shown(s);
    assert_eq!(rt.state.unread_badge_count(), 0);
    assert!(rt.find("activity-dot").is_none());
}

#[test]
fn opening_a_reply_in_a_thread_lands_on_its_post_with_the_thread_open() {
    let mut rt = shown(activity());
    tap(&mut rt, &format!("activity-{TOMAS_REPLY}"));
    settle(&mut rt);
    assert!(rt.state.ui.shell.view == AppView::Chat);
    assert_eq!(rt.state.open_id(Pane::Main).as_deref(), Some(INCIDENTS));
    assert_eq!(rt.state.thread_root().as_deref(), Some(INCIDENT_POST), "the reply's thread opens beside its post");
    assert!(rt.state.flash_of(Pane::Main, INCIDENT_POST).is_some(), "the post is jumped to");
    assert!(rt.state.flash_of(Pane::Thread, "1761740600000").is_some(), "the exact reply is highlighted");
    // An observer (as the offline window judges) makes no read mark: the
    // row stays unread, as the service still has it.
    assert!(unread(&rt, TOMAS_REPLY));
}

#[test]
fn unread_channel_opens_the_reply_and_activity_can_resolve_a_missing_parent() {
    for target in [format!("ch-{INCIDENTS}"), format!("activity-{TOMAS_REPLY}")] {
        let mut s = activity();
        s.m.write().activity.followed.clear();
        if target.starts_with("activity-") {
            let mut m = s.m.write();
            let reply = m.activity.rows.iter_mut().find(|a| a.id == TOMAS_REPLY).expect("fixture reply");
            reply.reply_chain_id = None;
        }
        s.refresh_sidebar();
        let mut rt = shown(s);
        tap(&mut rt, &target);
        settle(&mut rt);
        assert_eq!(rt.state.thread_root().as_deref(), Some(INCIDENT_POST), "{target}");
        assert!(rt.state.flash_of(Pane::Thread, "1761740600000").is_some(), "{target}");
    }
}

#[test]
fn a_channel_feed_refresh_leaves_replies_unread_until_their_thread_is_open() {
    let mut s = testing::channel();
    s.svc.offline_mode = Mode::Live;
    s.on_activity(Ok((testing::fixture_feed(), Vec::new())));
    let mut rt = shown(s);
    assert!(unread(&rt, TOMAS_REPLY));
    rt.update(|s, _| {
        s.open_thread(INCIDENT_POST);
        s.on_activity(Ok((testing::fixture_feed(), Vec::new())));
    });
    assert!(!unread(&rt, TOMAS_REPLY));
}

#[test]
fn an_unread_channel_without_a_feed_row_finds_its_latest_reply() {
    let mut s = activity();
    s.open(Pane::Main, DESIGN_REVIEW, None);
    {
        let mut m = s.m.write();
        m.activity.rows.clear();
        m.activity.followed.clear();
        let channel = m.sidebar.teams.iter_mut().flat_map(|team| &mut team.channels).find(|c| c.id == INCIDENTS).expect("channel");
        channel.muted = false;
        channel.unread = true;
        channel.last_id = Some("1761741200000".into());
    }
    s.refresh_sidebar();
    let mut rt = shown(s);
    tap(&mut rt, &format!("ch-{INCIDENTS}"));
    settle(&mut rt);
    assert_eq!(rt.state.thread_root().as_deref(), Some(INCIDENT_POST));
    assert!(rt.state.flash_of(Pane::Thread, "1761741200000").is_some());
}

#[test]
fn a_reply_without_a_parent_waits_for_posts_before_opening_its_thread() {
    let mut s = activity();
    let replies = {
        let mut m = s.m.write();
        m.activity.rows.iter_mut().find(|a| a.id == TOMAS_REPLY).expect("fixture reply").reply_chain_id = None;
        let channel = m.conv_mut(Pane::Main).expect("channel");
        channel.net.fetch = teams_rune::Fetch::Busy;
        std::mem::take(&mut channel.threads)
    };
    let mut rt = shown(s);
    tap(&mut rt, &format!("activity-{TOMAS_REPLY}"));
    assert!(rt.state.jumping(Pane::Main) && !rt.state.thread_open());
    rt.update(move |s, _| {
        let mut m = s.m.write();
        let channel = m.conv_mut(Pane::Main).expect("channel");
        channel.threads = replies;
        channel.net.fetch = teams_rune::Fetch::Idle;
    });
    settle(&mut rt);
    assert_eq!(rt.state.thread_root().as_deref(), Some(INCIDENT_POST));
    assert!(rt.state.flash_of(Pane::Thread, "1761740600000").is_some());
}

#[test]
fn a_channel_with_several_unread_threads_leaves_the_choice_to_the_reader() {
    let mut s = activity();
    for row in &mut s.m.write().activity.rows {
        if row.id == SAM_REPLY_READ {
            row.read = false;
        }
    }
    s.refresh_sidebar();
    let mut rt = shown(s);
    tap(&mut rt, &format!("ch-{INCIDENTS}"));
    settle(&mut rt);
    assert_eq!(rt.state.open_id(Pane::Main).as_deref(), Some(INCIDENTS));
    assert!(!rt.state.thread_open());
}

#[test]
fn a_thread_opened_from_the_feed_or_the_followed_list_slides_open() {
    // As the GPUI app's `set_open_thread`, which slides whenever no thread
    // was open, here on the disclosure spring (the sidebar
    // pane's): a tenth of a second in, it is on its way.
    for row in [format!("activity-{TOMAS_REPLY}"), format!("thread-{INCIDENTS}-{INCIDENT_POST}")] {
        let mut rt = shown(activity());
        tap(&mut rt, &row);
        for _ in 0..5 {
            rt.frame(1.0 / 60.0);
        }
        assert_eq!(rt.state.thread_root().as_deref(), Some(INCIDENT_POST), "{row}: its thread");
        let (slot, full) = (element(&rt, "thread-slot").rect[2], rt.state.ui.thread_w);
        assert!(slot > 0.0 && slot < full - 0.5, "{row}: still sliding open a tenth of a second in: {slot} of {full}");
        settle(&mut rt);
        assert!((element(&rt, "thread-slot").rect[2] - full).abs() < 0.5, "{row}: open");
    }
}

#[test]
fn opening_a_mention_jumps_to_its_message_and_the_live_copy_marks_it_read() {
    let mut s = activity();
    s.svc.offline_mode = Mode::Live;
    let mut rt = shown(s);
    tap(&mut rt, &format!("activity-{LENA_MENTION}"));
    settle(&mut rt);
    assert_eq!(rt.state.open_id(Pane::Main).as_deref(), Some(DESIGN_REVIEW));
    assert!(rt.state.flash_of(Pane::Main, "1793185380031").is_some());
    assert!(!rt.state.thread_open());
    assert!(!unread(&rt, LENA_MENTION), "read where the copy may mark it");
}

#[test]
fn reading_a_chat_reads_the_activity_in_it_where_the_copy_may() {
    // An observer: the design review read, its mention stays unread.
    let mut rt = shown(with_activity());
    rt.update(|s, tx| s.open_from_sidebar(DESIGN_REVIEW, tx));
    rt.update(|s, _| s.mark_open_read(Pane::Main));
    settle(&mut rt);
    assert!(unread(&rt, LENA_MENTION));
    // The live copy: read.
    let mut s = with_activity();
    s.svc.offline_mode = Mode::Live;
    let mut rt = shown(s);
    rt.update(|s, tx| s.open_from_sidebar(DESIGN_REVIEW, tx));
    rt.update(|s, _| s.mark_open_read(Pane::Main));
    settle(&mut rt);
    assert!(!unread(&rt, LENA_MENTION));
    assert!(unread(&rt, MIRA_REACTION), "another chat's stays");
}

#[test]
fn mark_all_as_read_is_a_change_the_offline_window_holds() {
    let mut rt = shown(activity());
    tap(&mut rt, "activity-mark-read");
    settle(&mut rt);
    assert_eq!(rt.state.activity_unread(), 4, "nothing marked");
    assert_eq!(rt.state.notice_text(), Some(teams_rune::Held::Offline.notice("Marking all activity read").as_str()));
}

#[test]
fn what_waits_on_you_is_listed_over_the_chats_and_the_stack_holds_no_activity() {
    let mut rt = shown(with_activity());
    // The stack over the foot is for meetings about to start: unread
    // activity isn't stacked there (the GPUI app's `meeting_cards`).
    assert_eq!(keys(&rt, "activity-card-"), Vec::<String>::new());
    assert!(rt.find("activity-stack").is_none(), "no meeting rings: no stack");
    // What asks something of you is listed over the chats, newest first:
    // the mention, the reply and the invitation; a reaction asks nothing.
    assert_eq!(keys(&rt, "waiting-1"), [format!("waiting-{LENA_MENTION}"), format!("waiting-{TOMAS_REPLY}"), format!("waiting-{INVITE}")]);
    assert_eq!(texts_in(&rt, "waiting-head"), ["Waiting on you", "3"]);
    assert!(rt.find("activity-dot").is_some(), "the bell still says something is new");
    // A row opens what it is about; the offline window makes no read mark.
    tap(&mut rt, &format!("waiting-{LENA_MENTION}"));
    settle(&mut rt);
    assert_eq!(rt.state.open_id(Pane::Main).as_deref(), Some(DESIGN_REVIEW));
    assert!(rt.state.flash_of(Pane::Main, "1793185380031").is_some(), "at the message");
    assert!(unread(&rt, LENA_MENTION));
}

#[test]
fn the_view_opening_asks_for_the_feed_and_offline_says_it_isnt_cached() {
    let mut rt = shown(testing::channel());
    rt.update(|s, _| s.show_view(AppView::Activity));
    settle(&mut rt);
    assert!(rt.find("activity").is_some());
    let line = texts_in(&rt, "activity");
    assert!(line.iter().any(|l| l.contains("isn't cached")), "{line:?}");
}

#[test]
fn a_feed_asked_for_before_a_row_was_read_leaves_it_read() {
    let mut s = activity();
    s.svc.offline_mode = Mode::Live;
    let mut rt = shown(s);
    rt.update(|s, _| assert!(s.mark_activity_read(INVITE, teams_rune::Asked::Implied)));
    rt.update_if(|s, _| s.on_activity(Ok((testing::fixture_feed(), Vec::new()))));
    assert!(!unread(&rt, INVITE));
}
