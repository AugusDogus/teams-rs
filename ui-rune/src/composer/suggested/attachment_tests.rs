use teams_model::suggested::{DraftFile, Feed};

use crate::testing::{DESIGN_REVIEW, fixtures, runtime_sized, settle, tap};
use crate::{Pane, Teams};

const MAIN: Pane = Pane::Main;
const DRAFT: &str = "comparison";

fn feed() -> Feed {
    let mut feed = Feed::parse(include_str!("../../../tests/fixtures/drafts/design-review.json")).expect("design review");
    let draft = &mut feed.drafts[0];
    draft.id = DRAFT.into();
    draft.text = "See the comparison.".into();
    draft.attachments = vec![DraftFile { name: "review.csv".into(), url: "https://larkspur.example/files/review".into(), size: None }];
    feed
}

fn with_files() -> Teams {
    let mut teams = fixtures();
    teams.open(MAIN, DESIGN_REVIEW, None);
    teams.stage_selected(MAIN, [("review.csv".into(), b"mine".to_vec())].into_iter());
    teams.receive_draft_feed(feed());
    teams.insert_suggestion_with_files(MAIN, DRAFT, vec![b"theirs".to_vec()]);
    assert_eq!(teams.composer(MAIN).staged.files.len(), 2);
    teams
}

fn only_mine(teams: &Teams) {
    let files = &teams.composer(MAIN).staged.files;
    assert_eq!(files.len(), 1);
    assert_eq!(&*files[0].bytes, b"mine");
}

#[test]
fn withdrawing_the_only_csv_closes_the_tray_and_leaves_nothing_to_send() {
    let mut teams = fixtures();
    teams.svc.offline_mode = teams_core::api::Mode::Live;
    teams.open(MAIN, DESIGN_REVIEW, None);
    teams.receive_draft_feed(feed());
    teams.insert_suggestion_with_files(MAIN, DRAFT, vec![b"comparison".to_vec()]);
    let mut rt = runtime_sized(teams, (560.0, 516.0));
    settle(&mut rt);
    assert!(rt.find("staged-file-0").is_some());
    tap(&mut rt, "anon-file-0");
    rt.update(|s, _| {
        let mut empty = feed();
        empty.drafts.clear();
        s.receive_draft_feed(empty);
        assert!(!s.send_now(MAIN));
    });
    settle(&mut rt);
    assert!(rt.find("staged").is_none());
    assert!(!rt.state.composer(MAIN).has_content());
}

#[test]
fn withdrawal_removes_only_the_drafts_file_even_with_identical_names() {
    let mut teams = with_files();
    let mut empty = feed();
    empty.drafts.clear();
    teams.receive_draft_feed(empty);
    assert!(teams.composer(MAIN).text().is_empty());
    only_mine(&teams);
}

#[test]
fn dismissal_detaches_just_the_selected_draft() {
    let mut teams = with_files();
    let mut two = feed();
    let mut other = two.drafts[0].clone();
    other.id = "other".into();
    two.drafts.push(other);
    teams.receive_draft_feed(two);
    teams.dismiss_suggestion(MAIN, "other".into());
    assert_eq!(teams.composer(MAIN).staged.files.len(), 2);
    teams.dismiss_suggestion(MAIN, DRAFT.into());
    only_mine(&teams);
    let model = teams.m.read();
    let inbox = &model.compose.suggested;
    assert!(!inbox.in_box.contains_key(DESIGN_REVIEW));
    assert!(!inbox.staged_files.contains_key(DESIGN_REVIEW));
}

#[test]
fn a_replacement_draft_drops_the_old_csv_and_keeps_user_files() {
    let mut teams = with_files();
    let mut two = feed();
    let mut next = two.drafts[0].clone();
    next.id = "next".into();
    next.text = "New comparison.".into();
    two.drafts.push(next);
    teams.receive_draft_feed(two);
    teams.insert_suggestion_with_files(MAIN, "next", vec![b"new".to_vec()]);
    let composer = teams.composer(MAIN);
    assert_eq!(composer.text(), "New comparison.");
    assert_eq!(composer.staged.files.len(), 2);
    assert_eq!(&*composer.staged.files[0].bytes, b"mine");
    assert_eq!(&*composer.staged.files[1].bytes, b"new");
}

#[test]
fn an_expired_draft_is_cleaned_up_while_another_chat_is_open() {
    let mut teams = with_files();
    teams.open(MAIN, "48:notes", None);
    teams.stage_selected(MAIN, [("notes.csv".into(), b"notes".to_vec())].into_iter());
    let mut empty = feed();
    empty.drafts.clear();
    teams.receive_draft_feed(empty);
    assert_eq!(&*teams.composer(MAIN).staged.files[0].bytes, b"notes");
    teams.open(MAIN, DESIGN_REVIEW, None);
    assert!(teams.composer(MAIN).text().is_empty());
    only_mine(&teams);
}

