use std::sync::{Arc, Mutex};

use rune::Tx;
use teams_core::api::Mode;
use teams_core::realtime::{PushKind, PushMessage, TrouterEvent};
use teams_desktop::notify::{Clicked, Notification, Notifier};
use teams_model::overlay::Layer;
use teams_model::suggested::Feed;

use crate::scenes::DESIGN_REVIEW;
use crate::state::Pane;
use crate::testing;

#[derive(Clone, Default)]
struct Record(Arc<Mutex<Vec<Notification>>>);

impl Notifier for Record {
    fn show(&self, n: Notification) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).push(n);
    }
    fn dismiss(&self, _tag: &str) {}
}

fn chat() -> crate::state::Teams {
    let mut s = testing::notes();
    s.open(Pane::Main, DESIGN_REVIEW, None);
    s
}

#[test]
fn switching_accounts_preserves_drafts_open_chats_and_sidebar_per_account() {
    let mut s = chat();
    s.seed_demo_accounts();
    s.composer_mut(Pane::Main).set_text("Draft for Larkspur");
    assert_eq!(s.active_account_id(), "larkspur");
    assert_eq!(s.open_id(Pane::Main).as_deref(), Some(DESIGN_REVIEW));

    // Switch to Alder Works: gets its own sidebar and clean composer.
    let mut tx = Tx::default();
    s.switch_account_tx("alder", &mut tx);
    assert_eq!(s.active_account_id(), "alder");
    assert_eq!(s.m.read().accounts.active, 1);
    assert_eq!(s.composer(Pane::Main).text(), "");
    assert!(s.m.read().sidebar.find("19:alder-ops@thread.v2").is_some());
    assert!(s.m.read().sidebar.find(DESIGN_REVIEW).is_none());

    // Open an Alder chat and type a separate draft there.
    s.open(Pane::Main, "19:alder-ops@thread.v2", None);
    s.composer_mut(Pane::Main).set_text("Draft for Alder Works");

    // Switch back to Larkspur: original chat and draft are intact.
    s.switch_account_tx("larkspur", &mut tx);
    assert_eq!(s.active_account_id(), "larkspur");
    assert_eq!(s.open_id(Pane::Main).as_deref(), Some(DESIGN_REVIEW));
    assert_eq!(s.composer(Pane::Main).text(), "Draft for Larkspur");

    // Switch back to Alder: Alder's chat and draft are intact.
    s.switch_account_tx("alder", &mut tx);
    assert_eq!(s.open_id(Pane::Main).as_deref(), Some("19:alder-ops@thread.v2"));
    assert_eq!(s.composer(Pane::Main).text(), "Draft for Alder Works");
}

#[test]
fn parked_account_push_updates_unread_fires_org_notification_and_click_switches() {
    let mut s = chat();
    s.svc.offline_mode = Mode::Live;
    let record = Record::default();
    s.svc.desktop.notifier = Some(Box::new(record.clone()));
    s.seed_demo_accounts();
    let before_total = s.total_unread_badge_count();

    // Deliver a Trouter push to the parked Alder Works account for a new message.
    let mut tx = Tx::default();
    let push = TrouterEvent {
        conversation_id: "19:alder-ops@thread.v2".into(),
        kind: PushKind::Message(PushMessage {
            id: "1793199999999".into(),
            sender_name: "Nora Ellison".into(),
            sender_mri: "8:orgid:fx-nora-alder".into(),
            content: "Can you sign off on the Alder deck?".into(),
            message_type: "Text".into(),
            mentions: Vec::new(),
            reply_to: None,
        }),
    };
    let _ = s.with_account_slot("alder", &mut tx, |s, _| s.on_pushes(vec![push]));

    // Active account stays Larkspur, and Alder's notification carries its org & acct tag.
    assert_eq!(s.active_account_id(), "larkspur");
    assert_eq!(s.total_unread_badge_count(), before_total); // chat was already unread
    let shown = record.0.lock().unwrap_or_else(|e| e.into_inner()).clone();
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].tag, "acct:alder:19:alder-ops@thread.v2");
    assert!(shown[0].title.contains("Alder Works"), "title: {}", shown[0].title);

    // Clicking the notification switches to Alder Works and opens that chat.
    s.notification_clicked(
        Clicked { tag: shown[0].tag.clone(), token: None },
        &mut tx,
    );
    assert_eq!(s.active_account_id(), "alder");
    assert_eq!(s.open_id(Pane::Main).as_deref(), Some("19:alder-ops@thread.v2"));
}

