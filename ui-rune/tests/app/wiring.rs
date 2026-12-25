//! Where the lanes meet, offline over the synthetic fixtures: the
//! message's menu and its hover bar hand Reply, Edit, Delete and Forward
//! to the composer and the palette, and their reactions to the reactions'
//! own; the composer's emoji and GIF buttons open the pickers on the
//! window's layers, and a pick lands in the box; Escape peels every lane's
//! layers in the stack's order, then the palette, then the reply; the
//! notice sits over the composer and over its toast; the window's
//! shortcuts reach it while the composer has the keyboard. Then the
//! threads', the calendar's and the settings' lanes: the sidebar's stack
//! heads the activity with the meetings due, whose Alerts tab snoozes,
//! brings back and dismisses them; a Calendar notice in the feed opens its
//! day and its dialog; Escape peels the calendar's and the settings'
//! layers, then the channel's Files tab, then its thread, and on the
//! settings page closes only what is over it; the calendars ticked, the
//! panels' widths and the reminders' switch are settings, kept as the
//! settings are.

use rune::{Key, Mods, Runtime};
use teams_core::api::Mode;
use teams_model::AppView;
use teams_model::calendar::CalView;
use teams_rune::composer::Context;
use teams_rune::testing::{self, DESIGN_REVIEW, calendar as fx, element, fixture_me, fixtures, keys, notes, settle, tap};
use teams_rune::{Escape, Layer, MenuTarget, Pane, PickerFor, Place, ReactionPicker, SearchMode, Teams, Toggle};

/// Our newest message in the design review.
const MINE_IN_REVIEW: &str = "1793184720027";
/// The notes chat's plain message (ours).
const PLAIN: &str = "1761750900000";
/// A post of Clara's in the showcase, the root of its thread.
const LENA_POST: &str = "1761665400000";

fn shown(state: Teams) -> Runtime<Teams> {
    let mut rt = testing::runtime(state);
    settle(&mut rt);
    rt
}

/// The fixtures signed in, the design review open, its composer focused.
fn review() -> Runtime<Teams> {
    let mut s = fixtures();
    s.m.write().me = fixture_me();
    s.open(Pane::Main, DESIGN_REVIEW, None);
    s.focus_composer(Pane::Main);
    shown(s)
}

fn context(rt: &Runtime<Teams>) -> Context {
    rt.state.composer(Pane::Main).context.clone()
}

fn escape(rt: &mut Runtime<Teams>) {
    testing::press(rt, Key::Escape, Mods::default());
    settle(rt);
}

fn menu_on(rt: &mut Runtime<Teams>, id: &str) {
    let id = id.to_owned();
    rt.update(move |s, _| s.open_msg_menu(Pane::Main, &id, (700.0, 380.0), None));
    settle(rt);
}

/// The pointer onto the first text of message `id`'s body.
fn hover(rt: &mut Runtime<Teams>, id: &str) {
    let row = element(rt, &format!("m-{id}")).path;
    let body = rt.elements().into_iter().find(|e| e.path.starts_with(&format!("{row}/")) && e.key.as_deref() == Some("b0.0")).map(|e| e.rect);
    let Some(r) = body else { panic!("no body text in m-{id}") };
    rt.pointer_move(r[0] + 4.0, r[1] + r[3] / 2.0);
    rt.frame(1.0 / 60.0);
    settle(rt);
}

