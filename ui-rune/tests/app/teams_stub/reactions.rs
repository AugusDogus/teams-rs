//! Approve and Dismiss through the rendered controls. The Teams service
//! and draft feed have different listeners, credentials and request paths.

use super::*;
use super::draft_feed::Inbox;
use teams_model::suggested::Feed;

const BODY: &str = include_str!("../../fixtures/drafts/reaction.json");
const MESSAGE: &str = "1793185380031";
const APPROVE: &str = "approve-reaction-pane-main-design-review-like";
const DISMISS: &str = "dismiss-reaction-pane-main-design-review-like";

async fn start() -> (Box<rune::Runtime<Teams>>, Service, Inbox) {
    let (mut rt, service, inbox, source) = super::draft_feed::chat("/drafts/design-review-like").await;
    for (status, body) in [("200 OK", BODY), ("304 Not Modified", "")] {
        let tag = rt.state.m.read().compose.suggested.etag().map(str::to_owned);
        let (response, _) = tokio::join!(source.fetch(tag.as_deref()), inbox.respond("GET", status, body));
        rt.update(|s, tx| assert!(s.on_draft_feed(&source, response, tx)));
        settle(&mut rt);
        assert!(rt.find(APPROVE).is_some());
    }
    (rt, service, inbox)
}

async fn answer_reaction(service: &Service, status: &str) {
    let path = format!("{MESSAGES}/{MESSAGE}/properties?name=emotions");
    let body = service.answer("PUT", &path, status, "{}").await;
    assert_eq!(body["emotions"]["key"], "like");
    assert!(body["emotions"]["value"].is_number());
}

fn mine(rt: &rune::Runtime<Teams>) -> bool {
    rt.state.message_in(Pane::Main, MESSAGE).unwrap().reactions == [("like".to_owned(), 1, true)]
}

async fn quiet(listener: &TcpListener) {
    assert!(timeout(Duration::from_millis(50), listener.accept()).await.is_err(), "unexpected request");
}

#[tokio::test]
async fn approve_adds_once_then_reports_done_and_a_late_poll_cannot_bring_it_back() {
    let (mut rt, service, inbox) = start().await;
    tap(&mut rt, APPROVE);
    tap(&mut rt, APPROVE);
    quiet(&inbox.listener).await;
    assert!(!mine(&rt));
    answer_reaction(&service, "200 OK").await;
    wait_for(&mut rt, "confirmed chip", mine).await;
    inbox.report(json!({"status":"done"})).await;
    wait_for(&mut rt, "settled suggestion", |rt| rt.find(APPROVE).is_none()).await;
    rt.update(|s, _| s.receive_draft_feed(Feed::parse(BODY).unwrap()));
    settle(&mut rt);
    assert!(mine(&rt) && rt.find(APPROVE).is_none());
    quiet(&service.listener).await;
    quiet(&inbox.listener).await;
}

#[tokio::test]
async fn keyboard_review_sends_only_the_focused_action() {
    for (target, key) in [(APPROVE, rune::Key::Enter), (DISMISS, rune::Key::Text(" ".into()))] {
        let (mut rt, service, inbox) = start().await;
        rt.update(|_, tx| tx.focus(target, true));
        settle(&mut rt);
        assert!(element(&rt, target).focused);
        testing::press(&mut rt, key, rune::Mods::default());
        if target == APPROVE {
            answer_reaction(&service, "200 OK").await;
            wait_for(&mut rt, "confirmed chip", mine).await;
            inbox.report(json!({"status":"done"})).await;
        } else {
            inbox.report(json!({"status":"dismissed"})).await;
            wait_for(&mut rt, "feedback field", |rt| rt.find("draft-feedback-text").is_some()).await;
            assert!(!mine(&rt));
        }
        wait_for(&mut rt, "settled suggestion", |rt| rt.find(APPROVE).is_none()).await;
        quiet(&service.listener).await;
        quiet(&inbox.listener).await;
    }
}

#[tokio::test]
async fn a_failed_write_stays_open_and_retrying_a_failed_report_never_toggles_the_reaction() {
    let (mut rt, service, inbox) = start().await;
    tap(&mut rt, APPROVE);
    answer_reaction(&service, "403 Forbidden").await;
    wait_for(&mut rt, "write failure", |rt| rt.state.notice_text().is_some_and(|t| t.contains("failed"))).await;
    assert!(!mine(&rt));
    // The isolated chat above omits window chrome. Show its actual failure
    // in a fixture window and switch streamer mode while the notice is up.
    let mut window = testing::fixtures();
    window.ui.menus.notice.clone_from(&rt.state.ui.menus.notice);
    let mut window = testing::runtime(window);
    settle(&mut window);
    assert!(window.find("notice-copy").is_some());
    window.update(|s, _| s.m.write().prefs.streamer_mode = true);
    settle(&mut window);
    assert_eq!(element(&window, "notice-text").text.as_deref(), Some("Approving a suggested reaction failed. Try again."));
    assert!(window.find("notice-copy").is_none() && window.find("notice-text-codes").is_none());
    quiet(&inbox.listener).await;
    tap(&mut rt, APPROVE);
    answer_reaction(&service, "200 OK").await;
    wait_for(&mut rt, "confirmed chip", mine).await;
    assert_eq!(inbox.respond("POST", "503 Unavailable", "").await, json!({"status":"done"}));
    wait_for(&mut rt, "report failure", |rt| rt.state.notice_text().is_some_and(|t| t.contains("Approve again"))).await;
    tap(&mut rt, APPROVE);
    inbox.report(json!({"status":"done"})).await;
    wait_for(&mut rt, "retry accepted", |rt| rt.find(APPROVE).is_none()).await;
    assert!(mine(&rt));
    quiet(&service.listener).await;
}

