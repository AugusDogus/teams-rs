//! Approve and Dismiss through the rendered controls. The Teams service
//! and draft feed have different listeners, credentials and request paths.

use super::*;
use teams_core::draft_feed::Source;
use teams_model::suggested::Feed;

const BODY: &str = include_str!("../../fixtures/drafts/reaction.json");
const MESSAGE: &str = "1793185380031";
const APPROVE: &str = "approve-reaction-pane-main-design-review-like";
const DISMISS: &str = "dismiss-reaction-pane-main-design-review-like";

struct Inbox(TcpListener);

impl Inbox {
    async fn respond(&self, method: &str, status: &str, body: &str) -> Value {
        let (mut stream, _) = timeout(WAIT, self.0.accept()).await.expect("missing feed request").unwrap();
        let request = super::super::notes_stub::read_request(&mut stream).await.unwrap();
        assert_eq!(request.header("authorization"), Some("Bearer fixture"));
        assert_eq!(request.method, method);
        assert_eq!(request.target, if method == "GET" { "/drafts" } else { "/drafts/design-review-like" });
        if status.starts_with("304") {
            assert_eq!(request.header("if-none-match"), Some("\"v1\""));
        }
        let response = format!("HTTP/1.1 {status}\r\nETag: \"v1\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        stream.write_all(response.as_bytes()).await.unwrap();
        if request.body.is_empty() { Value::Null } else { serde_json::from_str(&request.body).unwrap() }
    }

    async fn report(&self, expected: Value) {
        assert_eq!(self.respond("POST", "204 No Content", "").await, expected);
    }
}

async fn start() -> (rune::Runtime<Teams>, Service, Inbox) {
    let (service, client) = Service::start(Mode::Live).await;
    let inbox = Inbox(TcpListener::bind(("127.0.0.1", 0)).await.unwrap());
    let source = Source { url: format!("http://{}/drafts", inbox.0.local_addr().unwrap()), token: "fixture".into() };
    // Only the chat. No network polls, profile setup or real account.
    let size = (840.0, 760.0);
    let mut spec = rune::AppSpec::new("Suggested reaction", size, testing::fixtures, |s, cx| {
        let _look = teams_rune::look::Look::install(&s.m.read().prefs, cx.system_dark());
        let mut floating = Vec::new();
        let chat = teams_rune::threads::chat_area(s, 840.0, &mut floating);
        rune::col().w_full().h_full().child(chat).children(floating)
    });
    spec.fonts = rune_theme_opencode::FONTS;
    let app = rune::App::new(spec);
    let online = Online::new(app.handle(), tokio::runtime::Handle::current(), client.into(), Role::Live);
    let mut s = testing::fixtures();
    s.open(Pane::Main, DESIGN_REVIEW, None);
    s.m.write().compose.suggested.source = Some(source.clone());
    let s = s.online(testing::fixture_me(), online);
    let mut rt = app.init(move || s).headless_runtime(size, rune::Env::new(true, 1.0));
    rt.frame(0.0);
    // Visible rows request their avatars at layout. Finish those reads
    // first so an unexpected write cannot hide among the fixture traffic.
    service
        .drive(&mut rt, &tokio::runtime::Handle::current(), |path, req| {
            assert_eq!(req.method, "GET");
            assert!(path.contains("/profilepicturev2/"), "{path}");
            ("404 Not Found", String::new())
        })
        .await;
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
    quiet(&inbox.0).await;
    assert!(!mine(&rt));
    answer_reaction(&service, "200 OK").await;
    wait_for(&mut rt, "confirmed chip", mine).await;
    inbox.report(json!({"status":"done"})).await;
    wait_for(&mut rt, "settled suggestion", |rt| rt.find(APPROVE).is_none()).await;
    rt.update(|s, _| s.receive_draft_feed(Feed::parse(BODY).unwrap()));
    settle(&mut rt);
    assert!(mine(&rt) && rt.find(APPROVE).is_none());
    quiet(&service.listener).await;
    quiet(&inbox.0).await;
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
        quiet(&inbox.0).await;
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
    quiet(&inbox.0).await;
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
    quiet(&inbox.0).await;
    assert_eq!(element(&rt, APPROVE).label.as_deref(), Some("Approve suggested heart reaction"));
}