#[test]
fn the_message_menu_hands_reply_edit_and_delete_to_the_composer() {
    let mut rt = review();
    menu_on(&mut rt, MINE_IN_REVIEW);
    // Its quick reactions are the hover bar's: the emoji book's top three.
    let top = rt.state.m.read().emoji.top();
    assert_eq!(top.len(), 3);
    for key in &top {
        assert!(rt.find(&format!("msg-menu-react-{key}")).is_some(), "msg-menu-react-{key}");
    }

    tap(&mut rt, "msg-menu-reply");
    settle(&mut rt);
    assert!(matches!(context(&rt), Context::Reply(r) if r.id == MINE_IN_REVIEW), "{:?}", context(&rt));
    assert!(rt.find("compose-context").is_some(), "quoted over the box");
    assert!(rt.state.ui.layers.msg_menu.is_none());

    menu_on(&mut rt, MINE_IN_REVIEW);
    tap(&mut rt, "msg-menu-edit");
    settle(&mut rt);
    assert!(matches!(context(&rt), Context::Edit(e) if e.id == MINE_IN_REVIEW), "{:?}", context(&rt));
    assert!(!rt.state.composer(Pane::Main).edit.text.trim().is_empty(), "its text in the box");
    escape(&mut rt);
    assert_eq!(context(&rt), Context::New, "Escape lets the edit go");

    // The confirmation still passes through the observer gate.
    menu_on(&mut rt, MINE_IN_REVIEW);
    let before = rt.state.m.read().panes[0].conv.as_ref().map(|c| c.messages().len());
    tap(&mut rt, "msg-menu-delete");
    settle(&mut rt);
    assert!(rt.state.ui.layers.msg_menu.is_none());
    assert!(rt.find("delete-confirm-dialog").is_some());
    tap(&mut rt, "delete-confirm-delete");
    settle(&mut rt);
    assert_eq!(rt.state.m.read().panes[0].conv.as_ref().map(|c| c.messages().len()), before, "nothing deleted");
    assert!(element(&rt, "composer-hint").text.unwrap_or_default().starts_with("Read-only copy"));

    // The dialog in the notes chat can be cancelled or confirmed.
    let mut rt = shown(notes());
    menu_on(&mut rt, PLAIN);
    tap(&mut rt, "msg-menu-delete");
    settle(&mut rt);
    tap(&mut rt, "delete-confirm-cancel");
    settle(&mut rt);
    assert!(rt.state.m.read().panes[0].conv.as_ref().is_some_and(|c| c.messages().iter().any(|message| message.id == PLAIN)));
    menu_on(&mut rt, PLAIN);
    tap(&mut rt, "msg-menu-delete");
    settle(&mut rt);
    tap(&mut rt, "delete-confirm-delete");
    settle(&mut rt);
    let left: Vec<String> = rt.state.m.read().panes[0].conv.as_ref().map(|c| c.messages().iter().map(|m| m.id.clone()).collect()).unwrap_or_default();
    assert!(!left.iter().any(|id| id == PLAIN), "deleted: {left:?}");
    assert!(rt.find("delete-confirm-dialog").is_none());
}

#[test]
fn enter_on_cancel_in_the_delete_dialog_keeps_the_message() {
    let mut rt = shown(notes());
    menu_on(&mut rt, PLAIN);
    tap(&mut rt, "msg-menu-delete");
    settle(&mut rt);
    rt.update(|_, tx| tx.focus("delete-confirm-cancel", true));
    settle(&mut rt);
    assert!(element(&rt, "delete-confirm-cancel").focused);
    testing::press(&mut rt, Key::Enter, Mods::default());
    settle(&mut rt);
    assert!(rt.find("delete-confirm-dialog").is_none());
    assert!(rt.state.m.read().panes[0].conv.as_ref().is_some_and(|c| c.messages().iter().any(|m| m.id == PLAIN)));
}