#[tokio::test]
async fn approving_a_reaction_already_on_the_message_only_completes_the_proposal() {
    let (mut rt, service, inbox) = start().await;
    rt.update(|s, _| {
        let mut model = s.m.write();
        let pane = &mut model.panes[0];
        let teams_rune::History::Known(messages) = &mut pane.conv.as_mut().unwrap().history else { panic!("fixture history") };
        let message = messages.iter_mut().find(|m| m.id == MESSAGE).unwrap();
        message.reactions.push(("like".into(), 3, true));
        pane.rev += 1;
    });
    settle(&mut rt);
    tap(&mut rt, APPROVE);
    inbox.report(json!({"status":"done"})).await;
    wait_for(&mut rt, "already reacted", |rt| rt.find(APPROVE).is_none()).await;
    assert_eq!(rt.state.message_in(Pane::Main, MESSAGE).unwrap().reactions, [("like".into(), 3, true)]);
    quiet(&service.listener).await;
}

#[tokio::test]
async fn dismissal_and_optional_feedback_only_go_to_the_feed() {
    let (mut rt, service, inbox) = start().await;
    tap(&mut rt, DISMISS);
    inbox.report(json!({"status":"dismissed"})).await;
    wait_for(&mut rt, "feedback field", |rt| rt.find("draft-feedback-text").is_some()).await;
    assert!(rt.find(APPROVE).is_none() && !mine(&rt));
    assert_eq!(element(&rt, "draft-feedback-send").label.as_deref(), Some("Send your feedback on this reaction to Design Assistant"));
    rt.update(|s, _| s.composer_mut(Pane::Main).draft_feedback_text = rune::TextEdit::new("é".repeat(5001)));
    settle(&mut rt);
    tap(&mut rt, "draft-feedback-send");
    inbox.report(json!({"status":"dismissed", "feedback":"é".repeat(5000)})).await;
    wait_for(&mut rt, "feedback sent", |rt| rt.find("draft-feedback-text").is_none()).await;
    quiet(&service.listener).await;
}

#[tokio::test]
async fn a_revised_proposal_cannot_be_completed_by_the_original_request() {
    let (mut rt, service, inbox) = start().await;
    tap(&mut rt, APPROVE);
    rt.update(|s, _| s.receive_draft_feed(Feed::parse(&BODY.replace("\"like\"", "\"heart\"")).unwrap()));
    answer_reaction(&service, "200 OK").await;
    wait_for(&mut rt, "confirmed chip", mine).await;
    quiet(&inbox.listener).await;
    assert_eq!(element(&rt, APPROVE).label.as_deref(), Some("Approve suggested heart reaction"));
}

#[tokio::test]
async fn a_refused_reaction_change_is_undone_and_says_so() {
    let (mut rt, service, _inbox, _source) = super::draft_feed::chat("/unused").await;
    let delta = format!("{MESSAGES}?syncState=fx-c1");
    let react = format!("{MESSAGES}/{MESSAGE}/properties?name=emotions");
    let next = format!("{}{delta}", service.base);
    rt.update(|s, _| {
        let mut model = s.m.write();
        let pane = &mut model.panes[0];
        let conv = pane.conv.as_mut().unwrap();
        conv.net.sync = Some(next.clone());
        let teams_rune::History::Known(messages) = &mut conv.history else { panic!("fixture history") };
        messages.iter_mut().find(|m| m.id == MESSAGE).unwrap().reactions = vec![("like".into(), 1, true)];
        pane.rev += 1;
    });
    settle(&mut rt);
    rt.update(|s, _| s.toggle_reaction(Pane::Main, MESSAGE, "like", false));
    let handle = tokio::runtime::Handle::current();
    let asked = service.drive(&mut rt, &handle, |path, req| match (req.method.as_str(), path) {
        ("DELETE", p) if p == react => ("403 Forbidden", "{}".into()),
        ("GET", p) if p == delta => ("200 OK", json!({"messages": [], "_metadata": {"syncState": next}}).to_string()),
        _ => ("200 OK", "{}".into()),
    }).await;
    assert_eq!(count_requests(&service, &asked, "DELETE", &react), 1);
    assert!(mine(&rt), "the service still has it, so the chip does too");
    assert!(rt.state.notice_text().is_some_and(|t| t.starts_with("Reaction not saved")));
}
