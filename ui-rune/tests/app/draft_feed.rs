use rune::{Key, Mods, Runtime};
use teams_model::suggested::Feed;
use teams_rune::testing::{DESIGN_REVIEW, element, fixtures, press, runtime, settle, tap};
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
fn incoming_drafts_show_at_the_top_without_moving_a_reader_further_down() {
    for offset in [0.0, 460.0] {
        let mut rt = runtime(teams_rune::testing::sidebar_of(60));
        settle(&mut rt);
        rt.update(move |_, tx| tx.scroll_to_y("sidebar", offset));
        settle(&mut rt);
        let top = element(&rt, "sidebar").rect[1];
        let chat = format!("c-{}", teams_rune::testing::chat_id(11));
        let before = (offset > 0.0).then(|| element(&rt, &chat).rect[1]);
        rt.update(|s, _| s.receive_draft_feed(feed()));
        settle(&mut rt);
        let after = element(&rt, "sidebar-rows").rect[1];
        if let Some(y) = before {
            assert_eq!(element(&rt, &chat).rect[1], y, "keep the same chat under the reader");
        } else {
            assert_eq!(after, top, "the new section should be visible");
            assert!(element(&rt, &format!("draft-{DESIGN_REVIEW}")).rect[1] >= top);
        }
    }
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
        super::PRIMARY,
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
        super::PRIMARY,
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
        super::PRIMARY,
    );
    assert_eq!(rt.state.composer(Pane::Main).text(), "Design notes for Monday.");
    assert!(rt.state.m.read().compose.message_stash.entries.is_empty());
}

#[test]
fn the_stash_opens_on_the_composer_and_restores_the_highlighted_row() {
    let mut rt = composer();
    for words in ["First draft", "Second draft"] {
        rt.update(move |s, _| {
            s.composer_mut(Pane::Main).set_text(words);
            s.stash_shortcut(Pane::Main);
        });
    }
    settle(&mut rt);
    tap(&mut rt, "pane-main-stash-tab");
    settle(&mut rt);
    let menu = element(&rt, "stash-menu").rect;
    let box_ = element(&rt, "composer-box").rect;
    assert!((menu[1] + menu[3] - box_[1] - 1.0).abs() < 1.0);
    let expected = rt.state.m.read().compose.message_stash.entries.entries()[1].text.clone();
    press(&mut rt, Key::Down, Mods::default());
    press(&mut rt, Key::Enter, Mods::default());
    assert_eq!(rt.state.composer(Pane::Main).text(), expected);
    assert_eq!(rt.state.m.read().compose.message_stash.entries.len(), 1);
    settle(&mut rt);
    assert!(rt.find("stash-menu").is_none());
}

/// Three drafts for the design review: one answering Sloane's later message,
/// one answering Clara's earlier one, one answering nothing.
fn three() -> Feed {
    let draft = |id: &str, reply_to: Option<&str>, text: &str| {
        let mut draft = serde_json::json!({"id": id, "conversation": DESIGN_REVIEW, "title": format!("Title of {id}"), "text": text});
        if let Some(reply_to) = reply_to {
            draft["reply_to"] = reply_to.into();
        }
        draft
    };
    let feed = serde_json::json!({"version": 1, "source": "Design Assistant", "drafts": [
        draft("to-mira", Some("1793184840028"), "Words for Sloane."),
        draft("to-lena", Some("1793184540026"), "Words for Clara."),
        draft("to-all", None, "Words for everyone."),
    ]});
    Feed::parse(&feed.to_string()).unwrap_or_else(|error| panic!("draft fixture: {error}"))
}

fn box_text(rt: &Runtime<Teams>) -> String {
    rt.state.composer(Pane::Main).edit.text.clone()
}