#[test]
fn forward_says_that_nothing_happened_a_new_group_opens_its_draft_and_a_channel_posts_reply_opens_its_thread() {
    // Forward from the palette: the service's forward call, which an
    // offline window (as an observer's) doesn't make, the notice saying so.
    let mut rt = review();
    rt.update(|s, _| s.start_forward(Pane::Main, MINE_IN_REVIEW));
    settle(&mut rt);
    rt.update(|s, tx| {
        s.toggle_forward_target("48:notes", "Notes");
        s.submit_forward(tx);
    });
    settle(&mut rt);
    assert!(rt.state.ui.forward.is_none());
    assert_eq!(rt.state.notice_text(), Some(teams_rune::Held::Offline.notice("Forwarding a message").as_str()));

    // A new group: a draft chat, local until its first message, so it
    // opens here; nothing goes to the service and nothing is held yet.
    let mut rt = review();
    let people = ["fx-lena", "fx-sam"].map(|id| teams_core::api::models::Person { object_id: id.into(), display_name: id.into(), email: None });
    rt.update(move |s, tx| {
        s.open_palette(SearchMode::NewGroup);
        s.ui.palette.group_draft = people.to_vec();
        s.run_palette_action(teams_rune::palette::Action::CreateGroup, tx);
    });
    settle(&mut rt);
    assert_eq!(rt.state.notice_text(), None);
    assert_eq!(rt.state.open_id(Pane::Main).as_deref(), Some("draft:fx-lena,fx-sam"), "the draft opened");

    // Reply on a channel's post answers its thread, which opens beside
    // it: nothing is quoted in the channel's box, and nothing is held.
    let mut rt = shown(testing::showcase());
    rt.update(|s, _| s.start_reply(Pane::Main, LENA_POST));
    settle(&mut rt);
    assert_eq!(context(&rt), Context::New);
    assert_eq!(rt.state.thread_root().as_deref(), Some(LENA_POST));
    assert_eq!(rt.state.notice_text(), None);
}

#[test]
fn the_hover_bar_hands_edit_to_the_composer_forward_to_the_palette_and_its_menu_hangs_under_it() {
    let mut rt = shown(notes());
    hover(&mut rt, PLAIN);
    tap(&mut rt, "bar-edit");
    settle(&mut rt);
    assert!(matches!(context(&rt), Context::Edit(e) if e.id == PLAIN), "{:?}", context(&rt));
    rt.update(|s, _| s.cancel_compose_context(Pane::Main));
    settle(&mut rt);

    hover(&mut rt, PLAIN);
    tap(&mut rt, "bar-forward");
    settle(&mut rt);
    assert_eq!(rt.state.ui.forward.as_ref().map(|forward| forward.message_id()), Some(PLAIN));
    rt.update(|s, _| s.close_forward());
    settle(&mut rt);

    hover(&mut rt, PLAIN);
    let more = format!("bar-more-{PLAIN}");
    let button = element(&rt, &more).rect;
    tap(&mut rt, &more);
    settle(&mut rt);
    let menu = rt.state.ui.layers.msg_menu.clone().expect("the message's menu");
    assert_eq!((menu.msg_id.as_str(), &menu.place), (PLAIN, &Place::By { key: more.clone(), placement: rune_kit::Placement::BottomStart, gap: 4.0 }));
    let panel = element(&rt, "msg-menu").rect;
    assert!(panel[1] >= button[1] + button[3], "under the bar, not over it: {panel:?} under {button:?}");
    assert!(rt.find(&format!("bar-{PLAIN}")).is_some(), "the bar stays while its own menu is open");
}

#[test]
fn the_composers_emoji_and_gif_buttons_open_the_shared_layers_and_a_pick_lands_in_the_box() {
    let mut rt = review();
    // 👍 among the recent reactions, so its cell is in the grid's first row.
    rt.update(|s, _| {
        s.on_user_properties(Ok(serde_json::json!({ "recentReactions": "[\"like\"]" })));
    });
    tap(&mut rt, "composer-emoji");
    settle(&mut rt);
    assert_eq!(
        rt.state.ui.layers.reaction_picker,
        Some(ReactionPicker { pane: Pane::Main, target: PickerFor::Composer, anchor: "composer-emoji".to_owned() })
    );
    assert_eq!(rt.state.ui.layers.top(), Some(Layer::ReactionPicker));
    assert!(rt.find("reaction-picker").is_some());
    tap(&mut rt, "emoji-like");
    settle(&mut rt);
    let like = rt.state.m.read().emoji.typed("like");
    assert!(!like.is_empty());
    assert_eq!(rt.state.composer(Pane::Main).edit.text, rt.state.m.read().emoji.glyphs.marked(&like, "like"), "the glyph at the caret");
    assert_eq!(rt.state.ui.layers.top(), None);

    tap(&mut rt, "composer-gif");
    settle(&mut rt);
    assert_eq!(rt.state.ui.layers.top(), Some(Layer::GifPicker));
    assert!(rt.find("gif-picker").is_some());
    escape(&mut rt);
    assert_eq!(rt.state.ui.layers.top(), None);
    assert_eq!(rt.state.composer(Pane::Main).edit.text, rt.state.m.read().emoji.glyphs.marked(&like, "like"), "the box keeps what it had");
}

