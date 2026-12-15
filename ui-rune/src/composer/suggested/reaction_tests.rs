use rune::{Key, Mods};
use teams_model::suggested::{Feed, Reaction};

use crate::Pane;
use crate::testing::{DESIGN_REVIEW, INCIDENT_POST, INCIDENTS, channel, element, fixtures, press, runtime_sized, settle, tap};

const FEED: &str = include_str!("../../../tests/fixtures/drafts/reaction.json");
const APPROVE: &str = "approve-reaction-pane-main-design-review-like";
const DISMISS: &str = "dismiss-reaction-pane-main-design-review-like";

#[test]
fn the_sidebar_adds_the_proposed_face_only_when_missing() {
    let mut feed = Feed::parse(FEED).unwrap();
    let item = &mut feed.reactions[0];
    for (reaction, title, expected) in [
        (Reaction::Like, "  👍  Clara:\nSpacing update", "👍 Clara: Spacing update"),
        (Reaction::Like, "React 👍 to Clara", "React 👍 to Clara"),
        (Reaction::Heart, "❤ Layout", "❤ Layout"),
        (Reaction::Heart, "❤️ Layout", "❤️ Layout"),
        (Reaction::Laugh, "😂 Great", "😂 Great"),
        (Reaction::Laugh, "😆 Great", "😆 Great"),
        (Reaction::Sad, "An update", "😢 An update"),
        (Reaction::Surprised, "🎉 Done", "😮 🎉 Done"),
    ] {
        item.reaction = reaction;
        item.title = Some(title.to_owned());
        assert_eq!(super::reactions::sidebar_line(item), expected);
    }
    item.reaction = Reaction::Angry;
    item.title = None;
    item.reason = Some("😠 Delayed".into());
    assert_eq!(super::reactions::sidebar_line(item), "😠 Delayed");
    item.reason = None;
    assert_eq!(super::reactions::sidebar_line(item), "😠 Suggested reaction");
}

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
    assert!(button.help.as_deref().is_some_and(|h| h.contains("Acknowledge the spacing update")));
    assert!(!rt.elements().iter().any(|e| e.text.as_deref() == Some("Acknowledge the spacing update")));
    assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some("👍 Clara: Spacing update")));
    assert!(rt.find(&format!("draft-{DESIGN_REVIEW}")).is_some());
    tap(&mut rt, APPROVE);
    assert!(rt.state.notice_text().is_some_and(|t| t.contains("live app")));
    assert!(rt.state.message_in(Pane::Main, "1793185380031").unwrap().reactions.is_empty());
    rt.update(|s, _| s.m.write().prefs.streamer_mode = true);
    settle(&mut rt);
    for e in rt.elements() {
        for words in [e.text, e.help, e.label, e.description, e.accessible_name].into_iter().flatten() {
            assert!(!words.contains("Acknowledge the spacing") && !words.contains("Clara: Spacing update"), "{words}");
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
fn narrow_messages_keep_the_ghost_beside_real_reactions_and_both_actions_together() {
    let mut s = fixtures();
    s.open(Pane::Main, DESIGN_REVIEW, None);
    s.set_local_reaction(Pane::Main, "1793185380031", "heart", true);
    s.receive_draft_feed(Feed::parse(FEED).unwrap());
    let mut rt = runtime_sized(s, (560.0, 480.0));
    settle(&mut rt);
    let heart = element(&rt, "rx-1793185380031-heart");
    let ghost = element(&rt, "suggested-reaction-pane-main-design-review-like");
    let approve = element(&rt, APPROVE);
    let dismiss = element(&rt, DISMISS);
    assert!(ghost.path.contains("/reaction-line-pane-main-1793185380031/"));
    assert_eq!(heart.rect[1], ghost.rect[1]);
    assert_eq!(heart.rect[3], ghost.rect[3]);
    assert!(heart.rect[0] + heart.rect[2] < ghost.rect[0]);
    assert!(ghost.rect[2] <= 56.0 && ghost.rect == ghost.visible);
    assert!(approve.rect[0] + approve.rect[2] <= dismiss.rect[0]);
    assert_eq!(approve.rect[1], dismiss.rect[1]);
    assert_eq!(approve.visible, approve.rect);
    assert_eq!(dismiss.visible, dismiss.rect);
    let (x, y) = rt.find(APPROVE).unwrap();
    rt.pointer_move(x, y);
    rt.frame(1.0 / 60.0);
    rt.frame(rt.help_delay + 0.1);
    let (help, rect) = rt.help_tooltip().unwrap();
    assert!(help.contains("Acknowledge the spacing update"));
    assert!(rect[0] + rect[2] <= heart.rect[0] || rect[0] >= ghost.rect[0] + ghost.rect[2]);
    assert!(rect[1] + rect[3] <= element(&rt, "composer").rect[1]);
    assert!(rect[0] >= 0.0 && rect[0] + rect[2] <= 560.0);
}

#[test]
fn the_first_ghost_uses_the_reserved_space_and_overflow_wraps_whole_pills() {
    let mut s = fixtures();
    s.open(Pane::Main, DESIGN_REVIEW, None);
    // Exercise a 280 pt transcript even when the sidebar floats over it.
    let mut rt = runtime_sized(s, (280.0, 680.0));
    settle(&mut rt);
    assert_eq!(element(&rt, "transcript").rect[2], 280.0);
    let top = element(&rt, "m-1793185380031").rect[1];
    let mut feed = Feed::parse(FEED).unwrap();
    rt.update(|s, _| s.receive_draft_feed(feed.clone()));
    settle(&mut rt);
    assert_eq!(element(&rt, "m-1793185380031").rect[1], top);
    for reaction in [Reaction::Heart, Reaction::Laugh, Reaction::Sad] {
        let mut item = feed.reactions[0].clone();
        item.id = reaction.key().into();
        item.reaction = reaction;
        item.reason = None;
        feed.reactions.push(item);
    }
    rt.update(|s, _| s.receive_draft_feed(feed));
    settle(&mut rt);
    let first = element(&rt, APPROVE);
    let last = element(&rt, "approve-reaction-pane-main-sad");
    assert!(last.rect[1] >= first.rect[1] + first.rect[3]);
    assert_eq!(last.help.as_deref(), Some("Approve reaction"));
    for id in ["design-review-like", "heart", "laugh", "sad"] {
        let pill = element(&rt, &format!("suggested-reaction-pane-main-{id}"));
        assert_eq!(pill.visible, pill.rect);
        assert!(pill.rect[0] + pill.rect[2] <= 280.0);
    }
}

#[test]
fn tab_reaches_both_actions_and_enter_on_a_ghost_never_sends_composer_text() {
    let mut s = fixtures();
    s.open(Pane::Main, DESIGN_REVIEW, None);
    s.composer_mut(Pane::Main).set_text("Still writing");
    s.receive_draft_feed(Feed::parse(FEED).unwrap());
    let mut rt = runtime_sized(s, (560.0, 680.0));
    settle(&mut rt);
    rt.update(|_, tx| tx.focus_next_in("m-1793185380031", true));
    settle(&mut rt);
    press(&mut rt, Key::Tab, Mods::default());
    assert!(element(&rt, APPROVE).focused);
    press(&mut rt, Key::Tab, Mods::default());
    assert!(element(&rt, DISMISS).focused);
    press(&mut rt, Key::Enter, Mods::default());
    assert!(rt.state.notice_text().is_some_and(|t| t.contains("live app")));
    assert_eq!(rt.state.composer(Pane::Main).text(), "Still writing");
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