#[test]
fn several_drafts_are_listed_in_the_order_of_the_messages_they_answer_and_swap_in_the_box() {
    let mut rt = composer();
    rt.update(|s, _| s.receive_draft_feed(three()));
    settle(&mut rt);
    // Oldest answered message first, then the later one, then the draft
    // that answers nothing; each says whose message it answers.
    let top = |id: &str| element(&rt, &format!("suggestion-{id}")).rect[1];
    assert!(top("to-lena") < top("to-mira") && top("to-mira") < top("to-all"), "in reply order");
    let answers = |id: &str| element(&rt, &format!("suggestion-answers-{id}")).text.unwrap_or_default();
    assert!(answers("to-lena").starts_with("Answers Clara Whitmore, ") && answers("to-lena").ends_with("Matches the reference build."), "{}", answers("to-lena"));
    assert!(answers("to-mira").starts_with("Answers Sloane Avery, "), "{}", answers("to-mira"));
    assert_eq!(answers("to-all"), "A new message");
    // The first is shown whole until another is pressed.
    let shown = |rt: &Runtime<Teams>| {
        let preview = element(rt, "suggested-preview");
        rt.elements().into_iter().filter(|e| e.path.starts_with(&format!("{}/", preview.path))).filter_map(|e| e.text).collect::<Vec<_>>().join(" ")
    };
    assert_eq!(shown(&rt), "Words for Clara.");
    tap(&mut rt, "suggestion-to-mira");
    settle(&mut rt);
    assert_eq!(shown(&rt), "Words for Sloane.");
    // Pressed again, it folds.
    tap(&mut rt, "suggestion-to-mira");
    settle(&mut rt);
    assert!(rt.find("suggested-preview").is_none());

    // Insert puts one in the box, as the reply it is; it stays listed, as
    // the one in the box.
    tap(&mut rt, "suggestion-insert-to-lena");
    settle(&mut rt);
    assert_eq!(box_text(&rt), "Words for Clara.");
    assert!(matches!(&rt.state.composer(Pane::Main).context, teams_rune::composer::Context::Reply(reply) if reply.id == "1793184540026"));
    assert!(rt.find("suggestion-in-box-to-lena").is_some() && rt.find("suggestion-insert-to-lena").is_none());
    // Another's Insert swaps it: its words and its reply in the first's place.
    tap(&mut rt, "suggestion-insert-to-mira");
    settle(&mut rt);
    assert_eq!(box_text(&rt), "Words for Sloane.");
    assert!(matches!(&rt.state.composer(Pane::Main).context, teams_rune::composer::Context::Reply(reply) if reply.id == "1793184840028"));
    assert!(rt.find("suggestion-insert-to-lena").is_some(), "the first waits again");
    // One that answers nothing takes the reply off with the words.
    tap(&mut rt, "suggestion-insert-to-all");
    settle(&mut rt);
    assert_eq!(box_text(&rt), "Words for everyone.");
    assert_eq!(rt.state.composer(Pane::Main).context, teams_rune::composer::Context::New);
    // Words typed are kept: the next draft goes after them.
    rt.update(|s, _| {
        s.composer_mut(Pane::Main).edit.replace_text("Words for everyone, and mine.");
        s.focus_composer(Pane::Main);
    });
    tap(&mut rt, "suggestion-insert-to-lena");
    settle(&mut rt);
    assert_eq!(box_text(&rt), "Words for everyone, and mine.\n\nWords for Clara.");
}

/// A feed with one draft for the design review that comes with five
/// pictures, its words the shape of the one Augie's app went down on
/// (2026-12-11): paragraphs, two links and a list.
fn with_pictures() -> Feed {
    Feed::parse(include_str!("../fixtures/drafts/five-pictures.json")).unwrap_or_else(|error| panic!("draft fixture: {error}"))
}

fn five_pictures() -> Vec<Vec<u8>> {
    (0..5).map(|n| teams_rune::fixture_art::landscape(&format!("fx-shot-{n}"), 60, 30)).collect()
}

/// The design review open in a window of `size`, its box focused, sends
/// taken as the live copy's.
fn composer_sized(size: (f32, f32)) -> Runtime<Teams> {
    let mut teams = fixtures();
    teams.svc.offline_mode = teams_core::api::Mode::Live;
    teams.m.write().me = teams_rune::testing::fixture_me();
    teams.open(Pane::Main, DESIGN_REVIEW, None);
    teams.focus_composer(Pane::Main);
    let mut rt = teams_rune::testing::runtime_sized(teams, size);
    settle(&mut rt);
    rt
}