#[test]
fn withdrawal_removes_late_pictures_and_renumbers_the_readers_picture() {
    let mut teams = with_files();
    let mut updated = feed();
    updated.drafts[0].attachments[0].name = "comparison.png".into();
    teams.receive_draft_feed(updated);
    teams.give_suggestion_files(MAIN, vec![crate::testing::art::emoji(32)]);
    only_mine(&teams);
    teams.stage_selected(MAIN, [("mine.png".into(), crate::testing::art::emoji(40))].into_iter());
    let mut empty = feed();
    empty.drafts.clear();
    teams.receive_draft_feed(empty);
    let composer = teams.composer(MAIN);
    assert_eq!(composer.text(), "[image 1]");
    assert_eq!(composer.staged.images.len(), 1);
    assert_eq!(composer.staged.images[0].name.own, "mine.png");
    only_mine(&teams);
}

#[test]
fn replacing_edited_words_preserves_user_attachments() {
    let mut teams = with_files();
    teams.composer_mut(MAIN).replace_text("My edited message.");
    let mut new = feed();
    new.drafts[0].text = "Replacement.".into();
    new.drafts[0].attachments.clear();
    teams.receive_draft_feed(new);
    teams.acknowledge_suggestion_change(MAIN, true);
    assert_eq!(teams.composer(MAIN).text(), "Replacement.");
    only_mine(&teams);
}

#[test]
fn a_revised_file_cannot_be_sent_stale_or_arrive_after_withdrawal() {
    let mut teams = with_files();
    teams.svc.offline_mode = teams_core::api::Mode::Live;
    let mut updated = feed();
    updated.drafts[0].attachments[0].url.push_str("-revised");
    let revised = updated.drafts[0].clone();
    teams.receive_draft_feed(updated.clone());
    assert!(!teams.send_now(MAIN));
    assert!(teams.composer(MAIN).sending.is_none());
    updated.drafts.clear();
    teams.receive_draft_feed(updated);
    teams.settle_suggestion_files(MAIN, &revised, vec![(revised.attachments[0].clone(), b"late".to_vec())]);
    only_mine(&teams);
}

#[test]
fn accepting_a_revision_waits_for_new_files_and_preserves_the_readers_picture() {
    let mut teams = with_files();
    teams.stage_selected(MAIN, [("mine.png".into(), crate::testing::art::emoji(40))].into_iter());
    teams.composer_mut(MAIN).replace_text("My edited message.\n[image 1]");
    let mut updated = feed();
    updated.drafts[0].text = "Replacement.".into();
    updated.drafts[0].attachments[0].url.push_str("-revised");
    teams.receive_draft_feed(updated);
    teams.acknowledge_suggestion_change(MAIN, true);
    only_mine(&teams);
    assert!(teams.suggestion_files_owed(MAIN).is_some());
    teams.give_suggestion_files(MAIN, vec![b"revised".to_vec()]);
    let composer = teams.composer(MAIN);
    assert_eq!(composer.text(), "Replacement.\n[image 1]");
    assert_eq!(composer.staged.images[0].name.own, "mine.png");
    assert_eq!(&*composer.staged.files[1].bytes, b"revised");
    assert!(teams.suggestion_files_owed(MAIN).is_none());
}

#[test]
fn removing_a_file_from_the_feed_keeps_the_same_draft_and_user_file() {
    let mut teams = with_files();
    let mut updated = feed();
    updated.drafts[0].attachments.clear();
    teams.receive_draft_feed(updated);
    only_mine(&teams);
    assert_eq!(teams.composer(MAIN).text(), "See the comparison.");
    assert!(teams.suggestion_files_owed(MAIN).is_none());
}

#[test]
fn withdrawal_preserves_edited_words_and_a_manually_reattached_file() {
    let mut teams = with_files();
    teams.remove_staged_file(MAIN, 1);
    teams.stage_selected(MAIN, [("review.csv".into(), b"reselected".to_vec())].into_iter());
    teams.composer_mut(MAIN).replace_text("My rewrite.");
    let mut empty = feed();
    empty.drafts.clear();
    teams.receive_draft_feed(empty);
    teams.acknowledge_suggestion_change(MAIN, false);
    let composer = teams.composer(MAIN);
    assert_eq!(composer.text(), "My rewrite.");
    assert_eq!(composer.staged.files.len(), 2);
    assert_eq!(&*composer.staged.files[1].bytes, b"reselected");
}

