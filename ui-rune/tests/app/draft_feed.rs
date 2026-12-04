use rune::{Key, Mods, Runtime};
use teams_model::suggested::Feed;
use teams_rune::testing::{DESIGN_REVIEW, element, fixtures, press, runtime, settle};
use teams_rune::{Pane, Teams};

fn feed() -> Feed {
    Feed::parse(include_str!("../fixtures/drafts/design-review.json")).unwrap_or_else(|error| panic!("draft fixture: {error}"))
}

fn composer() -> Runtime<Teams> {
    let mut teams = fixtures();
    teams.open(Pane::Main, DESIGN_REVIEW, None);
    teams.focus_composer(Pane::Main);
    let mut runtime = runtime(teams);
    settle(&mut runtime);
    runtime
}

#[test]
fn tab_inserts_a_suggestion_and_undo_restores_the_hint() {
    let mut rt = composer();
    let feed = feed();
    let words = feed.drafts[0].text.clone();
    rt.update(move |s, _| s.receive_draft_feed(feed));
    settle(&mut rt);
    assert!(
        element(&rt, "suggested-hint")
            .label
            .as_deref()
            .is_some_and(|label| label.contains("Press Tab"))
    );
    assert!(rt.state.composer(Pane::Main).text().is_empty());
    press(&mut rt, Key::Tab, Mods::default());
    assert_eq!(rt.state.composer(Pane::Main).text(), words);
    press(
        &mut rt,
        Key::Command('z'),
        Mods {
            cmd: true,
            ctrl: true,
            ..Mods::default()
        },
    );
    assert!(rt.state.composer(Pane::Main).text().is_empty());
    settle(&mut rt);
    element(&rt, "suggested-hint");
}

#[test]
fn an_inserted_draft_tracks_feed_updates_and_withdrawal() {
    let mut rt = composer();
    rt.update(|s, _| {
        let mut feed = feed();
        let id = feed.drafts[0].id.clone();
        s.receive_draft_feed(feed.clone());
        s.insert_suggestion(Pane::Main, &id);
        feed.drafts[0].text = "Friday is confirmed.".into();
        s.receive_draft_feed(feed.clone());
        assert_eq!(s.composer(Pane::Main).text(), "Friday is confirmed.");
        feed.drafts.clear();
        s.receive_draft_feed(feed);
        assert!(s.composer(Pane::Main).text().is_empty());
    });
}

#[test]
fn a_missing_reply_target_leaves_the_draft_on_its_card_until_a_second_insert() {
    let mut rt = composer();
    let mut feed = feed();
    feed.drafts[0].reply_to = Some("1".into());
    let id = feed.drafts[0].id.clone();
    let words = feed.drafts[0].text.clone();
    rt.update(move |s, _| s.receive_draft_feed(feed));
    rt.update(|s, _| s.insert_suggestion(Pane::Main, &id));
    settle(&mut rt);
    assert!(rt.state.composer(Pane::Main).text().is_empty());
    assert!(rt.find("suggested-drafts").is_some());
    rt.update(|s, _| s.insert_suggestion(Pane::Main, &id));
    settle(&mut rt);
    assert_eq!(rt.state.composer(Pane::Main).text(), words);
    assert!(matches!(rt.state.composer(Pane::Main).context, teams_rune::composer::Context::New));
}

#[test]
fn an_inserted_reply_draft_keeps_its_quote_when_reopened() {
    let mut rt = composer();
    let mut feed = feed();
    let target = rt.state.m.read().panes[Pane::Main.ix()].conv.as_ref()
        .and_then(|chat| chat.messages().iter().find(|message| !message.from_me))
        .expect("a message to answer").id.clone();
    feed.drafts[0].reply_to = Some(target.clone());
    let id = feed.drafts[0].id.clone();
    let words = feed.drafts[0].text.clone();
    rt.update(move |s, _| {
        s.receive_draft_feed(feed);
        s.insert_suggestion(Pane::Main, &id);
        s.open(Pane::Main, "48:notes", None);
        s.open(Pane::Main, DESIGN_REVIEW, None);
    });
    settle(&mut rt);
    assert_eq!(rt.state.composer(Pane::Main).text(), words);
    assert!(matches!(&rt.state.composer(Pane::Main).context, teams_rune::composer::Context::Reply(reply) if reply.id == target));
}

#[test]
fn stashing_restores_words_in_another_chat() {
    let mut rt = composer();
    rt.update(|s, _| s.composer_mut(Pane::Main).set_text("Design notes for Monday."));
    press(
        &mut rt,
        Key::Command('s'),
        Mods {
            cmd: true,
            ctrl: true,
            ..Mods::default()
        },
    );
    assert!(rt.state.composer(Pane::Main).text().is_empty());
    assert_eq!(rt.state.m.read().compose.message_stash.entries.len(), 1);
    rt.update(|s, _| {
        s.open(Pane::Main, "48:notes", None);
        s.focus_composer(Pane::Main);
    });
    press(
        &mut rt,
        Key::Command('s'),
        Mods {
            cmd: true,
            ctrl: true,
            ..Mods::default()
        },
    );
    assert_eq!(rt.state.composer(Pane::Main).text(), "Design notes for Monday.");
    assert!(rt.state.m.read().compose.message_stash.entries.is_empty());
}