/// The box's own viewport (its text scrolls inside it).
fn box_viewport(rt: &Runtime<Teams>) -> [f32; 4] {
    rt.elements().into_iter().find(|e| e.key.as_deref() == Some("scroll") && e.path.contains("composer")).map(|e| e.rect).unwrap_or_else(|| panic!("no box"))
}

#[test]
fn a_draft_with_five_pictures_goes_in_with_them_and_the_box_stays_in_view_at_any_size() {
    // Augie's crash of 2026-12-11: the five pictures' banner stood taller
    // than a short or narrow pane had room for and pushed the box out
    // under its foot, and rune went down drawing a text field wholly
    // outside its clip ("byte range starts at 788 but ends at 0"), taking
    // the app with it. At every size here that happened before the
    // banners gave way to the box.
    for size in [(1100.0, 760.0), (1100.0, 330.0), (900.0, 372.0), (700.0, 390.0), (640.0, 440.0), (560.0, 516.0), (560.0, 300.0)] {
        let mut rt = composer_sized(size);
        rt.update(|s, _| s.receive_draft_feed(with_pictures()));
        settle(&mut rt);
        rt.update(|s, _| s.insert_suggestion_with_files(Pane::Main, "d-pics", five_pictures()));
        settle(&mut rt);
        for _ in 0..6 {
            rt.frame(1.0 / 60.0);
        }
        let words = box_text(&rt);
        assert!(words.ends_with("[image 1]\n[image 2]\n[image 3]\n[image 4]\n[image 5]"), "{size:?}: {words}");
        assert_eq!(rt.state.composer(Pane::Main).staged.images.len(), 5, "{size:?}");
        // The box is inside the pane, whatever the banners over it need.
        let (pane, viewport) = (element(&rt, "pane-main").rect, box_viewport(&rt));
        assert!(viewport[1] >= pane[1] && viewport[1] + viewport[3] <= pane[1] + pane[3] + 0.5, "{size:?}: the box {viewport:?} in its pane {pane:?}");
        // Enter sends it: the box empties, and the window draws on.
        press(&mut rt, Key::Enter, Mods::default());
        settle(&mut rt);
        for _ in 0..12 {
            rt.frame(1.0 / 60.0);
        }
        assert_eq!(box_text(&rt), "", "{size:?}");
        assert!(rt.state.composer(Pane::Main).sending.is_some(), "{size:?}");
    }
}

/// [`with_pictures`]'s draft as the feed had it before its files were
/// attached: the same words, no files.
fn without_pictures() -> Feed {
    let mut feed = with_pictures();
    feed.drafts[0].attachments.clear();
    feed
}

const TOKENS: &str = "[image 1]\n[image 2]\n[image 3]\n[image 4]\n[image 5]";

#[test]
fn a_draft_given_its_pictures_after_it_went_in_gets_them_in_its_box() {
    // Augie, 2026-12-11: "seems like the images aren't attached that I
    // asked for". The feed gave the draft its five pictures a minute
    // after it had gone into his box, and the box kept none.
    let mut rt = composer_sized((1100.0, 760.0));
    rt.update(|s, _| s.receive_draft_feed(without_pictures()));
    settle(&mut rt);
    rt.update(|s, _| s.insert_suggestion(Pane::Main, "d-pics"));
    settle(&mut rt);
    let words = box_text(&rt);
    assert!(!words.contains("[image") && rt.state.composer(Pane::Main).staged.images.is_empty());
    assert!(rt.state.suggestion_files_owed(Pane::Main).is_none(), "nothing is owed a draft with no files");
    // The feed's next list has them: the box is owed them, and they go in
    // after its words, as Insert would have set them.
    rt.update(|s, _| s.receive_draft_feed(with_pictures()));
    settle(&mut rt);
    assert_eq!(rt.state.suggestion_files_owed(Pane::Main).map(|draft| draft.attachments.len()), Some(5));
    rt.update(|s, _| s.give_suggestion_files(Pane::Main, five_pictures()));
    settle(&mut rt);
    assert_eq!(box_text(&rt), format!("{words}\n{TOKENS}"));
    assert_eq!(rt.state.composer(Pane::Main).staged.images.len(), 5);
    assert!(rt.state.suggestion_files_owed(Pane::Main).is_none(), "and the box is in step");
    assert!(rt.find("suggested-change").is_none(), "nothing to ask: nothing of the reader's was in the way");
}

