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
        {"id": "to-mira", "conversation": DESIGN_REVIEW, "title": "Title of to-mira", "text": "Words for Sloane.", "reply_to": "1793184840028"},
        {"id": "to-lena", "conversation": DESIGN_REVIEW, "title": "Title of to-lena", "text": "Words for Clara.", "reply_to": "1793184540026"},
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
    for words in ["Share next steps", "updated comparison", "Thursday afternoon", "Design Assistant"] {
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
    for words in ["Title of to-", "Words for", "comparison.pdf", "Clara Whitmore", "Sloane Avery"] {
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
            account: None,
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
    assert!(!drawn(&rt).contains("Clarify what will be ready"));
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
    let insert = element(&rt, "suggestion-insert-design-review-next-steps");
    assert!(insert.disabled);
    assert_eq!(insert.label.as_deref(), Some("Getting files for suggested draft: Share next steps for the design review"));
    assert!(rt.find("busy-spinner").is_some());
    assert!(!drawn(&rt).contains("Getting its files…"), "{}", drawn(&rt));
    tap(&mut rt, "suggestion-insert-design-review-next-steps");
    settle(&mut rt);
    assert!(rt.state.composer(Pane::Main).text().is_empty());
    rt.update(|s, _| s.composer_mut(Pane::Main).fetching_suggestion = None);
    settle(&mut rt);
    assert!(!element(&rt, "suggestion-insert-design-review-next-steps").disabled);
    assert!(rt.find("busy-spinner").is_none());
    tap(&mut rt, "suggestion-insert-design-review-next-steps");
    settle(&mut rt);
    assert!(!rt.state.composer(Pane::Main).text().is_empty());
}

// C5, C6: the reply's bar under a banner, and where the tabs stand.

fn reply_to_first(rt: &mut Runtime<Teams>) {
    rt.update(|s, _| {
        let message = s.m.read().panes[Pane::Main.ix()].conv.as_ref().and_then(|chat| chat.messages().iter().find(|m| !m.from_me).cloned());
        let message = message.unwrap_or_else(|| panic!("a message to answer"));
        let reply = teams_model::composer::ReplyTo::to(&message, ("fx-me", "Theo Hartley"));
        s.composer_mut(Pane::Main).context = teams_rune::composer::Context::Reply(reply);
    });
    settle(rt);
}

fn stash_one(rt: &mut Runtime<Teams>) {
    rt.update(|s, _| {
        s.composer_mut(Pane::Main).set_text("Set aside for later.");
        s.stash_shortcut(Pane::Main);
    });
    settle(rt);
}

#[test]
fn stash_actions_keep_the_keyboard_in_the_composer() {
    let mut rt = chat();
    stash_one(&mut rt);
    tap(&mut rt, "pane-main-stash-tab");
    settle(&mut rt);
    tap(&mut rt, "stash-head");
    settle(&mut rt);
    assert!(rt.find("stash-menu").is_none());
    assert!(rt.state.composer(Pane::Main).edit.focused);

    tap(&mut rt, "pane-main-stash-tab");
    settle(&mut rt);
    teams_rune::testing::tap_label(&mut rt, "button", "Restore stashed message: Set aside for later.");
    settle(&mut rt);
    assert_eq!(rt.state.composer(Pane::Main).text(), "Set aside for later.");
    assert!(rt.state.composer(Pane::Main).edit.focused);

    stash_one(&mut rt);
    tap(&mut rt, "pane-main-stash-tab");
    settle(&mut rt);
    teams_rune::testing::tap_label(&mut rt, "button", "Delete stashed message");
    settle(&mut rt);
    assert!(rt.state.m.read().compose.message_stash.entries.is_empty());
    assert!(rt.state.composer(Pane::Main).text().is_empty());
    assert!(rt.state.composer(Pane::Main).edit.focused);
}

#[test]
fn the_replys_bar_is_square_under_a_drafts_banner_and_round_alone() {
    let mut rt = chat();
    reply_to_first(&mut rt);
    assert!(element(&rt, "compose-context").radius > 0.0, "round on the box alone");
    rt.update(|s, _| s.receive_draft_feed(three()));
    settle(&mut rt);
    let (bar, banner) = (element(&rt, "compose-context"), element(&rt, "suggested-drafts"));
    assert_eq!(bar.radius, 0.0, "square under the banner");
    assert!((bar.rect[0] - banner.rect[0]).abs() < 0.5 && (bar.rect[2] - banner.rect[2]).abs() < 0.5, "as wide as it: {:?} {:?}", bar.rect, banner.rect);
}

#[test]
fn the_stash_tab_stands_clear_of_a_banners_round_corner() {
    let mut rt = chat();
    stash_one(&mut rt);
    rt.update(|s, _| s.receive_draft_feed(three()));
    settle(&mut rt);
    let (tab, banner) = (element(&rt, "pane-main-stash-tab"), element(&rt, "suggested-drafts"));
    let (tab_right, banner_right) = (tab.rect[0] + tab.rect[2], banner.rect[0] + banner.rect[2]);
    assert!(tab_right <= banner_right - 15.5, "a corner's radius in from the banner's side: {tab_right} {banner_right}");
    let tab_foot = tab.rect[1] + tab.rect[3];
    assert!((tab_foot - banner.rect[1] - 1.0).abs() < 0.6, "on its top edge: {tab_foot} {}", banner.rect[1]);
}

#[test]
fn the_stash_tab_stands_beside_the_replys_bar_alone() {
    let mut rt = chat();
    stash_one(&mut rt);
    reply_to_first(&mut rt);
    let (tab, bar, box_) = (element(&rt, "pane-main-stash-tab"), element(&rt, "compose-context"), element(&rt, "composer-box"));
    assert!(tab.rect[0] >= bar.rect[0] + bar.rect[2], "after the bar, not over its corner: {:?} {:?}", tab.rect, bar.rect);
    let (tab_foot, bar_foot) = (tab.rect[1] + tab.rect[3], bar.rect[1] + bar.rect[3]);
    assert!((tab_foot - bar_foot).abs() < 0.6 && (bar_foot - box_.rect[1] - 1.0).abs() < 0.6, "both a point into the box: {tab_foot} {bar_foot} {}", box_.rect[1]);
    let tab_right = tab.rect[0] + tab.rect[2];
    assert!((tab_right - (box_.rect[0] + box_.rect[2] - 16.0)).abs() < 0.6, "at the box's right shoulder");
}

#[test]
fn the_tabs_meet_the_box_with_nothing_else_over_it() {
    let mut rt = chat();
    stash_one(&mut rt);
    let (tab, box_) = (element(&rt, "pane-main-stash-tab"), element(&rt, "composer-box"));
    assert!((tab.rect[1] + tab.rect[3] - box_.rect[1] - 1.0).abs() < 0.6, "{:?} {:?}", tab.rect, box_.rect);
}

// C9: several drafts scroll under a cap.

#[test]
fn a_long_list_of_drafts_scrolls_under_its_cap() {
    let mut rt = chat();
    let drafts: Vec<_> = (0..14).map(|n| serde_json::json!({"id": format!("d{n}"), "conversation": DESIGN_REVIEW, "title": format!("Draft number {n}"), "text": "Words."})).collect();
    let feed = serde_json::json!({"version": 1, "source": "Design Assistant", "drafts": drafts});
    let feed = Feed::parse(&feed.to_string()).unwrap_or_else(|error| panic!("draft fixture: {error}"));
    rt.update(move |s, _| s.receive_draft_feed(feed));
    settle(&mut rt);
    let rows = element(&rt, "suggested-rows");
    assert!(rows.rect[3] <= 320.5, "capped: {}", rows.rect[3]);
    let last = element(&rt, "suggestion-d13");
    assert!(last.visible[3] < 1.0, "the last row is scrolled out of view: {:?}", last.visible);
    // The window still shows its messages over the banner.
    assert!(element(&rt, "suggested-drafts").rect[1] > 200.0);
}

// C21: the note beside the tools can be read whole.

#[test]
fn the_note_beside_the_tools_is_whole_under_the_pointer() {
    let mut rt = chat();
    let note = teams_rune::composer::read_only_note();
    rt.update(|s, _| s.composer_mut(Pane::Main).note = Some(teams_rune::composer::Note::Refused(teams_rune::composer::read_only_note())));
    settle(&mut rt);
    let hint = element(&rt, "composer-hint");
    assert_eq!(hint.help.as_deref(), Some(note.as_str()));
    assert_eq!(hint.text.as_deref(), Some(note.as_str()));
}

// C23: the `:name` list is headed by what was typed.

#[test]
fn the_emoji_list_is_headed_by_what_was_typed() {
    let mut rt = chat();
    for c in ":smi".chars() {
        teams_rune::testing::press(&mut rt, rune::Key::Text(c.to_string()), rune::Mods::default());
    }
    settle(&mut rt);
    assert_eq!(element(&rt, "pane-main-mentions-heading").text.as_deref(), Some("Emoji matching :smi"));
    // The people's list has none.
    let make = teams_rune::testing::scenes().iter().find(|(name, _)| *name == "composer-picker").map(|(_, make)| *make).unwrap_or_else(|| panic!("no composer-picker scene"));
    let mut s = fixtures();
    make(&mut s);
    let mut rt = runtime(s);
    settle(&mut rt);
    assert!(rt.find("pane-main-mentions-content").is_some() && rt.find("pane-main-mentions-heading").is_none());
}

// C24: a press on the hint's lower lines gives the box the keyboard.

#[test]
fn a_press_on_a_hints_lower_lines_focuses_the_box() {
    let mut rt = chat();
    rt.update(|s, _| {
        s.receive_draft_feed(feed());
        s.composer_mut(Pane::Main).edit.focused = false;
    });
    settle(&mut rt);
    let hint = element(&rt, "suggested-hint");
    assert!(hint.rect[3] > 40.0, "a hint of several lines: {:?}", hint.rect);
    let (x, y) = (hint.rect[0] + 40.0, hint.rect[1] + hint.rect[3] - 6.0);
    rt.pointer_move(x, y);
    assert_eq!(rt.cursor(), rune::Cursor::Text);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);
    assert!(rt.state.composer(Pane::Main).edit.focused, "the box has the keyboard");
    assert!(rt.state.composer(Pane::Main).text().is_empty(), "and nothing was put in it");
}

