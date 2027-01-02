//! The desktop's part, offline over the synthetic fixtures with a fake
//! notifier in place of the desktop's server: an observer (as an offline
//! window judges) never shows, withdraws or plays anything, however its
//! pushes come; the live copy (an offline window judged as the live one)
//! announces a new message elsewhere as teams-model's rules say, withdraws
//! it when the chat is opened, read elsewhere or the window comes back to
//! it, waits for a channel's own settings before a post, and a click opens
//! the chat in the main pane; and whether the user is here follows the
//! session's idle time when the desktop tells it.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use teams_core::api::Mode;
use teams_core::api::models::ChannelNotifySettings;
use teams_core::realtime::{PushKind, PushMessage, TrouterEvent};
use teams_desktop::notify::{Clicked, Notification, Notifier, Picture};
use teams_model::AppView;
use teams_model::streamer::scramble;
use teams_rune::testing::{self, DESIGN_REVIEW, INCIDENTS, NOTES};
use teams_rune::{Pane, Teams};

/// What the fake notifier was asked to do.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Asked {
    Show(Notification),
    Dismiss(String),
}

/// A notifier that only records.
#[derive(Clone, Default)]
struct Record(Rc<RefCell<Vec<Asked>>>);

impl Notifier for Record {
    fn show(&self, notification: Notification) {
        self.0.borrow_mut().push(Asked::Show(notification));
    }
    fn dismiss(&self, tag: &str) {
        self.0.borrow_mut().push(Asked::Dismiss(tag.to_owned()));
    }
}

impl Record {
    fn take(&self) -> Vec<Asked> {
        std::mem::take(&mut self.0.borrow_mut())
    }

    fn shown(&self) -> Vec<(String, String, String)> {
        self.take()
            .into_iter()
            .filter_map(|a| match a {
                Asked::Show(n) => Some((n.tag, n.title, n.body)),
                Asked::Dismiss(_) => None,
            })
            .collect()
    }
}

/// The notes chat open, signed in as the fixtures' user, with `record` as
/// its notifier, judged as `mode` would.
fn window(mode: Mode, record: &Record) -> Teams {
    let mut s = testing::notes();
    s.svc.offline_mode = mode;
    s.svc.desktop.notifier = Some(Box::new(record.clone()));
    s
}

fn message(id: i64, from: &str, mentions: &[&str]) -> PushMessage {
    PushMessage {
        id: id.to_string(),
        sender_name: "Jordan Price".into(),
        sender_mri: from.into(),
        content: "<p>Hello <b>there</b></p>".into(),
        message_type: "RichText/Html".into(),
        mentions: mentions.iter().map(|m| m.to_string()).collect(),
        reply_to: None,
    }
}

fn pushed(conv: &str, msg: PushMessage) -> Vec<TrouterEvent> {
    vec![TrouterEvent { conversation_id: conv.into(), kind: PushKind::Message(msg) }]
}

const NOW: i64 = 1_761_800_000_000;
const SOMEONE: &str = "8:orgid:fx-someone";

#[test]
fn an_observer_never_notifies_withdraws_or_counts() {
    let record = Record::default();
    let mut s = window(Mode::Observer, &record);
    assert!(!s.desktop_live());
    s.on_pushes(pushed(DESIGN_REVIEW, message(NOW, SOMEONE, &[])));
    s.maybe_notify(DESIGN_REVIEW, message(NOW + 1, SOMEONE, &[]), false);
    s.on_pushes(vec![TrouterEvent { conversation_id: DESIGN_REVIEW.into(), kind: PushKind::Read { last_read_id: NOW + 1 } }]);
    s.open(Pane::Main, DESIGN_REVIEW, None);
    s.on_focus(true);
    s.update_badge();
    assert_eq!(record.take(), [], "an observer asks nothing of the desktop");
    // The push still reached the sidebar.
    assert!(s.m.read().sidebar.find(DESIGN_REVIEW).is_some());
}

