use teams_model::suggested::Feed;

use crate::Pane;
use crate::testing::{DESIGN_REVIEW, INCIDENT_POST, INCIDENTS, channel, element, fixtures, runtime_sized, settle, tap};

const FEED: &str = include_str!("../../../tests/fixtures/drafts/reaction.json");
const APPROVE: &str = "approve-reaction-pane-main-design-review-like";

#[test]
fn only_the_target_shows_the_current_proposal_and_streamer_mode_hides_its_words() {
    let mut s = fixtures();
    s.open(Pane::Main, DESIGN_REVIEW, None);
    s.composer_mut(Pane::Main).set_text("My own draft");
    s.receive_draft_feed(Feed::parse(FEED).unwrap());
    let mut rt = runtime_sized(s, (640.0, 480.0));
    settle(&mut rt);
    let button = element(&rt, APPROVE);
    assert!(button.path.split('/').any(|part| part == "m-1793185380031"));
    assert_eq!(button.visible, button.rect);
    assert_eq!(rt.elements().iter().filter(|e| e.key.as_deref() == Some(APPROVE)).count(), 1);
    assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some("Acknowledge the spacing update")));
    assert!(rt.find(&format!("draft-{DESIGN_REVIEW}")).is_some());
    tap(&mut rt, APPROVE);
    assert!(rt.state.notice_text().is_some_and(|t| t.contains("live app")));
    assert!(rt.state.message_in(Pane::Main, "1793185380031").unwrap().reactions.is_empty());
    rt.update(|s, _| s.m.write().prefs.streamer_mode = true);
    settle(&mut rt);
    for e in rt.elements() {
        for words in [e.text, e.help, e.label, e.description, e.accessible_name].into_iter().flatten() {
            assert!(!words.contains("Acknowledge the spacing") && !words.contains("Confirm the design"), "{words}");
        }
    }
    rt.update(|s, _| s.receive_draft_feed(Feed::parse(&FEED.replace("\"like\"", "\"heart\"")).unwrap()));
    settle(&mut rt);
    assert_eq!(element(&rt, APPROVE).label.as_deref(), Some("Approve suggested heart reaction"));
    rt.update(|s, _| s.receive_draft_feed(Feed::parse(r#"{"version":1,"reactions":[]}"#).unwrap()));
    settle(&mut rt);
    assert!(rt.find(APPROVE).is_none());
    assert!(rt.find(&format!("draft-{DESIGN_REVIEW}")).is_none());
    assert_eq!(rt.state.composer(Pane::Main).text(), "My own draft");
}

#[test]
fn narrow_messages_keep_the_reason_readable_and_both_buttons_together() {
    let mut s = fixtures();
    s.open(Pane::Main, DESIGN_REVIEW, None);
    s.receive_draft_feed(Feed::parse(FEED).unwrap());
    let mut rt = runtime_sized(s, (560.0, 480.0));
    settle(&mut rt);
    let reason = rt.elements().into_iter().find(|e| e.text.as_deref() == Some("Acknowledge the spacing update")).unwrap();
    let approve = element(&rt, APPROVE);
    let dismiss = element(&rt, "dismiss-reaction-pane-main-design-review-like");
    assert!(reason.visible[2] >= 110.0, "reason too narrow: {:?}", reason.visible);
    assert!(reason.rect[1] + reason.rect[3] <= approve.rect[1]);
    assert_eq!(approve.rect[1], dismiss.rect[1]);
    assert_eq!(approve.visible, approve.rect);
    assert_eq!(dismiss.visible, dismiss.rect);
}

#[test]
fn a_channel_reaction_opens_the_right_pane_even_when_the_thread_covers_the_channel() {
    for (thread, message, pane) in [(Some(INCIDENT_POST), "1761740300000", "thread"), (None, INCIDENT_POST, "main")] {
        let mut s = channel();
        let mut feed = Feed::parse(FEED).unwrap();
        let item = &mut feed.reactions[0];
        item.conversation = INCIDENTS.into();
        item.message = message.into();
        item.thread = thread.map(str::to_owned);
        s.receive_draft_feed(feed);
        let mut rt = runtime_sized(s, (660.0, 720.0));
        rt.update(|s, tx| s.open_draft_chat(INCIDENTS, tx));
        settle(&mut rt);
        assert_eq!(rt.state.thread_open(), thread.is_some());
        let button = element(&rt, &format!("approve-reaction-pane-{pane}-design-review-like"));
        assert!(button.path.split('/').any(|part| part == format!("m-{message}")));
        assert_eq!(button.visible, button.rect);
    }
}