// C7, M1: a failure is said in full, stays to be read, and can be copied.

/// The service's own answer to a send it refuses.
const REFUSED: &str = r#"send message returned 403 Forbidden: {"errorCode":209,"message":"{\"subCode\":\"AclCheckFailed\",\"details\":\"The initiator 8:orgid:00000000-0000-0000-0000-000000000001 is not a member of the roster\",\"errorCode\":null,\"errorSubCode\":null}","standardizedError":{"errorCode":209,"errorSubCode":1}}"#;

/// The fixtures judged as the live copy, the design review open.
fn live_chat() -> Runtime<Teams> {
    let mut s = fixtures();
    s.svc.offline_mode = teams_core::api::Mode::Live;
    s.m.write().me = teams_rune::testing::fixture_me();
    s.open(Pane::Main, DESIGN_REVIEW, None);
    s.focus_composer(Pane::Main);
    let mut rt = runtime(s);
    settle(&mut rt);
    rt
}

fn text_of(rt: &Runtime<Teams>, key: &str) -> String {
    element(rt, key).text.unwrap_or_default()
}

#[test]
fn a_failed_send_is_said_as_what_failed_why_and_its_codes_with_copy() {
    let mut rt = live_chat();
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    for c in "hello".chars() {
        teams_rune::testing::press(&mut rt, rune::Key::Text(c.to_string()), rune::Mods::default());
    }
    teams_rune::testing::press(&mut rt, rune::Key::Enter, rune::Mods::default());
    let pending = rt.state.m.read().panes[Pane::Main.ix()].conv.as_ref().and_then(|c| c.messages().iter().find(|m| m.pending).map(|m| m.id.clone()));
    let pending = pending.unwrap_or_else(|| panic!("no pending row"));
    rt.update_if(move |s, _| s.on_sent(Pane::Main, &pending, Err(anyhow::anyhow!(REFUSED))));
    settle(&mut rt);
    assert_eq!(text_of(&rt, "toast-text"), "Send failed");
    assert_eq!(text_of(&rt, "toast-text-reason"), "The service refused it: you are not a member of this chat.");
    assert_eq!(text_of(&rt, "toast-text-codes"), "403 Forbidden · AclCheckFailed · 209");
    assert!(!drawn(&rt).contains("errorSubCode"), "the answer as it came is not drawn");
    // Copy has the whole of it, and ticks.
    assert_eq!(element(&rt, "toast-copy").label.as_deref(), Some("Copy"));
    tap(&mut rt, "toast-copy");
    let copied = clipboard.text().map(|t| t.to_string()).unwrap_or_default();
    assert_eq!(copied, format!("Send failed: {REFUSED}"));
    assert_eq!(element(&rt, "toast-copy").label.as_deref(), Some("Copied"));
    rt.frame(1.6);
    settle(&mut rt);
    assert_eq!(element(&rt, "toast-copy").label.as_deref(), Some("Copy"));
    streamer(&mut rt);
    assert_eq!(text_of(&rt, "toast-text"), "Send failed. Details hidden in streamer mode.");
    assert!(rt.find("toast-copy").is_none() && !drawn(&rt).contains("AclCheckFailed"));
    assert!(rt.find("toast-retry").is_some(), "and Retry is still offered");
}