#[test]
fn a_draft_left_in_its_box_over_a_restart_gets_its_pictures_back_behind_their_tokens() {
    let mut rt = composer_sized((1100.0, 760.0));
    rt.update(|s, _| s.receive_draft_feed(with_pictures()));
    settle(&mut rt);
    rt.update(|s, _| s.insert_suggestion_with_files(Pane::Main, "d-pics", five_pictures()));
    settle(&mut rt);
    let words = box_text(&rt);
    assert!(rt.state.suggestion_files_owed(Pane::Main).is_none());
    // Started again: the words and whose they are come back from disk,
    // the pictures do not (a send then posted "[image 1]" as words).
    rt.update(|s, _| s.forget_staged_as_a_restart_does(Pane::Main));
    settle(&mut rt);
    assert!(rt.state.composer(Pane::Main).staged.images.is_empty());
    assert_eq!(rt.state.suggestion_files_owed(Pane::Main).map(|draft| draft.id), Some("d-pics".to_owned()));
    rt.update(|s, _| s.give_suggestion_files(Pane::Main, five_pictures()));
    settle(&mut rt);
    assert_eq!(box_text(&rt), words, "the words are left as they were");
    assert_eq!(rt.state.composer(Pane::Main).staged.images.len(), 5, "a picture behind each token");
    assert!(rt.state.suggestion_files_owed(Pane::Main).is_none());
}

#[test]
fn a_restored_drafts_pictures_come_into_a_narrow_window_of_any_height_and_it_draws_on() {
    // Augie's second crash of 2026-12-11, eleven seconds into a start: the
    // box came back from disk with its draft's words, the feed's first
    // answer staged the five pictures, and at some heights of a narrow
    // window the part of the field then on screen held no paragraph of
    // its text. rune at fac59e4 sliced the text by the paragraphs shown
    // for its spelling pass, from past the end to 0 ("byte range starts
    // at 788 but ends at 0", field.rs:206), and the panic took the app
    // down. Upstream guards the slice since 73e878f (#3573); here it went
    // down at 640 by 547 and 640 by 550.
    for height in 520..=580 {
        let size = (640.0, height as f32);
        let mut rt = composer_sized(size);
        rt.update(|s, _| s.receive_draft_feed(with_pictures()));
        settle(&mut rt);
        rt.update(|s, _| s.insert_suggestion_with_files(Pane::Main, "d-pics", shots()));
        settle(&mut rt);
        rt.update(|s, _| s.forget_staged_as_a_restart_does(Pane::Main));
        settle(&mut rt);
        press(&mut rt, Key::End, Mods { ctrl: true, cmd: true, ..Mods::default() });
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
        rt.update(|s, _| s.give_suggestion_files(Pane::Main, shots()));
        for _ in 0..60 {
            rt.frame(1.0 / 60.0);
        }
        assert_eq!(rt.state.composer(Pane::Main).staged.images.len(), 5, "{size:?}");
    }
}

/// Five pictures the shape of a screenshot.
fn shots() -> Vec<Vec<u8>> {
    (0..5).map(|n| teams_rune::fixture_art::landscape(&format!("fx-wide-shot-{n}"), 256, 160)).collect()
}