#[test]
fn escape_peels_every_lanes_layers_in_the_stacks_order_then_the_palette_then_the_reply() {
    let mut rt = review();
    rt.update(|s, _| {
        s.start_reply(Pane::Main, MINE_IN_REVIEW);
        s.open_search();
        // M7's.
        s.open_sidebar_menu(DESIGN_REVIEW, MenuTarget::Chat, false, (150.0, 214.0));
        s.open_link_menu("https://example.com/x", (500.0, 300.0));
        s.open_profile("fx-lena", "Clara Whitmore", "pa-1793185380031");
        // M8's.
        s.open_gif_picker(Pane::Main, "composer-gif".to_owned());
        s.open_lightbox("fx-img-1");
        s.open_image_menu("fx-img-1", (520.0, 380.0));
    });
    // The emoji grid closes the message's menu and the menu the grid, as
    // in the GPUI app; each is opened last on its own.
    rt.update(|s, _| s.open_reaction_picker(Pane::Main, PickerFor::Composer, "composer-emoji".to_owned()));
    settle(&mut rt);
    let expected: Vec<Escape> = Layer::STACK
        .into_iter()
        .filter(|&l| rt.state.ui.layers.is_open(l))
        .map(Escape::Layer)
        .chain([Escape::Search, Escape::ComposeContext(Pane::Main)])
        .collect();
    assert_eq!(expected.len(), 9, "{expected:?}");
    let mut closed = Vec::new();
    while let Some(target) = rt.state.escape_target() {
        escape(&mut rt);
        assert_ne!(rt.state.escape_target(), Some(target.clone()), "{target:?} closed");
        closed.push(target);
        assert!(closed.len() <= expected.len(), "{closed:?}");
    }
    assert_eq!(closed, expected);
    assert_eq!(context(&rt), Context::New);
    rt.update(|s, tx| assert!(!s.escape(tx), "nothing left: Escape goes on"));
}

#[test]
fn the_notice_sits_over_the_composer_and_over_its_toast() {
    let mut rt = review();
    // Sends judged as the live copy's, the client's answer fed in by hand.
    rt.state.svc.offline_mode = teams_core::api::Mode::Live;
    tap(&mut rt, "members-count");
    settle(&mut rt);
    assert!(rt.find("members-panel").is_some());
    rt.update(|s, _| s.notify("Muting a chat wasn't sent"));
    settle(&mut rt);
    let (notice, composer) = (element(&rt, "notice").rect, element(&rt, "composer").rect);
    let center = |r: [f32; 4]| r[0] + r[2] / 2.0;
    assert!((center(notice) - center(composer)).abs() <= 0.5, "{notice:?} off center over {composer:?}");
    assert!(notice[1] + notice[3] <= composer[1], "over the box: {notice:?} over {composer:?}");

    // A send that failed: the composer's toast offers Retry over the box,
    // and the notice moves up over it.
    rt.update(|s, _| {
        s.composer_mut(Pane::Main).set_text("This one won't go");
        s.send_now(Pane::Main);
    });
    let pending = rt.state.m.read().panes[0].conv.as_ref().and_then(|c| c.messages().iter().find(|m| m.pending).map(|m| m.id.clone())).expect("a pending row");
    rt.update_if(move |s, _| s.on_sent(Pane::Main, &pending, Err(anyhow::anyhow!("message send returned 503"))));
    rt.update(|s, _| s.notify("Hiding a chat wasn't sent"));
    settle(&mut rt);
    let (notice, toast) = (element(&rt, "notice").rect, element(&rt, "toast").rect);
    assert!(rt.find("toast-retry").is_some());
    assert!((center(notice) - center(toast)).abs() <= 0.5);
    assert!(notice[1] + notice[3] <= toast[1], "over the toast: {notice:?} over {toast:?}");
}