#[test]
fn a_failed_write_notice_is_whole_stays_thirty_seconds_and_copies() {
    let mut rt = chat();
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    let said = format!("Muting a chat failed: {REFUSED}\nNothing else changed; try again.");
    let shown = said.clone();
    rt.update(move |s, _| s.notify(shown));
    settle(&mut rt);
    assert_eq!(text_of(&rt, "notice-text"), "Muting a chat failed");
    assert_eq!(text_of(&rt, "notice-text-reason"), "The service refused it: you are not a member of this chat.");
    assert_eq!(text_of(&rt, "notice-text-rest"), "Nothing else changed; try again.");
    assert_eq!(text_of(&rt, "notice-text-codes"), "403 Forbidden · AclCheckFailed · 209");
    tap(&mut rt, "notice-copy");
    assert_eq!(clipboard.text().map(|t| t.to_string()).unwrap_or_default(), said);
    assert_eq!(element(&rt, "notice-copy").label.as_deref(), Some("Copied"));
    rt.frame(1.0);
    tap(&mut rt, "notice-copy");
    rt.frame(0.6);
    assert_eq!(element(&rt, "notice-copy").label.as_deref(), Some("Copied"), "a second copy renews the confirmation");
    rt.frame(1.0);
    settle(&mut rt);
    assert_eq!(element(&rt, "notice-copy").label.as_deref(), Some("Copy"));
    // Still there after the eight seconds a passing notice gets.
    for _ in 0..(10 * 60) {
        rt.frame(1.0 / 60.0);
    }
    assert!(rt.find("notice").is_some(), "a failure stays to be read");
    for _ in 0..(21 * 60) {
        rt.frame(1.0 / 60.0);
    }
    assert!(rt.find("notice").is_none(), "gone after thirty");
}

#[test]
fn an_error_with_no_answer_is_drawn_whole_and_wrapped() {
    let mut rt = chat();
    let long = "Couldn't add Clara Whitmore: the request did not finish because the connection to the service was reset while its answer was still being read, twice in a row";
    rt.update(move |s, _| s.notify(long));
    settle(&mut rt);
    let words = element(&rt, "notice-text");
    assert_eq!(words.text.as_deref(), Some(long), "not cut");
    assert!(words.rect[3] > 30.0 && words.rect[2] <= 520.5, "wrapped inside the pill: {:?}", words.rect);
    assert!(rt.find("notice-copy").is_some(), "long words have Copy");
    // A short one has none, and goes after eight seconds.
    rt.update(|s, _| s.notify("Saved to Downloads"));
    settle(&mut rt);
    assert!(rt.find("notice-copy").is_none());
    for _ in 0..(9 * 60) {
        rt.frame(1.0 / 60.0);
    }
    assert!(rt.find("notice").is_none());
}