#[test]
fn a_guarded_live_copy_only_notifies_for_the_test_chats() {
    let record = Record::default();
    let runtime = tokio::runtime::Builder::new_current_thread().build().unwrap();
    let session = teams_core::auth::Session {
        refresh_token: "fixture".into(), tenant_id: "fixture".into(), user_id: "fx-me".into(), display_name: None, email: None, org_name: None,
    };
    let tokens = std::sync::Arc::new(teams_core::auth::TokenManager::fixed(session, "fixture"));
    let allowlist = format!("{NOTES},{DESIGN_REVIEW}");
    let canary = teams_core::api::gate::Canary::parse(&allowlist, NOW).unwrap();
    let client = teams_core::api::TeamsClient::with_mode(tokens, Mode::Canary(canary));
    let mut s = testing::online_with(testing::notes(), client, teams_rune::Role::Live, runtime.handle().clone());
    s.svc.desktop.notifier = Some(Box::new(record.clone()));
    let unapproved = "19:other-group@thread.v2";
    s.maybe_notify(unapproved, message(NOW, SOMEONE, &[]), false);
    assert!(record.shown().is_empty());
    s.maybe_notify(DESIGN_REVIEW, message(NOW, SOMEONE, &[]), false);
    let shown = record.shown();
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].0, DESIGN_REVIEW);
}

#[test]
fn the_live_copy_announces_a_message_elsewhere_and_withdraws_it_when_its_chat_is_answered() {
    let record = Record::default();
    let mut s = window(Mode::Live, &record);
    assert!(s.desktop_live());
    s.on_pushes(pushed(DESIGN_REVIEW, message(NOW, SOMEONE, &[])));
    assert_eq!(record.shown(), [(DESIGN_REVIEW.to_owned(), "Jordan Price in Design review".to_owned(), "Hello there".to_owned())]);

    // Not for the chat on screen, nor our own, nor on Do not disturb, nor
    // with notifications off.
    s.on_pushes(pushed(NOTES, message(NOW + 1, SOMEONE, &[])));
    let me = s.m.read().me.mri();
    s.on_pushes(pushed(DESIGN_REVIEW, message(NOW + 2, &me, &[])));
    s.m.write().people.mine = Some("DoNotDisturb".into());
    s.on_pushes(pushed(DESIGN_REVIEW, message(NOW + 3, SOMEONE, &[])));
    s.m.write().people.mine = None;
    s.m.write().prefs.notifications = false;
    s.on_pushes(pushed(DESIGN_REVIEW, message(NOW + 4, SOMEONE, &[])));
    s.m.write().prefs.notifications = true;
    assert_eq!(record.shown(), []);

    // Read elsewhere: its notification goes with the badge.
    s.on_pushes(pushed(DESIGN_REVIEW, message(NOW + 5, SOMEONE, &[])));
    record.take();
    s.on_pushes(vec![TrouterEvent { conversation_id: DESIGN_REVIEW.into(), kind: PushKind::Read { last_read_id: NOW + 5 } }]);
    assert_eq!(record.take(), [Asked::Dismiss(DESIGN_REVIEW.into())]);

    // Opened here.
    s.on_pushes(pushed(DESIGN_REVIEW, message(NOW + 6, SOMEONE, &[])));
    record.take();
    s.open(Pane::Main, DESIGN_REVIEW, None);
    assert_eq!(record.take(), [Asked::Dismiss(DESIGN_REVIEW.into())]);

    // The window come back to, with the chat open.
    s.on_focus(false);
    s.on_focus(true);
    assert_eq!(record.take(), [Asked::Dismiss(DESIGN_REVIEW.into())]);
    s.on_focus(true);
    assert_eq!(record.take(), [], "only on coming back");
}

#[test]
fn in_streamer_mode_a_notification_names_nobody_and_shows_no_face() {
    let record = Record::default();
    let mut s = window(Mode::Live, &record);
    s.m.write().prefs.streamer_mode = true;
    let mut msg = message(NOW, SOMEONE, &[]);
    msg.content = "<p>Ask Jordan Price and Nora about it</p>".into();
    s.on_pushes(pushed(DESIGN_REVIEW, msg));
    let asked = record.take();
    let [Asked::Show(shown)] = asked.as_slice() else { panic!("one notification: {asked:?}") };
    let (person, chat) = (scramble("Jordan Price"), scramble("Design review"));
    assert_eq!(shown.title, format!("{person} in {chat}"));
    assert_eq!(shown.body, "New message", "even short names in the message must stay private");
    assert!(!matches!(shown.image, Some(Picture::Rgba(_))), "the app's icon, never the sender's picture");
}

/// A channel of the fixtures' team that isn't muted (Incidents is).
const BUILDS: &str = "19:fx-eng-builds@thread.tacv2";