#[test]
fn the_windows_shortcuts_reach_it_while_the_composer_has_the_keyboard() {
    let ctrl = super::PRIMARY;
    let mut rt = review();
    assert!(rt.state.composer(Pane::Main).edit.focused, "opening a chat gives the composer the keyboard");
    testing::press(&mut rt, Key::Command('k'), ctrl);
    settle(&mut rt);
    assert!(rt.state.ui.palette.open, "Ctrl+K: the palette");
    assert_eq!(rt.state.ui.palette.mode, SearchMode::All);
    assert!(!composer_has_keys(&rt), "the palette's field has the keyboard");
    escape(&mut rt);
    assert!(!rt.state.ui.palette.open);
    assert!(composer_has_keys(&rt), "closed, it hands the keyboard back to the box");
    testing::press(&mut rt, Key::Text("x".into()), Mods::default());
    assert_eq!(rt.state.composer(Pane::Main).edit.text, "x", "and typing goes there");

    testing::press(&mut rt, Key::Command('n'), ctrl);
    settle(&mut rt);
    assert_eq!((rt.state.ui.palette.open, &rt.state.ui.palette.mode), (true, &SearchMode::People), "Ctrl+N: a new chat");
    escape(&mut rt);
    assert!(composer_has_keys(&rt));

    // Escape with nothing to close leaves the box the keyboard.
    escape(&mut rt);
    assert!(composer_has_keys(&rt), "the box keeps it, as the GPUI app's");

    // Ctrl+4 shows the calendar, the box gone with the transcript;
    // Ctrl+2 brings the chat back with its box ready to type into.
    testing::press(&mut rt, Key::Command('4'), ctrl);
    settle(&mut rt);
    assert!(!composer_has_keys(&rt));
    testing::press(&mut rt, Key::Command('2'), ctrl);
    settle(&mut rt);
    assert!(composer_has_keys(&rt), "Ctrl+2: the chat, its box focused");

    // The organization view hands it back as it closes.
    rt.update(|s, _| {
        s.m.write().cards.orgs.insert("fx-lena".to_owned(), Default::default());
        s.open_org_modal("fx-lena", "Clara Whitmore", teams_rune::OrgTab::Organization);
        s.composer_mut(Pane::Main).edit.focused = false;
    });
    settle(&mut rt);
    escape(&mut rt);
    assert!(rt.state.ui.layers.org_modal.is_none());
    assert!(composer_has_keys(&rt), "the org view closed, the box has it");

    testing::press(&mut rt, Key::Command('e'), ctrl);
    settle(&mut rt);
    assert!(rt.state.ui.shell.filter.focused, "Ctrl+E: the sidebar's filter");
}

/// Whether the main pane's box has the keyboard: its field is the one
/// focused, and the model says so.
fn composer_has_keys(rt: &Runtime<Teams>) -> bool {
    rt.state.composer(Pane::Main).edit.focused && rt.find("composer-input").is_some() && element(rt, "composer-input").focused
}

/// The text drawn inside the element keyed `key`, in order.
fn texts_in(rt: &Runtime<Teams>, key: &str) -> Vec<String> {
    // A kit part by its path under ours (a segmented control's `segment2`).
    let suffix = format!("/{key}");
    let found = rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key) || (key.contains('/') && e.path.ends_with(&suffix)));
    let path = found.unwrap_or_else(|| panic!("no element keyed {key}")).path;
    rt.elements().into_iter().filter(|e| e.path.starts_with(&format!("{path}/"))).filter_map(|e| e.text).collect()
}

/// The threads' invented feed on the Activity view, with the calendar's
/// reminders come: two meetings due, a third later.
fn activity_and_reminders() -> Runtime<Teams> {
    let mut s = testing::activity();
    let list = fx::reminder_list(&s);
    s.on_reminders(Ok(list));
    s.tick_reminders();
    shown(s)
}