#[test]
fn the_files_tabs_failure_is_whole_and_copies() {
    let mut rt = runtime(teams_rune::testing::files());
    settle(&mut rt);
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    tap(&mut rt, "file-fx-folder-runbooks");
    let answer = r#"folder children returned 503 Service Unavailable: {"error":{"code":"serviceNotAvailable","message":"The service is temporarily unavailable. Retry after the interval in the Retry-After header has passed."}}"#;
    rt.update_if(move |s, _| s.on_folder_listed(teams_rune::testing::INCIDENTS, "fx-folder-runbooks", Err(anyhow::anyhow!(answer))));
    settle(&mut rt);
    let said = text_of(&rt, "files-note-text");
    assert!(said.contains(answer) && said.contains("Nothing changed"), "the whole of it: {said}");
    tap(&mut rt, "files-note-copy");
    assert_eq!(clipboard.text().map(|t| t.to_string()).unwrap_or_default(), said);
    streamer(&mut rt);
    let masked = text_of(&rt, "files-note-text");
    assert!(masked.contains("hidden in streamer mode") && !drawn(&rt).contains(answer));
    tap(&mut rt, "files-note-copy");
    assert_eq!(clipboard.text().as_deref(), Some(&masked));
}

// C11: a draft's files and the "new post" note.

#[test]
fn a_drafts_files_are_marked_on_its_row_and_named_under_its_words() {
    let mut rt = chat();
    rt.update(|s, _| s.receive_draft_feed(three()));
    settle(&mut rt);
    let mark = element(&rt, "suggestion-files-to-all");
    assert!(rt.elements().iter().any(|e| e.path.starts_with(&format!("{}/", mark.path)) && e.text.as_deref() == Some("1")), "how many it brings");
    assert!(rt.find("suggestion-files-to-lena").is_none(), "none on a draft with no files");
    tap(&mut rt, "suggestion-to-all");
    settle(&mut rt);
    let files = element(&rt, "suggested-files");
    assert!(rt.elements().iter().any(|e| e.path.starts_with(&format!("{}/", files.path)) && e.text.as_deref() == Some("comparison.pdf")));
    assert!(rt.find("suggested-new-post").is_none(), "a chat's draft is no post");
}

#[test]
fn a_channels_draft_that_answers_nothing_says_it_is_a_new_post() {
    let mut s = teams_rune::testing::channel();
    s.open(Pane::Main, teams_rune::testing::INCIDENTS, None);
    let mut rt = runtime(s);
    settle(&mut rt);
    let feed = serde_json::json!({"version": 1, "source": "Design Assistant", "drafts": [
        {"id": "post", "conversation": teams_rune::testing::INCIDENTS, "title": "Postmortem is up", "text": "The postmortem is in the wiki."},
    ]});
    let feed = Feed::parse(&feed.to_string()).unwrap_or_else(|error| panic!("draft fixture: {error}"));
    rt.update(move |s, _| s.receive_draft_feed(feed));
    settle(&mut rt);
    assert!(drawn(&rt).contains("New post from Design Assistant"));
    tap(&mut rt, "suggestion-post");
    settle(&mut rt);
    let note = text_of(&rt, "suggested-new-post");
    assert!(note.starts_with("A new post for ") && note.ends_with("not a reply: no thread exists for it yet. Insert puts it in \"Start a new post\" below."), "{note}");
}

// C19: a draft changed or withdrawn after its words were edited.

fn scene(name: &str) -> Runtime<Teams> {
    let make = teams_rune::testing::scenes().iter().find(|(n, _)| *n == name).map(|(_, make)| *make).unwrap_or_else(|| panic!("no {name} scene"));
    let mut s = fixtures();
    make(&mut s);
    let mut rt = runtime(s);
    settle(&mut rt);
    rt
}

#[test]
fn a_changed_draft_is_one_line_that_opens_its_words_and_replace_says_what_it_does() {
    let mut rt = scene("suggested-updated");
    let all = drawn(&rt);
    assert!(all.contains("Draft updated") && all.contains("Your message is unchanged."), "{all}");
    assert!(rt.find("suggested-preview").is_none(), "its words wait for a press");
    assert!(rt.find("suggestion-design-review-next-steps").is_none(), "the line stands in the rows' place");
    let act = element(&rt, "suggested-change-act");
    assert_eq!(act.help.as_deref(), Some("Replace your message with the updated draft. Nothing is sent."));
    assert_eq!(act.label.as_deref(), Some("Replace your message with the updated draft"));
    assert_eq!(element(&rt, "suggested-change-keep").help.as_deref(), Some("Keep your message"));
    tap(&mut rt, "suggested-change-line");
    settle(&mut rt);
    let preview = element(&rt, "suggested-preview");
    let words: String = rt.elements().into_iter().filter(|e| e.path.starts_with(&format!("{}/", preview.path))).filter_map(|e| e.text).collect::<Vec<_>>().join(" ");
    assert!(words.contains("ready by Friday"), "{words}");
    tap(&mut rt, "suggested-change-line");
    settle(&mut rt);
    assert!(rt.find("suggested-preview").is_none(), "pressed again, put away");
    tap(&mut rt, "suggested-change-act");
    settle(&mut rt);
    assert!(rt.state.composer(Pane::Main).text().contains("ready by Friday"));
    assert!(rt.find("suggested-change").is_none());
}

#[test]
fn a_withdrawn_draft_is_said_with_clear_and_keep() {
    let mut rt = scene("suggested-withdrawn");
    let all = drawn(&rt);
    assert!(all.contains("Draft withdrawn") && all.contains("Your message is unchanged."), "{all}");
    let act = element(&rt, "suggested-change-act");
    assert_eq!(act.help.as_deref(), Some("Clear your message. Nothing is sent."));
    tap(&mut rt, "suggested-change-keep");
    settle(&mut rt);
    assert!(rt.find("suggested-change").is_none());
    assert!(!rt.state.composer(Pane::Main).text().is_empty(), "the message is kept");
    let mut rt = scene("suggested-withdrawn");
    tap(&mut rt, "suggested-change-act");
    settle(&mut rt);
    assert!(rt.state.composer(Pane::Main).text().is_empty(), "Clear empties the box");
}