#[test]
fn streamer_mode_masks_inactive_account_notifications() {
    let mut s = chat();
    s.svc.offline_mode = Mode::Live;
    s.m.write().prefs.streamer_mode = true;
    let record = Record::default();
    s.svc.desktop.notifier = Some(Box::new(record.clone()));
    s.seed_demo_accounts();

    let mut tx = Tx::default();
    let push = TrouterEvent {
        conversation_id: "19:alder-ops@thread.v2".into(),
        kind: PushKind::Message(PushMessage {
            id: "1793199999998".into(),
            sender_name: "Nora Ellison".into(),
            sender_mri: "8:orgid:fx-nora-alder".into(),
            content: "Secret roadmap".into(),
            message_type: "Text".into(),
            mentions: Vec::new(),
            reply_to: None,
        }),
    };
    let _ = s.with_account_slot("alder", &mut tx, |s, _| s.on_pushes(vec![push]));
    let shown = record.0.lock().unwrap_or_else(|e| e.into_inner()).clone();
    assert_eq!(shown.len(), 1);
    assert!(!shown[0].title.contains("Alder Works"), "org leaked in streamer mode: {}", shown[0].title);
    assert!(!shown[0].title.contains("Nora Ellison"), "name leaked in streamer mode: {}", shown[0].title);
    assert_eq!(shown[0].body, "New message");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn mcp_lists_all_accounts_and_reads_parked_sidebar_without_switching_ui() {
    use teams_mcp::AppQuery;
    use tokio::sync::oneshot;

    let mut s = chat();
    s.seed_demo_accounts();

    let (reply, mut rx) = oneshot::channel();
    s.answer_mcp(AppQuery::ListAccounts { reply });
    let list = rx.try_recv().expect("list_accounts answered");
    assert_eq!(list.len(), 2);
    assert!(list[0].active && list[0].org == "Larkspur");
    assert!(!list[1].active && list[1].org == "Alder Works" && list[1].unread == 3);

    // Query parked account's chats directly without changing the active account.
    let (reply, mut rx) = oneshot::channel();
    s.answer_mcp(AppQuery::ListChats { account: Some("alder".into()), reply });
    let alder_chats = rx.try_recv().expect("alder chats answered");
    assert_eq!(s.active_account_id(), "larkspur");
    assert!(alder_chats.iter().any(|c| c.id == "19:alder-ops@thread.v2"));
    assert!(alder_chats.iter().all(|c| c.id != DESIGN_REVIEW));
}

#[test]
fn draft_feed_filters_items_by_target_account() {
    let mut s = chat();
    s.seed_demo_accounts();
    let feed = Feed::parse(
        r#"{"version":1,"source":"Studio","drafts":[
            {"id":"d-lark","account":"Larkspur","conversation":"19:fx-design@thread.v2","text":"Larkspur note"},
            {"id":"d-alder","account":"Alder Works","conversation":"19:alder-ops@thread.v2","text":"Alder note"},
            {"id":"d-untagged","conversation":"19:fx-design@thread.v2","text":"Primary default"}
        ]}"#,
    )
    .expect("feed parses");

    // Primary active (Larkspur) receives its own + untagged, NOT Alder's.
    s.receive_draft_feed(feed.clone());
    let lark_ids: Vec<String> = s
        .m
        .read()
        .compose
        .suggested
        .feed
        .as_ref()
        .expect("feed")
        .drafts
        .iter()
        .map(|d| d.id.clone())
        .collect();
    assert_eq!(lark_ids, ["d-lark", "d-untagged"]);

    // Secondary (Alder Works) receives ONLY Alder's, NOT Larkspur's or untagged.
    let mut tx = Tx::default();
    s.switch_account_tx("alder", &mut tx);
    s.receive_draft_feed(feed);
    let alder_ids: Vec<String> = s
        .m
        .read()
        .compose
        .suggested
        .feed
        .as_ref()
        .expect("feed")
        .drafts
        .iter()
        .map(|d| d.id.clone())
        .collect();
    assert_eq!(alder_ids, ["d-alder"]);
}

#[test]
fn manage_accounts_modal_opens_and_closes_on_escape() {
    let mut s = chat();
    s.seed_demo_accounts();
    s.open_manage_accounts();
    assert_eq!(s.ui.layers.top(), Some(Layer::ManageAccounts));
    s.dismiss_top_layer();
    assert_eq!(s.ui.layers.top(), None);
}