/// `s` on the calendar's work week, its invented events loaded.
fn on_calendar(mut s: Teams) -> Teams {
    s.ui.cal.view = CalView::WorkWeek;
    s.show_view(AppView::Calendar);
    s.load_calendar();
    fx::land(&mut s, Ok(fx::own_events()), fx::shared_events());
    s
}

#[test]
fn the_stack_holds_the_meetings_due_and_the_reminders_over_the_feed_snooze_bring_back_and_dismiss_them() {
    let mut rt = activity_and_reminders();
    // The stack holds the two meetings due and nothing else: the unread
    // activity is in the feed (the GPUI app's `meeting_cards`).
    let cards = keys(&rt, "activity-card-");
    assert_eq!(cards, ["activity-card-meeting:fx-ev-customer", "activity-card-meeting:fx-ev-pairing"], "back to front");
    assert!(rt.find("activity-dot").is_some());
    // Fanned out it is still the two, with nothing more to say.
    let (x, y) = rt.find("activity-card-meeting:fx-ev-pairing").expect("the front card");
    rt.pointer_move(x, y);
    settle(&mut rt);
    assert_eq!(keys(&rt, "activity-card-").len(), 2);
    assert!(rt.find("activity-stack-more").is_none());
    // Over the feed, with no tab to go to, the two ringing are listed,
    // soonest first, under their count; the feed is under them.
    assert!(rt.find("activity-tabs").is_none());
    assert_eq!(texts_in(&rt, "activity-alerts").first().map(String::as_str), Some("Now · 2"));
    assert_eq!(keys(&rt, "alert-fx-"), ["alert-fx-ev-pairing", "alert-fx-ev-customer"]);
    let (alerts, feed) = (element(&rt, "activity-alerts").rect, element(&rt, "activity").rect);
    assert!(alerts[1] + alerts[3] <= feed[1] + 0.5, "the reminders {alerts:?} over the feed {feed:?}");
    // Snooze from its row: the card leaves the stack, the row moves under
    // Snoozed with Bring back.
    tap(&mut rt, "alert-snooze-fx-ev-customer");
    settle(&mut rt);
    assert_eq!(rt.state.ui.layers.top(), Some(Layer::SnoozeMenu));
    testing::tap_label(&mut rt, "menuitem", "5 minutes before start");
    settle(&mut rt);
    assert_eq!(texts_in(&rt, "activity-alerts").first().map(String::as_str), Some("Now · 1"));
    assert!(texts_in(&rt, "activity-alerts").contains(&"Snoozed · 1".to_owned()));
    assert!(rt.find("activity-card-meeting:fx-ev-customer").is_none(), "out of the stack while snoozed");
    assert!(rt.find("alert-unsnooze-fx-ev-customer").is_some() && rt.find("alert-join-fx-ev-customer").is_none());
    tap(&mut rt, "alert-unsnooze-fx-ev-customer");
    settle(&mut rt);
    assert!(rt.find("activity-card-meeting:fx-ev-customer").is_some(), "back in the stack");
    assert_eq!(texts_in(&rt, "activity-alerts").first().map(String::as_str), Some("Now · 2"));
    // Dismiss from its row: gone from both.
    tap(&mut rt, "alert-dismiss-fx-ev-pairing");
    settle(&mut rt);
    assert!(rt.find("alert-fx-ev-pairing").is_none() && rt.find("activity-card-meeting:fx-ev-pairing").is_none());
    assert_eq!(rt.state.ringing_alert_count(), 1);
}

#[test]
fn a_calendar_notice_in_the_feed_opens_its_day_on_the_calendar_and_then_its_dialog() {
    let mut rt = shown(testing::activity());
    rt.update(|s, _| s.ui.cal.anchor = fx::today() + chrono::Duration::days(14));
    tap(&mut rt, "activity-1793100000000");
    settle(&mut rt);
    assert!(rt.state.ui.shell.view == AppView::Calendar);
    assert_eq!(rt.state.ui.cal.anchor, fx::today(), "a notice naming no start opens on today");
    // Graph's answer for the event the notice names opens its dialog.
    let event = serde_json::from_value(serde_json::json!({ "id": "AAMkFXplanning=", "subject": "Planning" })).unwrap_or_else(|e| panic!("{e}"));
    rt.update(move |s, _| {
        s.on_meeting_notice_event("AAMkFXplanning=", Ok(event));
    });
    settle(&mut rt);
    assert_eq!(rt.state.ui.layers.event_modal.as_ref().map(|m| m.event.id.as_str()), Some("AAMkFXplanning="));
}