// C18: the line that takes a note for a draft's writer.

#[test]
fn the_feedback_line_asks_by_outcome_and_says_what_its_buttons_do() {
    let mut s = fixtures();
    s.open(Pane::Main, DESIGN_REVIEW, None);
    s.focus_composer(Pane::Main);
    let (s, _net) = teams_rune::testing::online_as(s, teams_rune::Role::Live);
    let mut rt = runtime(s);
    settle(&mut rt);
    rt.update(|s, _| s.receive_draft_feed(feed()));
    settle(&mut rt);
    tap(&mut rt, "suggestion-dismiss-design-review-next-steps");
    settle(&mut rt);
    let all = drawn(&rt);
    assert!(all.contains("Draft dismissed"), "{all}");
    // (What its field asks, "What was wrong with it? (optional)", is a
    // placeholder, which the tree does not hold: seen in its picture.)
    assert!(rt.find("draft-feedback-text").is_some());
    let send = element(&rt, "draft-feedback-send");
    assert_eq!(send.help.as_deref(), Some("Send this note to Design Assistant. Nothing is posted in the chat."));
    assert_eq!(send.label.as_deref(), Some("Send your feedback on this draft to Design Assistant"));
    assert_eq!(element(&rt, "draft-feedback-close").help.as_deref(), Some("Close without sending feedback"));
    rt.set_viewport((720.0, 480.0), 1.0);
    settle(&mut rt);
    let field = element(&rt, "draft-feedback-text").rect;
    assert!(field[2] >= 230.0, "the whole prompt should fit: {field:?}");
    // The limit must not crowd out the field or the actions.
    assert!(rt.find("draft-feedback-limit").is_none());
    rt.update(|s, _| s.composer_mut(Pane::Main).draft_feedback_text = rune::TextEdit::new("long ".repeat(1100)));
    settle(&mut rt);
    assert_eq!(text_of(&rt, "draft-feedback-limit"), "Only the first 5000 characters are sent");
    let [x, _, w, _] = element(&rt, "draft-feedback").rect;
    for key in ["draft-feedback-text", "draft-feedback-limit", "draft-feedback-send", "draft-feedback-close"] {
        let [left, _, width, _] = element(&rt, key).rect;
        assert!(left >= x && left + width <= x + w && width > 0.0, "{key} clipped");
    }
    tap(&mut rt, "draft-feedback-text");
    for _ in 0..2 {
        teams_rune::testing::press(&mut rt, rune::Key::Tab, rune::Mods::default());
        assert!(element(&rt, "draft-feedback-send").focused, "Tab stays inside feedback");
    }
    teams_rune::testing::press(&mut rt, rune::Key::Tab, rune::Mods { shift: true, ..Default::default() });
    settle(&mut rt);
    assert!(rt.state.composer(Pane::Main).draft_feedback_text.focused, "focus is on {:?}", rt.elements().into_iter().filter(|e| e.focused).map(|e| e.key).collect::<Vec<_>>());
    // The cross puts the line away, the keyboard back in the box.
    tap(&mut rt, "draft-feedback-close");
    settle(&mut rt);
    assert!(rt.find("draft-feedback").is_none() && rt.state.composer(Pane::Main).edit.focused);
}

// C12: editing a message with a picture shows the picture.

const MINE_IN_REVIEW: &str = "1793184720027";

#[test]
fn editing_a_message_with_a_picture_shows_it_and_its_cross_takes_it_out() {
    let mut s = fixtures();
    s.m.write().me = teams_rune::testing::fixture_me();
    s.open(Pane::Main, DESIGN_REVIEW, None);
    // Ours, with a picture after its words.
    if let Some(teams_rune::History::Known(messages)) = s.m.write().conv_mut(Pane::Main).map(|conv| &mut conv.history) {
        for message in messages.iter_mut().filter(|m| m.id == MINE_IN_REVIEW) {
            message.html.push_str(teams_model::html::PICTURE_MARK);
            message.images.push(teams_model::MsgImage { id: "fx-own-picture".into(), w: Some(600.0), h: Some(300.0), url: None });
        }
    }
    s.on_picture(&teams_rune::Pic::Message("fx-own-picture".into()), Ok(Some(teams_rune::testing::art::landscape("fx-own-picture", 600, 300))));
    s.m.read().media.wait_decoding();
    s.take_decoded_pictures();
    let mut rt = runtime(s);
    settle(&mut rt);
    assert!(rt.find("staged").is_none(), "nothing over the box before the edit");
    rt.update(|s, _| s.start_edit(Pane::Main, MINE_IN_REVIEW));
    settle(&mut rt);
    assert!(rt.state.composer(Pane::Main).text().contains("[image 1]"));
    let card = element(&rt, "kept-img-1");
    assert!(card.rect[2] > 100.0 && card.rect[3] > 80.0, "its picture over the box: {:?}", card.rect);
    assert!(rt.elements().iter().any(|e| e.path.starts_with(&format!("{}/", card.path)) && e.text.as_deref() == Some("image 1")), "named as its token");
    // Under the "Editing message" bar's banner, which is square to meet it.
    assert_eq!(element(&rt, "compose-context").radius, 0.0);
    tap(&mut rt, "kept-img-1");
    settle(&mut rt);
    assert_eq!(element(&rt, "lightbox-img").rect[2..], [600.0, 300.0]);
    teams_rune::testing::press(&mut rt, rune::Key::Escape, rune::Mods::default());
    // The cross takes it out of the message: its token with it.
    tap(&mut rt, "rm-kept-1");
    settle(&mut rt);
    assert!(!rt.state.composer(Pane::Main).text().contains("[image 1]"));
    assert!(rt.find("kept-img-1").is_none() && rt.find("staged").is_none());
    assert!(matches!(&rt.state.composer(Pane::Main).context, teams_rune::composer::Context::Edit(edit) if edit.images.is_empty()));
}