#[test]
fn a_channel_post_waits_for_its_channels_own_settings() {
    let record = Record::default();
    let mut s = window(Mode::Live, &record);
    // Offline nothing is fetched, so nothing is shown.
    s.maybe_notify(BUILDS, message(NOW, SOMEONE, &[]), false);
    assert_eq!(record.shown(), []);
    // A mention of me needs no settings; a muted channel stays quiet even
    // so.
    let me = s.m.read().me.mri();
    s.maybe_notify(BUILDS, message(NOW + 1, SOMEONE, &[&me]), false);
    assert_eq!(record.shown().len(), 1);
    s.maybe_notify(INCIDENTS, message(NOW + 1, SOMEONE, &[&me]), false);
    assert_eq!(record.shown(), []);
    // The settings come: they say, and the post that waited is weighed
    // again.
    let quiet = ChannelNotifySettings::default();
    s.on_channel_settings(BUILDS, Ok(quiet), message(NOW + 2, SOMEONE, &[]));
    assert_eq!(record.shown(), [], "the defaults announce no post");
    let posts = ChannelNotifySettings { all_new_posts: Some("Banner".into()), ..Default::default() };
    s.on_channel_settings(BUILDS, Ok(posts), message(NOW + 3, SOMEONE, &[]));
    assert_eq!(record.shown().len(), 1);
    // Kept a while: the next post needs no fetch.
    s.maybe_notify(BUILDS, message(NOW + 4, SOMEONE, &[]), false);
    assert_eq!(record.shown().len(), 1);
}

#[test]
fn a_click_opens_its_chat_in_the_main_pane_over_the_settings() {
    let record = Record::default();
    let mut rt = testing::runtime(window(Mode::Live, &record));
    rt.update(|s, _| s.open_settings());
    testing::settle(&mut rt);
    rt.update(|s, tx| s.notification_clicked(Clicked { tag: DESIGN_REVIEW.into(), token: None }, tx));
    testing::settle(&mut rt);
    assert!(!rt.state.settings_open());
    assert!(rt.state.ui.shell.view == AppView::Chat);
    assert_eq!(rt.state.open_id(Pane::Main).as_deref(), Some(DESIGN_REVIEW));
}

#[test]
fn whether_the_user_is_here_follows_the_idle_time_when_the_desktop_tells_it() {
    let record = Record::default();
    let mut s = window(Mode::Live, &record);
    s.on_focus(false);
    assert!(!s.user_present(), "unknown idle time: the window's focus");
    s.on_machine_idle(Ok(Duration::from_secs(20)));
    assert!(s.user_present(), "input twenty seconds ago");
    s.on_machine_idle(Ok(Duration::from_secs(6 * 60)));
    assert!(!s.user_present(), "six minutes without input");
    s.on_focus(true);
    assert!(!s.user_present(), "the focus doesn't count while the idle time is known");
    s.on_machine_idle(Err(anyhow::anyhow!("no idle monitor")));
    assert!(s.user_present(), "back to the focus");
}

#[test]
fn a_push_does_not_move_the_filters_highlight_to_another_chat() {
    let mut s = testing::sidebar_of(3);
    {
        let mut guard = s.m.write();
        let m = &mut *guard;
        m.sidebar.recent = std::mem::take(&mut m.sidebar.folders[0].chats);
    }
    s.ui.shell.filter = rune::TextEdit::new("Fixture");
    s.filter_changed();
    s.ui.shell.filter_ix = 1;
    let picked = s.filter_highlight();
    assert_eq!(picked, Some(testing::chat_id(1)));
    s.on_pushes(pushed(&testing::chat_id(2), message(NOW, SOMEONE, &[])));
    assert_eq!(s.filter_highlight(), picked);
}

#[test]
fn a_channel_mention_that_comes_while_its_settings_are_fetched_is_announced() {
    let record = Record::default();
    let (mut s, _undriven) = testing::online_as(testing::notes(), teams_rune::Role::Live);
    s.svc.desktop.notifier = Some(Box::new(record.clone()));
    s.maybe_notify(BUILDS, message(NOW, SOMEONE, &[]), false);
    s.maybe_notify(BUILDS, message(NOW + 1, SOMEONE, &[BUILDS]), false);
    assert_eq!(record.shown(), []);
    s.on_channel_settings(BUILDS, Ok(ChannelNotifySettings::default()), message(NOW, SOMEONE, &[]));
    assert_eq!(record.shown().len(), 1);
}