#[test]
fn a_calendar_notices_late_answer_opens_nothing_over_what_came_after_it() {
    let event = |id: &str| serde_json::from_value(serde_json::json!({ "id": id, "subject": "Planning" })).unwrap_or_else(|e| panic!("{e}"));
    let notice = |id: &str| Some(teams_model::activity::MeetingRef { event_id: id.into(), start: None });
    let mut s = testing::activity();
    s.open_meeting_notice(notice("first"));
    s.open_meeting_notice(notice("second"));
    s.on_meeting_notice_event("first", Ok(event("first")));
    assert!(s.ui.layers.event_modal.is_none(), "another notice was opened since");
    s.show_view(AppView::Chat);
    s.on_meeting_notice_event("second", Ok(event("second")));
    assert!(s.ui.layers.event_modal.is_none(), "the calendar was left");
}

#[test]
fn escape_peels_the_calendars_and_the_settings_layers_then_the_channels_files_then_its_thread() {
    let mut s = testing::thread();
    s.toggle_channel_files();
    let mut rt = shown(on_calendar(s));
    rt.update(|s, _| {
        // M10's.
        s.open_snooze_menu("fx-ev-customer", "act-calendar".to_owned());
        s.open_calendars_menu();
        s.open_new_event();
        // M11's.
        s.open_add_theme();
        // And an event's sheet, last (a press on its card would land on
        // the dialogs' backdrops).
        let customer = s.m.read().calendar.events.iter().find(|e| e.id == "fx-ev-customer").cloned();
        if let Some(e) = customer {
            s.open_event(e);
        }
        // (The event opened is the one the keyboard is on, and Escape in
        // the calendar lets that go before anything under the layers:
        // the calendar's own, not this order's.)
        s.ui.cal.focus = None;
    });
    settle(&mut rt);
    let expected: Vec<Escape> = Layer::STACK
        .into_iter()
        .filter(|&l| rt.state.ui.layers.is_open(l))
        .map(Escape::Layer)
        .chain([Escape::ChannelFiles(Pane::Main), Escape::OpenThread(Pane::Main)])
        .collect();
    assert_eq!(expected.len(), 7, "{expected:?}");
    let mut closed = Vec::new();
    while let Some(target) = rt.state.escape_target() {
        escape(&mut rt);
        assert_ne!(rt.state.escape_target(), Some(target.clone()), "{target:?} closed");
        closed.push(target);
        assert!(closed.len() <= expected.len(), "{closed:?}");
    }
    assert_eq!(closed, expected);
    assert!(rt.state.ui.files.is_none() && !rt.state.thread_open());
}

#[test]
fn escape_dismisses_the_theme_dialog_then_settings_then_the_files_panel() {
    let mut s = testing::thread();
    s.toggle_channel_files();
    let mut rt = shown(s);
    rt.update(|s, _| {
        s.open_settings();
        s.open_add_theme();
    });
    settle(&mut rt);
    assert_eq!(rt.state.ui.layers.top(), Some(Layer::AddThemeDialog));
    escape(&mut rt);
    assert_eq!(rt.state.ui.layers.top(), None);
    assert!(rt.state.settings_open(), "the page stays");
    assert!(rt.state.ui.files.is_some() && rt.state.thread_open(), "and what is under it");
    escape(&mut rt);
    settle(&mut rt);
    assert!(!rt.state.settings_open());
    escape(&mut rt);
    assert!(rt.state.ui.files.is_none() && rt.state.thread_open());
}

