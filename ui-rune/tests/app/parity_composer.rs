//! The composer, the suggested drafts, the forward dialog and the toasts
//! held against the GPUI app's (`src/ui/app/suggested.rs`, `stash.rs`,
//! `suggested_edit.rs`, `suggested_note.rs`, `forward.rs`, `shell.rs`'s
//! `render_toast`): what each shows and hides, state by state.

use rune::Runtime;
use teams_model::suggested::Feed;
use teams_rune::testing::{DESIGN_REVIEW, element, fixtures, runtime, settle, tap};
use teams_rune::{Pane, Teams};

fn feed() -> Feed {
    Feed::parse(include_str!("../fixtures/drafts/design-review.json")).unwrap_or_else(|error| panic!("draft fixture: {error}"))
}

/// Three drafts for the design review: two answering messages, one
/// answering nothing and bringing a file.
fn three() -> Feed {
    let feed = serde_json::json!({"version": 1, "source": "Design Assistant", "drafts": [
        {"id": "to-mira", "conversation": DESIGN_REVIEW, "title": "Title of to-mira", "text": "Words for Mira.", "reply_to": "1793184840028"},
        {"id": "to-lena", "conversation": DESIGN_REVIEW, "title": "Title of to-lena", "text": "Words for Lena.", "reply_to": "1793184540026"},
        {"id": "to-all", "conversation": DESIGN_REVIEW, "title": "Title of to-all", "text": "Words for everyone.",
            "attachments": [{"name": "comparison.pdf", "url": "files/comparison.pdf"}]},
    ]});
    Feed::parse(&feed.to_string()).unwrap_or_else(|error| panic!("draft fixture: {error}"))
}

fn chat() -> Runtime<Teams> {
    let mut teams = fixtures();
    teams.open(Pane::Main, DESIGN_REVIEW, None);
    teams.focus_composer(Pane::Main);
    let mut rt = runtime(teams);
    settle(&mut rt);
    rt
}

fn streamer(rt: &mut Runtime<Teams>) {
    rt.update(|s, _| s.m.write().prefs.streamer_mode = true);
    settle(rt);
}