#[test]
fn clearing_text_keeps_draft_attachments_and_allows_attachment_only_send() {
    let mut teams = fixtures();
    teams.svc.offline_mode = teams_core::api::Mode::Live;
    teams.open(MAIN, DESIGN_REVIEW, None);
    let mut video_feed = feed();
    video_feed.drafts[0].attachments = vec![DraftFile {
        name: "clip.mp4".into(),
        url: "https://larkspur.example/files/clip.mp4".into(),
        size: None,
    }];
    teams.receive_draft_feed(video_feed);
    teams.insert_suggestion_with_files(MAIN, DRAFT, vec![b"video-bytes".to_vec()]);

    teams.composer_mut(MAIN).replace_text("");
    teams.composer_changed(MAIN);

    let composer = teams.composer(MAIN);
    assert!(composer.text().is_empty());
    assert_eq!(composer.staged.files.len(), 1);
    assert_eq!(composer.staged.files[0].name.own, "clip.mp4");
    assert_eq!(&*composer.staged.files[0].bytes, b"video-bytes");
    assert!(composer.has_content());
    assert_eq!(teams.m.read().compose.suggested.in_box.get(DESIGN_REVIEW).map(String::as_str), Some(DRAFT));
    assert!(teams.suggestion_list(MAIN).is_empty());

    // Switching chats and returning keeps the attachment-only draft intact.
    teams.open(MAIN, "48:notes", None);
    teams.open(MAIN, DESIGN_REVIEW, None);
    assert!(teams.composer(MAIN).text().is_empty());
    assert_eq!(teams.composer(MAIN).staged.files.len(), 1);
    assert_eq!(teams.m.read().compose.suggested.in_box.get(DESIGN_REVIEW).map(String::as_str), Some(DRAFT));

    // Sending an attachment-only message succeeds and keeps the draft submission attached.
    assert!(teams.send_now(MAIN));
    match teams.composer(MAIN).sending.as_ref() {
        Some(crate::composer::Sending::Message { outgoing, suggestion, .. }) => {
            assert!(outgoing.html.is_empty());
            assert_eq!(outgoing.files.len(), 1);
            assert_eq!(outgoing.files[0].1, "clip.mp4");
            assert!(suggestion.is_some());
        }
        other => panic!("expected attachment-only Sending::Message, got {}", other.is_some()),
    }
}

#[test]
fn removing_both_text_and_draft_attachments_detaches_the_draft() {
    let mut teams = with_files();
    teams.composer_mut(MAIN).replace_text("");
    teams.composer_changed(MAIN);
    assert_eq!(teams.composer(MAIN).staged.files.len(), 2, "clearing text alone keeps the draft's attachment");
    assert_eq!(teams.m.read().compose.suggested.in_box.get(DESIGN_REVIEW).map(String::as_str), Some(DRAFT));

    teams.remove_staged_file(MAIN, 1);
    only_mine(&teams);
    assert!(!teams.m.read().compose.suggested.in_box.contains_key(DESIGN_REVIEW));
    assert_eq!(teams.suggestion_list(MAIN).len(), 1);
}

#[test]
fn clearing_text_on_text_only_draft_still_detaches_it() {
    let mut teams = fixtures();
    teams.open(MAIN, DESIGN_REVIEW, None);
    let mut text_only = feed();
    text_only.drafts[0].attachments.clear();
    teams.receive_draft_feed(text_only);
    teams.insert_suggestion_with_files(MAIN, DRAFT, Vec::new());

    teams.composer_mut(MAIN).replace_text("");
    teams.composer_changed(MAIN);
    assert!(!teams.m.read().compose.suggested.in_box.contains_key(DESIGN_REVIEW));
    assert_eq!(teams.suggestion_list(MAIN).len(), 1);
}

#[test]
fn a_picture_draft_withdrawn_after_a_restart_leaves_no_tokens() {
    let mut teams = fixtures();
    teams.open(MAIN, DESIGN_REVIEW, None);
    let mut pictures = feed();
    pictures.drafts[0].attachments[0].name = "comparison.png".into();
    teams.receive_draft_feed(pictures.clone());
    teams.insert_suggestion_with_files(MAIN, DRAFT, vec![crate::testing::art::emoji(32)]);
    teams.forget_staged_as_a_restart_does(MAIN);
    pictures.drafts.clear();
    teams.receive_draft_feed(pictures);
    assert_eq!(teams.composer(MAIN).text(), "");
}

#[test]
fn a_drafts_late_pictures_never_go_into_an_edit() {
    let mut teams = fixtures();
    teams.open(MAIN, DESIGN_REVIEW, None);
    let mut pictures = feed();
    pictures.drafts[0].attachments[0].name = "comparison.png".into();
    let draft = pictures.drafts[0].clone();
    teams.receive_draft_feed(pictures);
    teams.insert_suggestion(MAIN, DRAFT);
    teams.start_edit(MAIN, "1793184720027");
    let editing = teams.composer(MAIN).edit.text.clone();
    teams.settle_suggestion_files(MAIN, &draft, vec![(draft.attachments[0].clone(), crate::testing::art::emoji(32))]);
    assert_eq!(teams.composer(MAIN).edit.text, editing);
    assert!(teams.composer(MAIN).staged.images.is_empty());
}

#[test]
fn a_draft_revised_during_an_edit_updates_the_draft_not_the_edit() {
    let mut teams = fixtures();
    teams.open(MAIN, DESIGN_REVIEW, None);
    let mut words = feed();
    words.drafts[0].attachments.clear();
    teams.receive_draft_feed(words.clone());
    teams.insert_suggestion(MAIN, DRAFT);
    teams.start_edit(MAIN, "1793184720027");
    let editing = teams.composer(MAIN).edit.text.clone();
    words.drafts[0].text = "Revised.".into();
    teams.receive_draft_feed(words);
    teams.acknowledge_suggestion_change(MAIN, true);
    assert_eq!(teams.composer(MAIN).edit.text, editing);
    teams.cancel_compose_context(MAIN);
    assert_eq!(teams.composer(MAIN).text(), "Revised.");
}