#[test]
fn a_drafts_changed_files_replace_the_ones_in_an_untouched_box_and_ask_over_an_edited_one() {
    // The feed swaps the draft's five pictures for two others.
    let fewer = || {
        let mut feed = with_pictures();
        feed.drafts[0].attachments.truncate(2);
        for file in &mut feed.drafts[0].attachments {
            file.url.push_str("-v2");
        }
        feed
    };
    let two = || five_pictures().into_iter().take(2).collect::<Vec<_>>();
    // Untouched: the draft goes in afresh with the new ones.
    let mut rt = composer_sized((1100.0, 760.0));
    rt.update(|s, _| s.receive_draft_feed(with_pictures()));
    rt.update(|s, _| s.insert_suggestion_with_files(Pane::Main, "d-pics", five_pictures()));
    settle(&mut rt);
    rt.update(move |s, _| s.receive_draft_feed(fewer()));
    settle(&mut rt);
    assert!(rt.state.suggestion_files_owed(Pane::Main).is_some());
    rt.update(move |s, _| s.give_suggestion_files(Pane::Main, two()));
    settle(&mut rt);
    assert!(box_text(&rt).ends_with("as well.\n[image 1]\n[image 2]"), "{}", box_text(&rt));
    assert_eq!(rt.state.composer(Pane::Main).staged.images.len(), 2);
    assert!(rt.find("suggested-change").is_none());
    // Edited by hand: nothing is taken or added, and the line over the
    // box says the draft was updated.
    let mut rt = composer_sized((1100.0, 760.0));
    rt.update(|s, _| s.receive_draft_feed(with_pictures()));
    rt.update(|s, _| s.insert_suggestion_with_files(Pane::Main, "d-pics", five_pictures()));
    settle(&mut rt);
    press(&mut rt, Key::Text("!".to_owned()), Mods::default());
    let edited = box_text(&rt);
    rt.update(move |s, _| s.receive_draft_feed(fewer()));
    settle(&mut rt);
    rt.update(move |s, _| s.give_suggestion_files(Pane::Main, two()));
    settle(&mut rt);
    assert_eq!(box_text(&rt), edited);
    assert_eq!(rt.state.composer(Pane::Main).staged.images.len(), 5);
    assert!(rt.find("suggested-change").is_some(), "the reader is asked");
    assert!(rt.state.suggestion_files_owed(Pane::Main).is_none(), "and nothing is fetched again meanwhile");
}

#[test]
fn new_chat_previews_show_faces_and_keep_addresses_in_private_tooltips() {
    let (_, load) = teams_rune::testing::scenes().iter().find(|(name, _)| *name == "suggested-new-chat").unwrap();
    let mut state = fixtures();
    load(&mut state);
    let mut rt = runtime(state);
    settle(&mut rt);
    let rows = rt.elements();
    assert!(rows.iter().any(|e| e.label.as_deref() == Some("Draft for Nora Ellison")));
    assert!(rows.iter().any(|e| e.text.as_deref() == Some("Nora Ellison")
        && e.help.as_deref() == Some("Nora Ellison\nnora@larkspur.example")));
    assert!(rows.iter().any(|e| e.label.as_deref() == Some("Draft for Review")));
    assert_eq!(rows.iter().filter(|e| e.key.as_deref() == Some("draft-face")).count(), 2);
    rt.update(|s, _| s.m.write().prefs.streamer_mode = true);
    settle(&mut rt);
    assert!(rt.elements().iter().flat_map(|e| [&e.text, &e.label, &e.help, &e.accessible_name, &e.description]).flatten()
        .all(|s| !s.contains("@larkspur.example") && !s.contains("Nora Ellison") && !s.contains("Draft for Review")));
}

#[test]
fn address_only_drafts_label_the_recipients_and_mask_them_in_streamer_mode() {
    let mut rt = composer();
    rt.update(|s, _| s.receive_draft_feed(Feed::parse(include_str!("../fixtures/drafts/new-chats.json")).unwrap()));
    settle(&mut rt);
    element(&rt, "draft-new-chat:intro");
    element(&rt, "draft-new-chat:review");
    assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some("felix, nora, theo")));
    assert!(rt.elements().iter().any(|e| e.label.as_deref() == Some("Draft for nora@larkspur.example")));
    assert!(rt.elements().iter().any(|e| e.label.as_deref().is_some_and(|title| title.contains("felix@larkspur.example, nora@larkspur.example"))));
    rt.update(|s, _| s.m.write().prefs.streamer_mode = true);
    settle(&mut rt);
    assert!(rt.elements().iter().flat_map(|e| [&e.text, &e.label]).flatten().all(|s|
        !s.contains("@larkspur.example") && !s.contains("Introduce the design team")));
}