/// Every text, label and tooltip drawn (a field's own text aside).
fn drawn(rt: &Runtime<Teams>) -> String {
    rt.elements()
        .into_iter()
        .flat_map(|e| {
            let text = (e.role != "textbox").then(|| e.text.clone()).flatten();
            [text, e.label.clone(), e.help.clone()].into_iter().flatten()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

// C10: streamer mode shows none of a draft's or a stashed message's words.

#[test]
fn streamer_mode_hides_a_single_drafts_words_and_offers_no_hint() {
    let mut rt = chat();
    rt.update(|s, _| s.receive_draft_feed(feed()));
    settle(&mut rt);
    assert!(rt.find("suggested-hint").is_some(), "the hint outside streamer mode");
    streamer(&mut rt);
    assert!(rt.find("suggested-hint").is_none(), "no hint while the screen is shown");
    let all = drawn(&rt);
    assert!(all.contains("Suggested message"), "{all}");
    for words in ["Share next steps", "updated comparison", "Thursday afternoon"] {
        assert!(!all.contains(words), "{words:?} is drawn in streamer mode");
    }
    // The sidebar's Drafts row says nothing of it either.
    assert!(rt.state.m.read().sidebar.rows.iter().any(|row| matches!(row, teams_model::SideRow::Draft(draft) if draft.line == "Suggested message")));
    // Tab puts nothing in the box: there is no hint to take.
    teams_rune::testing::press(&mut rt, rune::Key::Tab, rune::Mods::default());
    assert!(rt.state.composer(Pane::Main).text().is_empty());
}

#[test]
fn streamer_mode_hides_the_words_of_several_drafts_and_their_preview() {
    let mut rt = chat();
    rt.update(|s, _| s.receive_draft_feed(three()));
    streamer(&mut rt);
    let all = drawn(&rt);
    assert!(element(&rt, "suggested-hidden").text.as_deref() == Some("Hidden while the screen is being shown."));
    for words in ["Title of to-", "Words for", "comparison.pdf", "Lena Hoffmann", "Mira Okafor"] {
        assert!(!all.contains(words), "{words:?} is drawn in streamer mode:\n{all}");
    }
}

#[test]
fn streamer_mode_hides_stashed_words() {
    let mut rt = chat();
    rt.update(|s, _| {
        s.composer_mut(Pane::Main).set_text("Budget numbers for Monday.");
        s.stash_shortcut(Pane::Main);
    });
    settle(&mut rt);
    tap(&mut rt, "pane-main-stash-tab");
    settle(&mut rt);
    assert!(drawn(&rt).contains("Budget numbers for Monday."));
    streamer(&mut rt);
    let all = drawn(&rt);
    assert!(all.contains("Stashed message") && !all.contains("Budget numbers"), "{all}");
}

// T22: a suggested edit's words in streamer mode, and its tips.

fn with_edit() -> Runtime<Teams> {
    let mut rt = chat();
    rt.update(|s, _| {
        let mut feed = feed();
        feed.drafts.clear();
        feed.edits.push(teams_model::suggested::SuggestedEdit {
            id: "clarify".into(),
            conversation: DESIGN_REVIEW.into(),
            message: "1793184720027".into(),
            thread: None,
            text: "I’ll share the **mobile** layouts on Thursday.".into(),
            reason: Some("Clarify what will be ready".into()),
            title: None,
        });
        s.receive_draft_feed(feed);
    });
    settle(&mut rt);
    rt
}

#[test]
fn a_suggested_edit_says_what_its_buttons_do_and_shows_plain_words() {
    let rt = with_edit();
    let apply = element(&rt, "apply-edit");
    assert_eq!(apply.label.as_deref(), Some("Apply the suggested edit to your message"));
    assert_eq!(apply.help.as_deref(), Some("Change your message to this now. Everyone in the chat sees the change."));
    let dismiss = element(&rt, "dismiss-edit");
    assert_eq!(dismiss.label.as_deref(), Some("Dismiss the suggested edit for good"));
    assert_eq!(dismiss.help.as_deref(), Some("Dismiss this suggestion for good. Your message stays as it is."));
    // As it will read, not as it is typed.
    assert_eq!(element(&rt, "suggested-edit-words").text.as_deref(), Some("I’ll share the mobile layouts on Thursday."));
}

#[test]
fn streamer_mode_hides_a_suggested_edits_words() {
    let mut rt = with_edit();
    streamer(&mut rt);
    assert!(rt.find("suggested-edit-words").is_none());
    assert_eq!(element(&rt, "suggested-edit-hidden").text.as_deref(), Some("Hidden while the screen is being shown."));
    assert!(!drawn(&rt).contains("mobile layouts"));
    assert!(rt.state.m.read().sidebar.rows.iter().any(|row| matches!(row, teams_model::SideRow::Draft(draft) if draft.line == "Suggested edit")));
}

// C8, C22: Insert's tip and waiting state, the cross's tip.

#[test]
fn insert_and_dismiss_say_what_they_do() {
    let mut rt = chat();
    rt.update(|s, _| s.receive_draft_feed(feed()));
    settle(&mut rt);
    let insert = element(&rt, "suggestion-insert-design-review-next-steps");
    assert_eq!(insert.help.as_deref(), Some("Put this draft in your message to read and edit. Nothing is sent until you send it."));
    assert_eq!(insert.label.as_deref(), Some("Insert the suggested draft into your message: Share next steps for the design review"));
    let dismiss = element(&rt, "suggestion-dismiss-design-review-next-steps");
    assert_eq!(dismiss.help.as_deref(), Some("Dismiss this draft for good: Design Assistant is told, and takes it off its list"));
    assert_eq!(dismiss.label.as_deref(), Some("Dismiss the suggested draft for good: Share next steps for the design review"));
}

#[test]
fn insert_says_what_it_waits_on_and_does_nothing_meanwhile() {
    let mut rt = chat();
    rt.update(|s, _| {
        s.receive_draft_feed(feed());
        s.composer_mut(Pane::Main).fetching_suggestion = Some("design-review-next-steps".into());
    });
    settle(&mut rt);
    assert!(drawn(&rt).contains("Getting its files…"), "{}", drawn(&rt));
    tap(&mut rt, "suggestion-insert-design-review-next-steps");
    settle(&mut rt);
    assert!(rt.state.composer(Pane::Main).text().is_empty());
    rt.update(|s, _| s.composer_mut(Pane::Main).fetching_suggestion = None);
    settle(&mut rt);
    assert!(!drawn(&rt).contains("Getting its files…"));
    tap(&mut rt, "suggestion-insert-design-review-next-steps");
    settle(&mut rt);
    assert!(!rt.state.composer(Pane::Main).text().is_empty());
}