#[test]
fn a_kept_pictures_token_deleted_by_hand_takes_its_picture_off_the_strip() {
    let mut s = fixtures();
    s.m.write().me = teams_rune::testing::fixture_me();
    s.open(Pane::Main, DESIGN_REVIEW, None);
    if let Some(teams_rune::History::Known(messages)) = s.m.write().conv_mut(Pane::Main).map(|conv| &mut conv.history) {
        for message in messages.iter_mut().filter(|m| m.id == MINE_IN_REVIEW) {
            message.html.push_str(teams_model::html::PICTURE_MARK);
            message.images.push(teams_model::MsgImage { id: "fx-own-picture".into(), w: Some(600.0), h: Some(300.0), url: None });
        }
    }
    let mut rt = runtime(s);
    rt.update(|s, _| s.start_edit(Pane::Main, MINE_IN_REVIEW));
    settle(&mut rt);
    assert!(rt.find("kept-img-1").is_some());
    rt.update(|s, _| {
        let text = s.composer(Pane::Main).text().replace("[image 1]", "");
        s.composer_mut(Pane::Main).set_text(&text);
    });
    settle(&mut rt);
    assert!(rt.find("kept-img-1").is_none());
}

// C14 to C17, M7: the Forward dialog.

const MIRA: &str = "19:fx-me_fx-mira@unq.gbl.spaces";

fn forwarding() -> Runtime<Teams> {
    let mut s = fixtures();
    s.m.write().me = teams_rune::testing::fixture_me();
    s.open(Pane::Main, DESIGN_REVIEW, None);
    s.start_forward(Pane::Main, MINE_IN_REVIEW);
    let mut rt = runtime(s);
    settle(&mut rt);
    rt
}

fn type_words(rt: &mut Runtime<Teams>, words: &str) {
    for c in words.chars() {
        teams_rune::testing::press(rt, rune::Key::Text(c.to_string()), rune::Mods::default());
    }
    settle(rt);
}

fn key(rt: &mut Runtime<Teams>, key: rune::Key) {
    teams_rune::testing::press(rt, key, rune::Mods::default());
    settle(rt);
}

#[test]
fn the_forward_dialog_lists_chats_as_rows_with_faces_and_says_what_to_do() {
    let mut rt = forwarding();
    assert_eq!(text_of(&rt, "forward-hint"), "Pick who to forward to");
    // A row a chat: its face, its name and what it is.
    let row = element(&rt, &format!("forward-option-{MIRA}"));
    assert_eq!((row.role, row.label.as_deref()), ("option", Some("Sloane Avery")));
    assert!(row.rect[3] >= 40.0, "a row of two lines: {:?}", row.rect);
    let inside: Vec<_> = rt.elements().into_iter().filter(|e| e.path.starts_with(&format!("{}/", row.path))).collect();
    assert!(inside.iter().any(|e| e.rect[2] == 26.0 && e.rect[3] == 26.0), "its face");
    assert!(inside.iter().filter(|e| e.text.is_some()).count() >= 2, "its name and what it is");
    // Six at most, and the list as tall as six whatever it holds.
    let listed = teams_rune::testing::keys(&rt, "forward-option-").len();
    assert!(listed <= 6 && listed > 1, "{listed}");
    let tall = element(&rt, "forward-destinations").rect[3];
    type_words(&mut rt, "sloane");
    assert_eq!(teams_rune::testing::keys(&rt, "forward-option-"), [format!("forward-option-{MIRA}")]);
    assert_eq!(element(&rt, "forward-destinations").rect[3], tall, "the dialog holds still");
    // Nothing by that name: said.
    type_words(&mut rt, "zzz");
    assert_eq!(text_of(&rt, "forward-none"), "No chat or channel by that name");
}

#[test]
fn a_masked_forward_option_picks_the_chat_and_focuses_the_message() {
    let mut rt = forwarding();
    streamer(&mut rt);
    let option = format!("forward-option-{MIRA}");
    let label = teams_model::streamer::scramble("Sloane Avery");
    assert_eq!(element(&rt, &option).label.as_deref(), Some(label.as_str()));
    tap(&mut rt, &option);
    settle(&mut rt);
    assert!(rt.find(&format!("forward-pick-{MIRA}")).is_some());
    assert!(rt.state.composer(Pane::Forward).edit.focused);
    assert!(!drawn(&rt).contains("Sloane Avery"));
}

