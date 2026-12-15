use teams_core::api::Mode;
use teams_core::draft_feed::Source;
use teams_model::suggested::{DraftFile, Feed};

use crate::testing::{DESIGN_REVIEW, fixtures};
use crate::{Pane, Sending, Teams};

const PANE: Pane = Pane::Main;

fn chat() -> (Teams, Feed) {
    let mut s = fixtures();
    s.svc.offline_mode = Mode::Live;
    s.open(PANE, DESIGN_REVIEW, None);
    let feed = Feed::parse(include_str!("../../../tests/fixtures/drafts/design-review.json")).expect("draft");
    s.receive_draft_feed(feed.clone());
    (s, feed)
}

fn send(s: &mut Teams) -> String {
    assert!(s.send_now(PANE));
    let Some(Sending::Message { outgoing, .. }) = &s.composer(PANE).sending else { panic!("missing send") };
    outgoing.pending_id.clone()
}

fn listed(s: &Teams) -> usize {
    s.m.read().sidebar.rows.iter().find_map(|row| match row {
        teams_model::SideRow::Draft(d) if d.conversation == DESIGN_REVIEW => Some(d.count),
        _ => None,
    }).unwrap_or_default()
}

#[test]
fn a_send_hides_only_its_own_draft_in_a_group() {
    let (mut s, mut feed) = chat();
    let mut other = feed.drafts[0].clone();
    other.id = "other".into();
    other.text = "I can bring the sketches.".into();
    feed.drafts.push(other.clone());
    s.receive_draft_feed(feed.clone());
    s.insert_suggestion(PANE, &feed.drafts[0].id);
    assert_eq!(listed(&s), 2);
    let pending = send(&mut s);
    s.receive_draft_feed(feed);
    assert_eq!(listed(&s), 1);
    assert_eq!(s.suggestion_list(PANE), [other]);
    assert!(s.on_sent(PANE, &pending, Ok(DESIGN_REVIEW.into())));
    assert_eq!(listed(&s), 1);
}

#[test]
fn retry_completes_only_the_sent_draft_and_keeps_the_new_one() {
    let (mut s, mut feed) = chat();
    let first = feed.drafts[0].id.clone();
    s.insert_suggestion(PANE, &first);
    s.composer_mut(PANE).replace_text("I rewrote this before sending.");
    assert_eq!(listed(&s), 1);
    let pending = send(&mut s);
    assert_eq!(listed(&s), 0, "the pending message takes the draft's place immediately");
    assert!(s.on_sent(PANE, &pending, Err(anyhow::anyhow!("temporary failure"))));
    assert_eq!(listed(&s), 1, "a failed send restores the draft");
    assert!(s.m.read().compose.suggested.settled.is_empty());

    let mut next = feed.drafts[0].clone();
    next.id = "next".into();
    next.text = "Here are the other layouts.".into();
    feed.drafts.push(next.clone());
    s.receive_draft_feed(feed);
    s.insert_suggestion(PANE, &next.id);
    s.retry_failed_send(PANE);
    assert_eq!(listed(&s), 1);
    assert!(s.suggestion_list(PANE).is_empty(), "only the next draft is in the box");
    assert!(!s.on_sent(PANE, "unrelated", Ok(DESIGN_REVIEW.into())));
    assert!(s.on_sent(PANE, &pending, Ok(DESIGN_REVIEW.into())));
    assert!(!s.on_sent(PANE, &pending, Ok(DESIGN_REVIEW.into())));
    let model = s.m.read();
    let inbox = &model.compose.suggested;
    assert!(inbox.settled.contains(&first));
    assert!(!inbox.placed.contains_key(&first));
    assert_eq!(inbox.in_box.get(DESIGN_REVIEW), Some(&next.id));
    assert_eq!(inbox.find(&next.id), Some(&next));
    assert_eq!(s.composer(PANE).text(), next.text);
}

#[test]
fn a_poll_during_delivery_cannot_leave_a_change_prompt_or_revive_the_draft() {
    let (mut s, mut feed) = chat();
    let id = feed.drafts[0].id.clone();
    s.insert_suggestion(PANE, &id);
    let pending = send(&mut s);
    feed.drafts[0].text = "New wording while Teams was sending.".into();
    s.receive_draft_feed(feed.clone());
    assert_eq!(listed(&s), 0);
    assert!(s.m.read().compose.suggested.changes.is_empty());
    assert!(s.m.read().compose.suggested.settled.is_empty(), "the feed still awaits confirmation");
    assert!(s.on_sent(PANE, &pending, Ok(DESIGN_REVIEW.into())));
    s.receive_draft_feed(feed);
    assert!(s.suggestion_list(PANE).is_empty());
    assert!(s.suggested_hint(PANE).is_none());
    let model = s.m.read();
    let inbox = &model.compose.suggested;
    assert!(inbox.changes.is_empty() && inbox.in_box.is_empty() && inbox.placed.is_empty());
}

#[test]
fn a_reconfigured_feed_cannot_receive_an_old_sends_outcome() {
    let (mut s, feed) = chat();
    let id = &feed.drafts[0].id;
    s.insert_suggestion(PANE, id);
    let pending = send(&mut s);
    s.m.write().compose.suggested.source = Some(Source { url: "https://larkspur.example/other".into(), token: String::new() });
    assert!(s.on_sent(PANE, &pending, Ok(DESIGN_REVIEW.into())));
    assert!(s.m.read().compose.suggested.find(id).is_some());
}

#[test]
fn recovery_requires_previous_placement_and_unique_current_text_in_the_same_context() {
    let (mut s, mut feed) = chat();
    let words = "Can we review the layout on Friday?";
    s.composer_mut(PANE).set_text(words);
    let unsent = s.composer(PANE).unsent();
    let original = feed.drafts[0].text.clone();
    feed.drafts[0].text = words.into();
    s.receive_draft_feed(feed.clone());
    let mut model = s.m.write();
    let inbox = &mut model.compose.suggested;
    assert!(inbox.submission(DESIGN_REVIEW, &unsent).is_none());
    inbox.placed.insert(feed.drafts[0].id.clone(), original);
    assert!(inbox.submission(DESIGN_REVIEW, &unsent).is_some());
    assert!(inbox.submission("48:notes", &unsent).is_none());
    let mut longer = unsent.clone();
    longer.text.push_str(" Another question.");
    assert!(inbox.submission(DESIGN_REVIEW, &longer).is_none());
    let mut duplicate = feed.drafts[0].clone();
    duplicate.id = "duplicate".into();
    feed.drafts.push(duplicate);
    inbox.feed = Some(feed.clone());
    assert!(inbox.submission(DESIGN_REVIEW, &unsent).is_none());
    feed.drafts.pop();
    feed.drafts[0].reply_to = Some("42".into());
    inbox.feed = Some(feed.clone());
    assert!(inbox.submission(DESIGN_REVIEW, &unsent).is_none());
    feed.drafts[0].reply_to = None;
    feed.drafts[0].attachments.push(DraftFile { name: "design.png".into(), url: "/files/1".into(), size: None });
    inbox.feed = Some(feed);
    assert!(inbox.submission(DESIGN_REVIEW, &unsent).is_none());
}