/// A drag of the edge keyed `key` by `dx`, in ten steps, and the window
/// at rest a moment after it, as the event loop runs it (the sidebar's
/// width is kept once the poll sees the kit's drag over).
fn drag(rt: &mut Runtime<Teams>, key: &str, dx: f32) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no {key}"));
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    for step in 1..=10 {
        rt.pointer_move(x + dx * step as f32 / 10.0, y);
        rt.frame(1.0 / 60.0);
    }
    rt.pointer_up(x + dx, y);
    settle(rt);
    testing::at_rest(rt, 0.5);
}

/// prefs.json as the window's cache holds it.
fn prefs_file(rt: &Runtime<Teams>) -> Option<serde_json::Value> {
    rt.state.svc.cache.load("prefs.json")
}

/// A shared calendar ticked in the Calendars menu, the thread panel's and
/// the sidebar's edges dragged.
fn tick_and_drag(rt: &mut Runtime<Teams>) {
    drag(rt, "thread-resize", 40.0);
    drag(rt, "sidebar-grip", 40.0);
    rt.update(|s, _| s.show_view(AppView::Calendar));
    settle(rt);
    tap(rt, "cal-list");
    settle(rt);
    testing::tap_label(rt, "menuitemcheckbox", "Holidays");
    settle(rt);
}

#[test]
fn the_calendars_ticked_and_the_panels_widths_are_settings_the_live_copy_saves() {
    // The live copy: each is in prefs.json the moment it is made.
    let mut s = on_calendar(testing::thread());
    s.show_view(AppView::Chat);
    s.svc.offline_mode = Mode::Live;
    let mut rt = shown(s);
    tick_and_drag(&mut rt);
    let (thread_w, sidebar_w) = (rt.state.ui.thread_w, rt.state.ui.shell.sidebar_w());
    assert_eq!((thread_w, sidebar_w), (360.0, 320.0), "dragged");
    assert_eq!((rt.state.m.read().prefs.thread_panel_w, rt.state.m.read().prefs.sidebar_w), (thread_w, sidebar_w));
    let file = prefs_file(&rt).unwrap_or_else(|| panic!("prefs.json saved"));
    assert_eq!(file["thread_panel_w"], 360.0);
    assert_eq!(file["sidebar_w"], 320.0);
    assert_eq!(file["shown_calendars"], serde_json::json!(["fx-cal-hol"]));
    // An offline window (judged as an observer): the same changes apply
    // in the window, and prefs.json is as it was read.
    let mut s = on_calendar(testing::thread());
    s.show_view(AppView::Chat);
    let mut rt = shown(s);
    let before = prefs_file(&rt);
    tick_and_drag(&mut rt);
    assert_eq!(rt.state.m.read().prefs.thread_panel_w, 360.0);
    assert!(rt.state.m.read().prefs.shown_calendars.contains(&"fx-cal-hol".to_owned()));
    assert_eq!(prefs_file(&rt), before, "never written");
}

#[test]
fn reminders_switched_back_on_in_the_settings_ring_again() {
    let mut s = fx::shown(CalView::WorkWeek);
    s.m.write().prefs.meeting_reminders = false;
    let list = fx::reminder_list(&s);
    s.on_reminders(Ok(list));
    let mut rt = shown(s);
    let wait = |rt: &mut Runtime<Teams>, seconds: u32| {
        for _ in 0..seconds {
            rt.frame(1.0);
        }
        settle(rt);
    };
    wait(&mut rt, 31);
    assert!(keys(&rt, "activity-card-meeting:").is_empty(), "off: none raised");
    rt.update(|s, tx| s.flip(Toggle::MeetingReminders, tx));
    assert!(rt.state.m.read().prefs.meeting_reminders);
    wait(&mut rt, 31);
    assert_eq!(keys(&rt, "activity-card-meeting:").len(), 2, "on: the two due ring");
}

#[test]
fn an_empty_conversation_offers_the_same_people_search_as_new_chat() {
    let mut rt = testing::runtime(testing::fixtures());
    testing::settle(&mut rt);
    testing::tap(&mut rt, "empty-new-chat");
    testing::settle(&mut rt);
    assert!(rt.state.ui.palette.open);
    assert_eq!(rt.state.ui.palette.mode, teams_rune::SearchMode::People);
}