#[test]
fn forwarding_in_a_short_window_keeps_the_actions_and_selected_chat_visible() {
    let mut rt = forwarding();
    // Capture the full list before the short popup virtualizes the lower rows.
    let recipients = teams_rune::testing::keys(&rt, "forward-option-");
    assert_eq!(recipients.len(), 6);
    rt.set_viewport((720.0, 480.0), 1.25);
    settle(&mut rt);
    let check = |rt: &Runtime<Teams>| {
        for name in ["forward-message-dialog", "forward-targets", "forward-cancel", "forward-send"] {
            let [_, y, _, h] = element(rt, name).rect;
            assert!(y >= 0.0 && h > 0.0 && y + h <= 480.5, "{name} at {y}, height {h}");
        }
    };
    check(&rt);
    for id in recipients.iter().skip(1) {
        key(&mut rt, rune::Key::Down);
        let [_, top, _, height] = element(&rt, "forward-destinations").rect;
        let selected = element(&rt, id);
        let [_, y, _, h] = selected.rect;
        assert!(selected.item_selected && y >= top - 0.5 && y + h <= top + height + 0.5,
            "{id} at {y}, height {h} should be visible in {top} + {height}");
    }
    type_words(&mut rt, "s");
    key(&mut rt, rune::Key::Backspace);
    assert!(element(&rt, &recipients[0]).item_selected, "clearing the query must not restore a hidden selection");
    key(&mut rt, rune::Key::Enter);
    check(&rt);
    assert!(rt.state.composer(Pane::Forward).edit.focused);
    rt.update(|s, _| s.composer_mut(Pane::Forward).set_text(&"A long note\n".repeat(12)));
    settle(&mut rt);
    check(&rt);
}

#[test]
fn the_to_fields_keys_walk_pick_and_take_back() {
    let mut rt = forwarding();
    let first = teams_rune::testing::keys(&rt, "forward-option-");
    let lit = |rt: &Runtime<Teams>| rt.elements().into_iter().find(|e| e.item_selected && e.key.as_deref().is_some_and(|k| k.starts_with("forward-option-"))).and_then(|e| e.key);
    assert_eq!(lit(&rt), first.first().cloned(), "the first is lit");
    key(&mut rt, rune::Key::Down);
    assert_eq!(lit(&rt), first.get(1).cloned(), "Down moves it");
    key(&mut rt, rune::Key::Up);
    key(&mut rt, rune::Key::Up);
    assert_eq!(lit(&rt), first.first().cloned(), "Up stops at the first");
    // Enter picks it: a chip, the list put away, the keyboard on to the message.
    type_words(&mut rt, "sloane");
    key(&mut rt, rune::Key::Enter);
    assert!(rt.find(&format!("forward-pick-{MIRA}")).is_some(), "a chip");
    assert!(teams_rune::testing::keys(&rt, "forward-option-").is_empty(), "no list with someone picked and nothing typed");
    assert!(rt.state.ui.forward_query.text.is_empty());
    assert!(rt.state.composer(Pane::Forward).edit.focused, "on to the message");
    assert_eq!(text_of(&rt, "forward-hint"), "Enter forwards, Shift+Enter breaks a line");
    // Picked chats are left out of the list.
    rt.update(|s, _| {
        s.composer_mut(Pane::Forward).edit.focused = false;
        s.ui.forward_query.focused = true;
    });
    settle(&mut rt);
    type_words(&mut rt, "sloane");
    assert!(rt.find(&format!("forward-option-{MIRA}")).is_none(), "not offered twice");
    // Backspace in the empty field takes the last pick back.
    for _ in 0..6 {
        key(&mut rt, rune::Key::Backspace);
    }
    assert!(rt.find(&format!("forward-pick-{MIRA}")).is_some(), "the words went first");
    key(&mut rt, rune::Key::Backspace);
    assert!(rt.find(&format!("forward-pick-{MIRA}")).is_none(), "then the pick");
}

#[test]
fn picked_chips_wrap_and_are_capped_with_their_faces() {
    let mut rt = forwarding();
    let chats: Vec<(String, String)> = {
        let model = rt.state.m.read();
        model.sidebar.folders.iter().flat_map(|f| f.chats.iter()).chain(model.sidebar.recent.iter()).map(|c| (c.id.clone(), c.title.clone())).take(8).collect()
    };
    assert!(chats.len() >= 6, "the fixtures' chats");
    rt.update(move |s, _| {
        for (id, title) in &chats {
            s.toggle_forward_target(id, title);
        }
        s.toggle_forward_target("19:fx-long@thread.v2", "A group whose name goes on for far longer than any chip has the room to show whole");
    });
    settle(&mut rt);
    let field = element(&rt, "forward-to");
    let chips: Vec<_> = rt.elements().into_iter().filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("forward-pick-"))).collect();
    assert_eq!(chips.len(), 9);
    for chip in &chips {
        assert!(chip.rect[0] >= field.rect[0] && chip.rect[0] + chip.rect[2] <= field.rect[0] + field.rect[2] + 0.5, "inside the field: {:?} {:?}", chip.rect, field.rect);
        assert!(chip.rect[2] <= 250.0, "its name capped: {:?}", chip.rect);
        assert!(chip.label.as_deref().is_some_and(|l| l.starts_with("Remove ")));
    }
    let lines: std::collections::BTreeSet<i32> = chips.iter().map(|c| c.rect[1] as i32).collect();
    assert!(lines.len() > 1, "they wrap onto more lines");
    // A press on one takes it back.
    let gone = chips[0].key.clone().unwrap_or_default();
    tap(&mut rt, &gone);
    settle(&mut rt);
    assert!(rt.find(&gone).is_none());
}

#[test]
fn the_forward_dialogs_note_box_is_bare() {
    let rt = forwarding();
    // (The chat's own box is under the dialog: the dialog's is the one
    // in its Message field.)
    let box_ = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("composer-box") && e.path.contains("forward-message")).unwrap_or_else(|| panic!("no box in the dialog's Message field"));
    assert_eq!((box_.radius, box_.fill.a), (0.0, 0.0), "no surface of its own");
    let field = element(&rt, "forward-message");
    assert!(box_.rect[0] >= field.rect[0] && box_.rect[2] <= field.rect[2], "the field is its frame");
    // The emoji button alone, at the right; no attach, GIF or Send.
    let emoji = rt.elements().into_iter().find(|e| e.path.contains("forward-message") && e.role == "button" && e.label.as_deref() == Some("Emoji")).unwrap_or_else(|| panic!("no emoji button in the dialog"));
    assert!(emoji.rect[0] > field.rect[0] + field.rect[2] / 2.0, "at the right: {:?}", emoji.rect);
    for gone in ["Attach files", "GIF", "Send"] {
        assert!(rt.elements().iter().all(|e| !(e.path.contains("forward-message") && e.role == "button" && e.label.as_deref() == Some(gone))), "{gone}");
    }
    // What is forwarded stands under it, headed by who it is from and when.
    let original = element(&rt, "forward-original");
    let words: Vec<String> = rt.elements().into_iter().filter(|e| e.path.starts_with(&format!("{}/", original.path))).filter_map(|e| e.text).collect();
    assert!(words.iter().any(|w| w == "Theo Hartley") && words.iter().any(|w| w.contains("revisit with the theme work")), "{words:?}");
}

#[test]
fn the_forward_emoji_picker_anchors_to_the_dialog_focuses_search_and_blocks_click_through() {
    let mut s = fixtures();
    s.m.write().me = teams_rune::testing::fixture_me();
    s.open(Pane::Main, DESIGN_REVIEW, None);
    if let Some(teams_rune::History::Known(messages)) = s.m.write().conv_mut(Pane::Main).map(|conv| &mut conv.history) {
        for message in messages.iter_mut().filter(|m| m.id == MINE_IN_REVIEW) {
            message.html = r#"<p><a href="https://larkspur.example/review">https://larkspur.example/review</a></p>"#.into();
        }
    }
    s.start_forward(Pane::Main, MINE_IN_REVIEW);
    let mut rt = runtime(s);
    settle(&mut rt);

    let forward_btn = element(&rt, "forward-emoji");
    let main_btn = element(&rt, "composer-emoji");
    tap(&mut rt, "forward-emoji");
    settle(&mut rt);

    let panel = element(&rt, "reaction-picker");
    assert!(
        panel.rect[0] > main_btn.rect[0] + 40.0 && panel.rect[0] + panel.rect[2] >= forward_btn.rect[0],
        "picker should anchor near forward-emoji ({:?}), not main composer-emoji ({:?}): panel {:?}",
        forward_btn.rect,
        main_btn.rect,
        panel.rect
    );
    assert!(rt.state.ui.reacts.picker.search.focused, "opening the picker focuses search");

    // Clicking the search field must keep focus there and must never activate
    // links inside the forwarded preview underneath.
    tap(&mut rt, "emoji-search");
    settle(&mut rt);
    assert!(rt.take_url_requests().is_empty(), "clicking emoji search must not open links underneath");
    assert!(rt.state.ui.reacts.picker.search.focused, "clicking emoji search keeps focus in search");

    type_words(&mut rt, "smi");
    assert_eq!(rt.state.ui.reacts.picker.search.text, "smi");

    // Escape closes only the picker, leaving the Forward dialog open.
    key(&mut rt, rune::Key::Escape);
    assert!(rt.find("reaction-picker").is_none());
    assert!(rt.find("forward-message-dialog").is_some());

    // Picking an emoji inserts it into the Forward composer and returns focus there.
    tap(&mut rt, "forward-emoji");
    settle(&mut rt);
    type_words(&mut rt, "smi");
    key(&mut rt, rune::Key::Enter);
    assert!(rt.find("reaction-picker").is_none());
    assert!(rt.find("forward-message-dialog").is_some());
    assert!(!rt.state.composer(Pane::Forward).text().is_empty());
    assert!(rt.state.composer(Pane::Forward).edit.focused);
}

#[test]
fn narrow_draft_previews_leave_room_for_their_actions() {
    for (scene, id, action) in [
        ("suggested-several", "suggestion-answers-to-lena", "suggestion-insert-to-lena"),
        ("suggested-draft", "suggestion-design-review-next-steps", "suggestion-insert-design-review-next-steps"),
        ("suggested-updated", "suggested-change-line", "suggested-change-act"),
    ] {
        let mut s = fixtures();
        let (_, make) = teams_rune::testing::scenes().iter().find(|(name, _)| *name == scene).expect("draft scene");
        make(&mut s);
        let mut rt = teams_rune::testing::runtime_sized(s, (720.0, 540.0));
        settle(&mut rt);
        let [x, _, width, _] = element(&rt, id).rect;
        let [left, _, _, _] = element(&rt, action).rect;
        assert!(width > 150.0 && x + width <= left, "{scene}: {x} + {width} must use the space before {left}");
    }
}

#[test]
fn cells_pasted_into_the_forward_note_are_words() {
    let mut rt = forwarding();
    let picture = rune::ClipboardImage::from_png(teams_rune::fixture_art::landscape("fx-cells", 8, 4)).expect("png");
    let cells = rune::ClipboardContent::new("Total 42").with_image(picture);
    rt.update_if(move |s, _| s.paste_into_composer_as(Pane::Forward, &cells, teams_rune::clipboard_image::Order::PictureFirst));
    assert_eq!(rt.state.composer(Pane::Forward).text(), "Total 42");
}
