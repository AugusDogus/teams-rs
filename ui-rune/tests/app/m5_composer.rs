//! The composer, offline on the synthetic fixtures: what the client would
//! answer is fed through the named methods the network calls (`on_sent`,
//! `on_edited`). A send shows a pending row at once; one the client
//! refuses gives the box its text back and says why; one that fails offers
//! Retry and holds the next send back until it is retried or given up;
//! drafts and staged pictures stay with their chat across switches; Up in
//! an empty box edits our last message, an edit leaving staged files for
//! the next message and coming back to the box when it fails; Backspace
//! after a chip edits the chip; the plain box draws no chips; a pasted
//! picture is staged with its token at the caret; Escape lets a reply go;
//! a delete goes at once; a `:` opens no picker; a picker the caret has
//! left puts nothing in. An observer's send outside the notes chat is
//! caught before anything changes.

use rune::{ClipboardContent, ClipboardImage, Key, Mods, Runtime};
use teams_core::api::models::MessagesPage;
use teams_core::api::{Mode, Refused};
use teams_core::realtime::{PushKind, PushMessage, TrouterEvent};
use teams_rune::testing::{self, DESIGN_REVIEW, art, element, fixture_me, fixtures, press, settle, tap};
use teams_rune::composer::Context;
use teams_rune::{Pane, PickerItem, Teams};

const MIRA: &str = "19:fx-me_fx-mira@unq.gbl.spaces";
/// Our newest message in the design review.
const MINE_IN_REVIEW: &str = "1793184720027";

const SHIFT: Mods = Mods { shift: true, cmd: false, alt: false, ctrl: false, logo: false };

/// The fixtures signed in, the design review's people named, `chat` open
/// with its composer focused, its sends judged as the live copy's (the
/// client's answers fed in by hand).
fn composing(chat: &str) -> Runtime<Teams> {
    let mut s = fixtures();
    s.svc.offline_mode = Mode::Live;
    s.m.write().me = fixture_me();
    for (id, name) in [("fx-lena", "Clara Whitmore"), ("fx-sam", "Felix Calder"), ("fx-mira", "Sloane Avery")] {
        s.m.write().sidebar.names.insert(id.to_owned(), name.to_owned());
    }
    s.open(Pane::Main, chat, None);
    s.focus_composer(Pane::Main);
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    rt
}

/// Where the others have read to is known, as in a chat with receipts:
/// a message on its way says Sending there (the GPUI app's
/// `pending_receipt`).
fn with_receipts(rt: &mut Runtime<Teams>) {
    rt.update(|s, _| {
        if let Some(conv) = s.m.write().panes[Pane::Main.ix()].conv.as_mut() {
            conv.reads.until = Some(0);
        }
    });
}

fn typed(rt: &mut Runtime<Teams>, text: &str) {
    for c in text.chars() {
        press(rt, Key::Text(c.to_string()), Mods::default());
    }
}

fn text(rt: &Runtime<Teams>) -> String {
    rt.state.composer(Pane::Main).edit.text.clone()
}

fn messages(rt: &Runtime<Teams>) -> Vec<teams_model::MessageVm> {
    rt.state.m.read().panes[Pane::Main.ix()].conv.as_ref().map(|c| c.messages().to_vec()).unwrap_or_default()
}

fn pending(rt: &Runtime<Teams>) -> Option<String> {
    messages(rt).into_iter().find(|m| m.pending).map(|m| m.id)
}

fn hint(rt: &Runtime<Teams>) -> String {
    element(rt, "composer-hint").text.unwrap_or_default()
}

/// The receipt label under the message keyed `m-<id>`.
fn receipt_under(rt: &Runtime<Teams>, id: &str) -> Option<String> {
    let row = element(rt, &format!("m-{id}")).path;
    let receipt = rt.elements().into_iter().find(|e| e.path.starts_with(&row) && e.key.as_deref() == Some("receipt"))?;
    rt.elements().into_iter().filter(|e| e.path.starts_with(&receipt.path)).find_map(|e| e.text)
}

#[test]
fn enter_sends_shift_enter_breaks_the_line_and_the_send_shows_a_pending_row() {
    let mut rt = composing(DESIGN_REVIEW);
    with_receipts(&mut rt);
    typed(&mut rt, "first");
    press(&mut rt, Key::Enter, SHIFT);
    typed(&mut rt, "second");
    assert_eq!(text(&rt), "first\nsecond", "Shift+Enter breaks the line");
    // No "Enter to send" line beside the tools: the send button's tip
    // says it (the GPUI app took the line out).
    assert!(element(&rt, "composer-hint").text.unwrap_or_default().is_empty());
    let before = messages(&rt).len();
    press(&mut rt, Key::Enter, Mods::default());
    settle(&mut rt);
    assert_eq!(text(&rt), "", "the box empties");
    let after = messages(&rt);
    assert_eq!(after.len(), before + 1);
    let row = after.last().cloned().unwrap_or_else(|| panic!("no row"));
    assert!(row.pending && row.from_me, "ours, on its way");
    assert!(row.html.contains("first") && row.html.contains("second"), "as the markdown sends: {}", row.html);
    assert_eq!(receipt_under(&rt, &row.id).as_deref(), Some("Sending"));
    assert!(rt.state.composer(Pane::Main).sending.is_some());
    // The service's copy settles it: the next page brings ours.
    rt.update_if(|s, _| s.on_sent(Pane::Main, &row.id, Ok(DESIGN_REVIEW.to_owned())));
    assert!(rt.state.composer(Pane::Main).sending.is_none());
}

/// A message of ours in the design review as the push channel brings it.
fn pushed_mine(id: i64, html: &str) -> TrouterEvent {
    let message = PushMessage {
        id: id.to_string(),
        sender_name: "Theo Hartley".to_owned(),
        sender_mri: "8:orgid:fx-me".to_owned(),
        content: html.to_owned(),
        message_type: "RichText/Html".to_owned(),
        mentions: Vec::new(),
        reply_to: None,
    };
    TrouterEvent { conversation_id: DESIGN_REVIEW.to_owned(), kind: PushKind::Message(message) }
}

/// A page of the design review holding these messages of ours.
fn page_of_mine(ids: &[(i64, &str)]) -> MessagesPage {
    let messages: Vec<serde_json::Value> = ids
        .iter()
        .map(|(id, html)| {
            serde_json::json!({
                "id": id.to_string(), "type": "Message", "messagetype": "RichText/Html",
                "from": "https://x/v1/users/ME/contacts/8:orgid:fx-me", "imdisplayname": "Theo Hartley",
                "content": html, "composetime": "2026-10-30T10:00:00.000Z"
            })
        })
        .collect();
    MessagesPage { messages: serde_json::from_value(serde_json::Value::Array(messages)).unwrap_or_else(|e| panic!("{e}")), sync_state: None, backward_link: None }
}

fn drawn(rt: &Runtime<Teams>, id: &str) -> bool {
    rt.elements().iter().any(|e| e.key.as_deref() == Some(format!("m-{id}").as_str()))
}

#[test]
fn a_sent_message_is_drawn_once_when_its_copy_is_pushed_before_the_page_lands() {
    let mut rt = composing(DESIGN_REVIEW);
    typed(&mut rt, "only once");
    press(&mut rt, Key::Enter, Mods::default());
    settle(&mut rt);
    let row = pending(&rt).unwrap_or_else(|| panic!("no pending row"));
    let shown = messages(&rt).len();
    // The service answers the send, and its push comes before the page
    // asked for then: the copy stands where the pending row did.
    let copy = chrono::Utc::now().timestamp_millis() + 200;
    let id = row.clone();
    rt.update_if(move |s, _| s.on_sent(Pane::Main, &id, Ok(DESIGN_REVIEW.to_owned())));
    rt.update_if(move |s, _| s.on_pushes(vec![pushed_mine(copy, "<p>only once</p>")]));
    settle(&mut rt);
    let after = messages(&rt);
    assert_eq!(after.len(), shown, "one row for the one message");
    assert!(pending(&rt).is_none(), "the pending row is gone as its copy comes");
    assert_eq!(after.last().map(|m| m.id.clone()), Some(copy.to_string()));
    assert!(drawn(&rt, &copy.to_string()) && !drawn(&rt, &row), "and it is drawn once");
    // The page changes nothing.
    rt.update_if(move |s, _| s.on_page(Pane::Main, DESIGN_REVIEW, false, Ok(page_of_mine(&[(copy, "<p>only once</p>")]))));
    settle(&mut rt);
    assert_eq!(messages(&rt).iter().filter(|m| m.html.contains("only once")).count(), 1);
}

#[test]
fn a_copy_pushed_while_the_send_is_on_its_way_is_drawn_once_too() {
    let mut rt = composing(DESIGN_REVIEW);
    typed(&mut rt, "early echo");
    press(&mut rt, Key::Enter, Mods::default());
    settle(&mut rt);
    let row = pending(&rt).unwrap_or_else(|| panic!("no pending row"));
    let shown = messages(&rt).len();
    let copy = chrono::Utc::now().timestamp_millis() + 200;
    rt.update_if(move |s, _| s.on_pushes(vec![pushed_mine(copy, "<p>early echo</p>")]));
    settle(&mut rt);
    assert_eq!(messages(&rt).len(), shown);
    assert!(pending(&rt).is_none());
    // An edit of that message pushed later takes no other row's place.
    let id = row.clone();
    rt.update_if(move |s, _| s.on_sent(Pane::Main, &id, Ok(DESIGN_REVIEW.to_owned())));
    rt.update(|s, _| s.focus_composer(Pane::Main));
    typed(&mut rt, "second");
    press(&mut rt, Key::Enter, Mods::default());
    settle(&mut rt);
    let second = pending(&rt).unwrap_or_else(|| panic!("the second message is pending"));
    rt.update_if(move |s, _| s.on_pushes(vec![pushed_mine(copy, "<p>early echo, edited</p>")]));
    // And a page that has only the first leaves the second waiting for
    // its own copy.
    rt.update_if(move |s, _| s.on_page(Pane::Main, DESIGN_REVIEW, false, Ok(page_of_mine(&[(copy, "<p>early echo</p>")]))));
    settle(&mut rt);
    assert_eq!(pending(&rt).as_deref(), Some(second.as_str()), "the second is still on its way");
    assert_eq!(messages(&rt).iter().filter(|m| m.html.contains("early echo")).count(), 1);
}

#[test]
fn the_sends_answer_drops_its_row_where_its_copy_took_another_rows_place() {
    let mut rt = composing(DESIGN_REVIEW);
    // A first message, answered, its copy not yet here.
    typed(&mut rt, "first");
    press(&mut rt, Key::Enter, Mods::default());
    settle(&mut rt);
    let first = pending(&rt).unwrap_or_else(|| panic!("no pending row"));
    let id = first.clone();
    rt.update_if(move |s, _| s.on_sent(Pane::Main, &id, Ok(DESIGN_REVIEW.to_owned())));
    rt.update(|s, _| s.focus_composer(Pane::Main));
    typed(&mut rt, "second");
    press(&mut rt, Key::Enter, Mods::default());
    settle(&mut rt);
    let shown = messages(&rt).len();
    let second = messages(&rt).iter().rev().find(|m| m.pending).map(|m| m.id.clone()).unwrap_or_else(|| panic!("no second row"));
    assert_ne!(first, second);
    // The second's copy is pushed first: it takes the oldest row's place,
    // and the send's answer, naming the copy, drops the second's own row.
    let now = chrono::Utc::now().timestamp_millis();
    let (copy_1, copy_2) = (now + 200, now + 400);
    rt.update_if(move |s, _| s.on_pushes(vec![pushed_mine(copy_2, "<p>second</p>")]));
    let id = second.clone();
    rt.update(move |s, _| s.settle_sent(Pane::Main, &id, &copy_2.to_string()));
    settle(&mut rt);
    assert_eq!(messages(&rt).len(), shown - 1, "the first's copy is still to come");
    assert!(pending(&rt).is_none());
    rt.update_if(move |s, _| s.on_page(Pane::Main, DESIGN_REVIEW, false, Ok(page_of_mine(&[(copy_1, "<p>first</p>"), (copy_2, "<p>second</p>")]))));
    settle(&mut rt);
    let after = messages(&rt);
    assert_eq!(after.len(), shown, "each message once");
    assert_eq!(after.iter().rev().take(2).map(|m| m.id.clone()).collect::<Vec<_>>(), vec![copy_2.to_string(), copy_1.to_string()]);
}

#[test]
fn a_send_the_client_refuses_keeps_the_text_and_says_why() {
    let mut rt = composing(DESIGN_REVIEW);
    typed(&mut rt, "not for this chat");
    press(&mut rt, Key::Enter, Mods::default());
    let id = pending(&rt).unwrap_or_else(|| panic!("no pending row"));
    let refused = Refused { what: "sending a message", conv: Some(DESIGN_REVIEW.to_owned()), canary: false };
    rt.update_if(move |s, _| s.on_sent(Pane::Main, &id, Err(refused.into())));
    settle(&mut rt);
    assert_eq!(text(&rt), "not for this chat", "the text is back in the box");
    assert!(pending(&rt).is_none(), "and its row gone");
    assert!(hint(&rt).starts_with("Read-only copy"), "the box says why: {}", hint(&rt));
    assert_eq!(rt.state.m.read().compose.drafts.get(DESIGN_REVIEW), Some("not for this chat"), "and it is the chat's draft again");
}

#[test]
fn a_send_that_fails_offers_retry_and_its_row_says_not_sent() {
    let mut rt = composing(DESIGN_REVIEW);
    with_receipts(&mut rt);
    typed(&mut rt, "flaky");
    press(&mut rt, Key::Enter, Mods::default());
    let id = pending(&rt).unwrap_or_else(|| panic!("no pending row"));
    let failed = id.clone();
    rt.update_if(move |s, _| s.on_sent(Pane::Main, &failed, Err(anyhow::anyhow!("message send returned 503"))));
    settle(&mut rt);
    assert!(element(&rt, "toast-text").text.unwrap_or_default().starts_with("Send failed"));
    assert!(rt.find("toast-retry").is_some(), "Retry is offered");
    assert_eq!(receipt_under(&rt, &id).as_deref(), Some("Not sent"));
    // Waiting doesn't take it away while it offers Retry.
    for _ in 0..600 {
        rt.frame(1.0 / 60.0);
    }
    assert!(rt.find("toast-retry").is_some());
    tap(&mut rt, "toast-retry");
    assert!(rt.find("toast").is_none(), "Retry sends it again");
    assert_eq!(receipt_under(&rt, &id).as_deref(), Some("Sending"));
}

#[test]
fn a_draft_and_its_staged_picture_stay_with_their_chat_across_switches() {
    let mut rt = composing(DESIGN_REVIEW);
    typed(&mut rt, "half a thought");
    rt.paste_content(ClipboardContent::new("").with_image(ClipboardImage::from_png(art::portrait("fx-paste", 32)).unwrap_or_else(|| panic!("a png"))));
    settle(&mut rt);
    assert_eq!(text(&rt), "half a thought[image 1]");
    tap(&mut rt, &format!("c-{MIRA}"));
    settle(&mut rt);
    assert_eq!(rt.state.open_id(Pane::Main).as_deref(), Some(MIRA));
    assert_eq!(text(&rt), "", "the other chat's box is its own");
    assert!(rt.state.composer(Pane::Main).staged.is_empty());
    typed(&mut rt, "for Sloane");
    tap(&mut rt, &format!("c-{DESIGN_REVIEW}"));
    settle(&mut rt);
    assert_eq!(text(&rt), "half a thought[image 1]", "the draft is back");
    assert_eq!(rt.state.composer(Pane::Main).staged.images.len(), 1, "and its picture");
    tap(&mut rt, &format!("c-{MIRA}"));
    settle(&mut rt);
    assert_eq!(text(&rt), "for Sloane");
}

#[test]
fn drafts_saved_by_the_gpui_app_are_read_at_start_and_never_written_here() {
    let mut s = fixtures();
    s.m.write().compose.drafts = teams_model::drafts::Drafts::new([(MIRA.to_owned(), "from yesterday".to_owned())].into());
    s.open(Pane::Main, MIRA, None);
    s.focus_composer(Pane::Main);
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    assert_eq!(text(&rt), "from yesterday", "the draft is in the box");
    typed(&mut rt, " and today");
    assert_eq!(rt.state.m.read().compose.drafts.get(MIRA), Some("from yesterday and today"), "kept as it is typed");
    // Not the live copy: persisting writes nothing, so the change is still
    // this window's alone.
    rt.update(|s, _| s.persist_drafts());
    assert!(rt.state.m.read().compose.drafts.is_dirty());
}

#[test]
fn up_in_an_empty_box_edits_our_last_message() {
    let mut rt = composing(DESIGN_REVIEW);
    press(&mut rt, Key::Up, Mods::default());
    settle(&mut rt);
    let c = rt.state.composer(Pane::Main);
    assert!(matches!(&c.context, Context::Edit(e) if e.id == MINE_IN_REVIEW), "our newest message is being edited");
    let ours = messages(&rt).into_iter().find(|m| m.id == MINE_IN_REVIEW).unwrap_or_else(|| panic!("ours"));
    assert_eq!(text(&rt), teams_core::util::message_markdown(&ours.html));
    assert!(rt.find("compose-context").is_some(), "the bar says so");
    // With text in the box, Up is the editor's.
    let mut rt = composing(DESIGN_REVIEW);
    typed(&mut rt, "x");
    press(&mut rt, Key::Up, Mods::default());
    assert!(matches!(rt.state.composer(Pane::Main).context, Context::New));
    // Escape lets the edit go, the box empty again.
    let mut rt = composing(DESIGN_REVIEW);
    press(&mut rt, Key::Up, Mods::default());
    press(&mut rt, Key::Escape, Mods::default());
    assert!(matches!(rt.state.composer(Pane::Main).context, Context::New));
    assert_eq!(text(&rt), "");
}

#[test]
fn a_picked_person_is_a_chip_that_backspace_trims_then_takes_out() {
    let mut rt = composing(DESIGN_REVIEW);
    typed(&mut rt, "hi @cl");
    let picker = rt.state.composer(Pane::Main).picker.clone().unwrap_or_else(|| panic!("the picker opens"));
    assert_eq!(picker.items, vec![PickerItem::Person { id: "fx-lena".into(), name: "Clara Whitmore".into() }]);
    assert!(rt.find(&format!("{}-option-fx-lena", teams_rune::composer::mentions_key(Pane::Main))).is_some(), "and is drawn");
    press(&mut rt, Key::Enter, Mods::default());
    assert_eq!(text(&rt), "hi @Clara Whitmore ", "Enter puts her in");
    assert!(rt.state.composer(Pane::Main).picker.is_none());
    let pills: Vec<_> = rt.state.composer(Pane::Main).edit.pills().map(|(r, id)| (r, id.to_owned())).collect();
    assert_eq!(pills, vec![(3..18, "mention:8:orgid:fx-lena".to_owned())], "drawn as a chip");
    press(&mut rt, Key::Backspace, Mods::default());
    assert_eq!(text(&rt), "hi @Clara Whitmore", "the space first");
    press(&mut rt, Key::Backspace, Mods::default());
    assert_eq!(text(&rt), "hi @Clara", "then the name to its first word");
    let pills: Vec<_> = rt.state.composer(Pane::Main).edit.pills().map(|(r, _)| r).collect();
    assert_eq!(pills, vec![3..9], "still a chip, for her");
    press(&mut rt, Key::Backspace, Mods::default());
    assert_eq!(text(&rt), "hi ", "then the chip");
    // Sent, a chip is a mention.
    typed(&mut rt, "@fe");
    press(&mut rt, Key::Tab, Mods::default());
    press(&mut rt, Key::Enter, Mods::default());
    let row = messages(&rt).into_iter().find(|m| m.pending).unwrap_or_else(|| panic!("sent"));
    assert!(row.html.contains("Felix Calder"), "{}", row.html);
}

#[test]
fn the_plain_box_draws_no_chips_and_the_rich_one_does() {
    let mut rt = composing(DESIGN_REVIEW);
    typed(&mut rt, "@sl");
    press(&mut rt, Key::Enter, Mods::default());
    assert_eq!(rt.state.composer(Pane::Main).edit.pills().count(), 1);
    rt.update(|s, _| s.set_composer_rich_text(false));
    settle(&mut rt);
    assert_eq!(rt.state.composer(Pane::Main).edit.pills().count(), 0, "plain: no chips");
    assert_eq!(text(&rt), "@Sloane Avery ", "the text as it was");
    typed(&mut rt, "**bold**");
    assert_eq!(rt.state.composer(Pane::Main).edit.pills().count(), 0);
    rt.update(|s, _| s.set_composer_rich_text(true));
    settle(&mut rt);
    assert_eq!(rt.state.composer(Pane::Main).edit.pills().count(), 1, "rich again: the chip is back");
    // Plain or not, she is mentioned when it goes.
    rt.update(|s, _| s.set_composer_rich_text(false));
    press(&mut rt, Key::Enter, Mods::default());
    let row = messages(&rt).into_iter().find(|m| m.pending).unwrap_or_else(|| panic!("sent"));
    assert!(row.html.contains("Sloane Avery") && row.html.contains("<strong>bold</strong>"), "{}", row.html);
}

#[test]
fn a_draft_groups_files_and_reply_go_to_the_group_it_becomes() {
    const MADE: &str = "19:fx_made@thread.v2";
    let mut s = fixtures();
    let file = std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/threads-19_fx_showcase_thread_v2.json"));
    s.open(Pane::Main, DESIGN_REVIEW, None);
    s.stage_files(Pane::Main, std::slice::from_ref(&file));
    s.start_reply(Pane::Main, MINE_IN_REVIEW);
    s.open(Pane::Main, MIRA, None);
    s.draft_became(DESIGN_REVIEW, MADE);
    s.open(Pane::Main, MADE, None);
    assert_eq!(s.composer(Pane::Main).staged.files.len(), 1);
    assert!(matches!(s.composer(Pane::Main).context, Context::Reply(_)));
}

#[test]
fn a_pasted_picture_is_staged_with_its_token_at_the_caret() {
    let mut rt = composing(DESIGN_REVIEW);
    typed(&mut rt, "look ");
    rt.paste_content(ClipboardContent::new("").with_image(ClipboardImage::from_png(art::portrait("fx-paste", 48)).unwrap_or_else(|| panic!("a png"))));
    rt.state.m.read().media.wait_decoding();
    settle(&mut rt);
    let c = rt.state.composer(Pane::Main);
    assert_eq!(c.staged.images.len(), 1);
    assert_eq!(c.staged.images[0].dims, Some((48.0, 48.0)));
    assert_eq!(text(&rt), "look [image 1]");
    assert!(rt.find("staged-img-0").is_some(), "its thumbnail is drawn");
    // Backspace after its chip takes it out, picture and all.
    press(&mut rt, Key::Backspace, Mods::default());
    assert!(rt.state.composer(Pane::Main).staged.is_empty());
    assert_eq!(text(&rt), "look");
    // Text with markup comes in as markdown.
    rt.paste_content(ClipboardContent::new("see docs").with_html("<p>see <a href=\"https://x.dev\">docs</a></p>"));
    settle(&mut rt);
    assert_eq!(text(&rt), "looksee [docs](https://x.dev)");
}

#[test]
fn a_pasted_picture_goes_with_the_message_and_its_row_draws_it() {
    let mut rt = composing(DESIGN_REVIEW);
    rt.paste_content(ClipboardContent::new("").with_image(ClipboardImage::from_png(art::landscape("fx-paste", 60, 30)).unwrap_or_else(|| panic!("a png"))));
    settle(&mut rt);
    press(&mut rt, Key::Enter, Mods::default());
    rt.state.m.read().media.wait_decoding();
    settle(&mut rt);
    let row = messages(&rt).into_iter().find(|m| m.pending).unwrap_or_else(|| panic!("sent"));
    assert_eq!(row.images.len(), 1);
    assert_eq!((row.images[0].w, row.images[0].h), (Some(60.0), Some(30.0)));
    assert!(rt.state.composer(Pane::Main).staged.is_empty());
}

#[test]
fn escape_lets_a_reply_go_and_an_empty_edit_confirms_deletion() {
    let mut rt = composing(DESIGN_REVIEW);
    let theirs = messages(&rt).into_iter().rev().find(|m| !m.from_me).map(|m| m.id).unwrap_or_default();
    rt.update(move |s, _| s.start_reply(Pane::Main, &theirs));
    settle(&mut rt);
    assert!(rt.find("compose-context").is_some(), "the reply's bar");
    typed(&mut rt, "agreed");
    press(&mut rt, Key::Escape, Mods::default());
    assert!(rt.find("compose-context").is_none(), "Escape lets the reply go");
    assert_eq!(text(&rt), "agreed", "the text stays");

    rt.update(|s, _| s.delete_own_message(Pane::Main, MINE_IN_REVIEW));
    settle(&mut rt);
    assert!(!messages(&rt).iter().any(|m| m.id == MINE_IN_REVIEW), "it goes at once, as the GPUI app's");
    assert!(rt.find("compose-context").is_none(), "no bar asks first");
    // Someone else's isn't ours to delete.
    let theirs = messages(&rt).into_iter().rev().find(|m| !m.from_me).map(|m| m.id).unwrap_or_default();
    let count = messages(&rt).len();
    rt.update(move |s, _| s.delete_own_message(Pane::Main, &theirs));
    assert_eq!(messages(&rt).len(), count);
    // An edit emptied out and sent asks before deleting its message.
    let mut rt = composing(DESIGN_REVIEW);
    press(&mut rt, Key::Up, Mods::default());
    rt.update(|s, _| s.composer_mut(Pane::Main).set_text(""));
    press(&mut rt, Key::Enter, Mods::default());
    settle(&mut rt);
    assert!(rt.find("delete-confirm-dialog").is_some());
    rt.repeat_key(rune::KeyEvent { key: Key::Enter, mods: Mods::default() });
    settle(&mut rt);
    assert!(rt.find("delete-confirm-dialog").is_some(), "holding Enter must not delete the message");
    press(&mut rt, Key::Escape, Mods::default());
    settle(&mut rt);
    assert!(messages(&rt).iter().any(|m| m.id == MINE_IN_REVIEW));
    assert!(matches!(rt.state.composer(Pane::Main).context, Context::Edit(_)));
    press(&mut rt, Key::Enter, Mods::default());
    settle(&mut rt);
    press(&mut rt, Key::Enter, Mods::default());
    settle(&mut rt);
    assert!(!messages(&rt).iter().any(|m| m.id == MINE_IN_REVIEW));
    assert!(matches!(rt.state.composer(Pane::Main).context, Context::New));
}

#[test]
fn a_colon_lists_matches_and_a_custom_emojis_name_stays_text() {
    use teams_core::api::models::{EmojiCatalog, EmojiCategory, Emoticon};
    let mut rt = composing(MIRA);
    let parrot = Emoticon { id: "partyparrot;fx-doc".into(), shortcuts: vec!["partyparrot".into()], ..Emoticon::default() };
    rt.update(move |s, _| {
        assert!(s.on_custom_emoji(Ok(EmojiCatalog { categories: vec![EmojiCategory { emoticons: vec![parrot], ..EmojiCategory::default() }] })));
    });
    typed(&mut rt, "yay :partyparrot");
    assert!(rt.state.composer(Pane::Main).picker.is_some(), "the custom emoji is offered for its name");
    press(&mut rt, Key::Tab, Mods::default());
    typed(&mut rt, " see :done");
    press(&mut rt, Key::Escape, Mods::default());
    assert_eq!(text(&rt), "yay :partyparrot: see :done");
    assert_eq!(rt.state.composer(Pane::Main).edit.pills().count(), 0, "and draws no chip for :name:");
    press(&mut rt, Key::Enter, Mods::default());
    let row = pending(&rt).and_then(|id| messages(&rt).into_iter().find(|m| m.id == id)).unwrap_or_else(|| panic!("Enter sent it"));
    assert!(row.html.contains("see :done"), "{}", row.html);
    let went = match &rt.state.composer(Pane::Main).sending {
        Some(teams_rune::Sending::Message { outgoing, .. }) => outgoing.html.clone(),
        _ => String::new(),
    };
    assert!(went.contains("CustomEmoji") && went.contains("partyparrot;fx-doc"), "the custom emoji goes as its picture: {went}");
}

#[test]
fn a_picker_the_caret_has_left_puts_nothing_in() {
    let mut rt = composing(DESIGN_REVIEW);
    typed(&mut rt, "hi  world");
    for _ in 0..6 {
        press(&mut rt, Key::Left, Mods::default());
    }
    typed(&mut rt, "@cl");
    assert_eq!(text(&rt), "hi @cl world");
    assert!(rt.state.composer(Pane::Main).picker.is_some(), "the picker for @cl");
    // The caret goes to the end, no text changing, and Enter is the box's.
    press(&mut rt, Key::End, Mods::default());
    press(&mut rt, Key::Enter, Mods::default());
    assert!(rt.state.composer(Pane::Main).picker.is_none(), "it closed");
    let row = pending(&rt).and_then(|id| messages(&rt).into_iter().find(|m| m.id == id)).unwrap_or_else(|| panic!("Enter was the box's: it sent"));
    assert!(row.html.contains("hi @cl world") && !row.html.contains("Clara"), "nobody put in, nothing lost: {}", row.html);
}

#[test]
fn an_observers_send_outside_the_notes_chat_is_caught_before_anything_changes() {
    // Offline, writes are judged as an observer's client judges them.
    let mut s = fixtures();
    s.m.write().me = fixture_me();
    s.open(Pane::Main, DESIGN_REVIEW, None);
    s.focus_composer(Pane::Main);
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    let before = messages(&rt).len();
    typed(&mut rt, "not for this chat");
    press(&mut rt, Key::Enter, Mods::default());
    settle(&mut rt);
    assert_eq!(text(&rt), "not for this chat", "the text stays");
    assert_eq!(messages(&rt).len(), before, "no pending row");
    assert!(rt.state.composer(Pane::Main).sending.is_none());
    assert!(hint(&rt).starts_with("Read-only copy"), "the box says why: {}", hint(&rt));
    assert_eq!(rt.state.m.read().compose.drafts.get(DESIGN_REVIEW), Some("not for this chat"), "and the draft is kept");
    // The notes chat takes it.
    rt.update(|s, tx| s.select(Pane::Main, testing::NOTES, tx));
    settle(&mut rt);
    typed(&mut rt, "a note");
    press(&mut rt, Key::Enter, Mods::default());
    assert!(pending(&rt).is_some(), "the notes chat's send goes");
    assert_eq!(text(&rt), "");
}

#[test]
fn a_failed_send_is_kept_until_retried_or_given_up() {
    let mut rt = composing(DESIGN_REVIEW);
    typed(&mut rt, "flaky");
    press(&mut rt, Key::Enter, Mods::default());
    let failed = pending(&rt).unwrap_or_else(|| panic!("no pending row"));
    let id = failed.clone();
    rt.update_if(move |s, _| s.on_sent(Pane::Main, &id, Err(anyhow::anyhow!("message send returned 503"))));
    // Another send waits: the box keeps it and says why.
    typed(&mut rt, "next");
    press(&mut rt, Key::Enter, Mods::default());
    settle(&mut rt);
    assert_eq!(text(&rt), "next");
    assert_eq!(messages(&rt).iter().filter(|m| m.pending).count(), 1, "only the failed one pending");
    assert!(hint(&rt).starts_with("Your last message wasn't sent"), "{}", hint(&rt));
    // A page with a message of ours sent since (from elsewhere) leaves the
    // failed row in place, Not sent.
    let newer = chrono::Utc::now().timestamp_millis() + 600_000;
    let page = MessagesPage {
        messages: serde_json::from_value(serde_json::json!([{
            "id": newer.to_string(), "type": "Message", "messagetype": "RichText/Html",
            "from": "https://x/v1/users/ME/contacts/8:orgid:fx-me", "imdisplayname": "Theo Hartley",
            "content": "<p>from my phone</p>", "composetime": "2026-10-30T10:00:00.000Z"
        }]))
        .unwrap_or_else(|e| panic!("{e}")),
        sync_state: None,
        backward_link: None,
    };
    rt.update_if(move |s, _| s.on_page(Pane::Main, DESIGN_REVIEW, false, Ok(page)));
    settle(&mut rt);
    assert!(messages(&rt).iter().any(|m| m.id == failed), "the failed row stays");
    assert_eq!(receipt_under(&rt, &failed).as_deref(), Some("Not sent"));
    assert!(rt.find("toast-retry").is_some());
    // Retried, it goes; once it has, the next one goes too.
    tap(&mut rt, "toast-retry");
    assert!(!hint(&rt).starts_with("Your last message wasn't sent"));
    let id = failed.clone();
    rt.update_if(move |s, _| s.on_sent(Pane::Main, &id, Ok(DESIGN_REVIEW.to_owned())));
    rt.update(|s, _| s.focus_composer(Pane::Main));
    press(&mut rt, Key::Enter, Mods::default());
    assert_eq!(text(&rt), "", "sent");
}

#[test]
fn an_edit_leaves_staged_files_for_the_next_message_and_comes_back_when_it_fails() {
    let mut rt = composing(DESIGN_REVIEW);
    let file = std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/threads-19_fx_showcase_thread_v2.json"));
    rt.update(move |s, _| s.stage_files(Pane::Main, std::slice::from_ref(&file)));
    settle(&mut rt);
    assert_eq!(rt.state.composer(Pane::Main).staged.files.len(), 1);
    press(&mut rt, Key::Up, Mods::default());
    assert!(matches!(rt.state.composer(Pane::Main).context, Context::Edit(_)), "Up edits our last message");
    rt.update(|s, _| s.composer_mut(Pane::Main).set_text("reworded"));
    press(&mut rt, Key::Enter, Mods::default());
    settle(&mut rt);
    let c = rt.state.composer(Pane::Main);
    assert!(matches!(c.sending, Some(teams_rune::Sending::Edit { .. })), "the edit went, files and all not refusing it");
    assert_eq!(c.staged.files.len(), 1, "the file stays staged for the next message");
    assert!(rt.find("staged-file-0").is_some());
    // The edit fails: it is back in the box, to send again.
    rt.update_if(|s, _| s.on_edited(Pane::Main, MINE_IN_REVIEW, Err(anyhow::anyhow!("edit returned 503"))));
    settle(&mut rt);
    assert_eq!(text(&rt), "reworded");
    assert!(matches!(&rt.state.composer(Pane::Main).context, Context::Edit(e) if e.id == MINE_IN_REVIEW));
    assert_eq!(rt.state.composer(Pane::Main).staged.files.len(), 1, "the file still staged, once");
    assert!(element(&rt, "toast-text").text.unwrap_or_default().starts_with("Edit failed"));

    // An observer's edit in the notes chat goes, a staged file (which it
    // couldn't send) left out of it.
    let mut s = testing::notes();
    s.focus_composer(Pane::Main);
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    let file = std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/threads-19_fx_showcase_thread_v2.json"));
    rt.update(move |s, _| s.stage_files(Pane::Main, std::slice::from_ref(&file)));
    press(&mut rt, Key::Up, Mods::default());
    rt.update(|s, _| s.composer_mut(Pane::Main).set_text("reworded note"));
    press(&mut rt, Key::Enter, Mods::default());
    assert!(matches!(rt.state.composer(Pane::Main).sending, Some(teams_rune::Sending::Edit { .. })), "not refused for the file: {}", hint(&rt));
}

#[test]
fn a_draft_survives_the_edit_of_another_message() {
    let mut rt = composing(DESIGN_REVIEW);
    typed(&mut rt, "half a thought");
    rt.update(|s, _| {
        s.start_edit(Pane::Main, MINE_IN_REVIEW);
        s.composer_mut(Pane::Main).set_text("reworded");
        assert!(!s.send_now(Pane::Main));
    });
    rt.update_if(|s, _| s.on_edited(Pane::Main, MINE_IN_REVIEW, Ok(())));
    assert_eq!(text(&rt), "half a thought");
    rt.update(|s, _| s.open(Pane::Main, MIRA, None));
    rt.update(|s, _| s.open(Pane::Main, DESIGN_REVIEW, None));
    assert_eq!(text(&rt), "half a thought");
}

#[test]
fn cancelling_an_edit_restores_the_whole_draft() {
    let mut rt = composing(DESIGN_REVIEW);
    rt.paste_content(ClipboardContent::new("@Sloane Avery look "));
    rt.paste_content(ClipboardContent::new("").with_image(ClipboardImage::from_png(art::portrait("fx-paste", 32)).expect("png")));
    settle(&mut rt);
    let before = text(&rt);
    rt.update(|s, _| s.start_edit(Pane::Main, MINE_IN_REVIEW));
    press(&mut rt, Key::Escape, Mods::default());
    let c = rt.state.composer(Pane::Main);
    assert_eq!(c.edit.text, before);
    assert_eq!(c.staged.images.len(), 1);
    assert!(c.mentions.iter().any(|m| m.mri == "8:orgid:fx-mira"));
}

#[test]
fn an_edit_that_fails_in_the_background_is_not_lost() {
    let mut rt = composing(DESIGN_REVIEW);
    rt.update(|s, _| {
        s.start_edit(Pane::Main, MINE_IN_REVIEW);
        s.composer_mut(Pane::Main).set_text("reworded");
        s.send_now(Pane::Main);
        s.open(Pane::Main, MIRA, None);
    });
    rt.update_if(|s, _| s.on_edited(Pane::Main, MINE_IN_REVIEW, Err(anyhow::anyhow!("503"))));
    let model = rt.state.m.read();
    assert!(model.compose.message_stash.entries.entries().iter().any(|e| e.text == "reworded"));
}

#[test]
fn escape_takes_a_staged_pictures_token_with_it() {
    let mut rt = composing(DESIGN_REVIEW);
    typed(&mut rt, "look ");
    rt.paste_content(ClipboardContent::new("").with_image(ClipboardImage::from_png(art::portrait("fx-paste", 32)).expect("png")));
    settle(&mut rt);
    press(&mut rt, Key::Escape, Mods::default());
    assert!(rt.state.composer(Pane::Main).staged.is_empty());
    assert_eq!(text(&rt).trim(), "look");
}

#[test]
fn a_restored_draft_never_sends_a_token_with_no_picture() {
    let mut s = fixtures();
    s.svc.offline_mode = Mode::Live;
    s.m.write().compose.drafts = teams_model::drafts::Drafts::new([(MIRA.to_owned(), "look [image 1]".to_owned())].into());
    s.open(Pane::Main, MIRA, None);
    assert!(s.send_now(Pane::Main));
    let m = s.m.read();
    let row = m.panes[Pane::Main.ix()].conv.as_ref().unwrap().messages().iter().find(|m| m.pending).unwrap();
    assert!(!row.html.contains("[image"), "{}", row.html);
}

#[test]
fn picking_a_namesake_mentions_the_one_picked_last() {
    let mut rt = composing(DESIGN_REVIEW);
    rt.update(|s, _| { s.m.write().sidebar.names.insert("fx-sam".into(), "Clara Whitmore".into()); });
    for id in ["fx-lena", "fx-sam"] {
        rt.update(|s, _| s.composer_mut(Pane::Main).set_text(""));
        typed(&mut rt, "@Clara");
        rt.update(move |s, _| s.pick_mention(Pane::Main, id));
    }
    rt.update(|s, _| assert!(s.send_now(Pane::Main)));
    let Some(teams_rune::Sending::Message { outgoing, .. }) = &rt.state.composer(Pane::Main).sending else { panic!("not sent") };
    assert!(outgoing.mentions.as_deref().is_some_and(|m| m.contains("fx-sam")));
}

#[test]
fn a_reply_begun_from_an_edit_keeps_the_draft() {
    let mut rt = composing(DESIGN_REVIEW);
    typed(&mut rt, "half a thought");
    rt.update(|s, _| {
        s.start_edit(Pane::Main, MINE_IN_REVIEW);
        s.start_reply(Pane::Main, MINE_IN_REVIEW);
    });
    assert!(matches!(rt.state.composer(Pane::Main).context, Context::Reply(_)));
    assert_eq!(text(&rt), "half a thought");
}

#[test]
fn leaving_while_an_edit_is_on_its_way_keeps_the_draft_and_its_files() {
    let mut rt = composing(DESIGN_REVIEW);
    typed(&mut rt, "half a thought");
    let file = std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/threads-19_fx_showcase_thread_v2.json"));
    rt.update(move |s, _| s.stage_files(Pane::Main, std::slice::from_ref(&file)));
    settle(&mut rt);
    rt.update(|s, _| {
        s.start_edit(Pane::Main, MINE_IN_REVIEW);
        s.composer_mut(Pane::Main).set_text("reworded");
        s.send_now(Pane::Main);
        s.open(Pane::Main, MIRA, None);
        s.open(Pane::Main, DESIGN_REVIEW, None);
    });
    rt.update_if(|s, _| s.on_edited(Pane::Main, MINE_IN_REVIEW, Ok(())));
    assert_eq!(text(&rt), "half a thought");
    assert_eq!(rt.state.composer(Pane::Main).staged.files.len(), 1);
}

#[test]
fn another_edit_begun_while_one_is_on_its_way_is_left_alone() {
    let mut rt = composing(DESIGN_REVIEW);
    typed(&mut rt, "half a thought");
    rt.update(|s, _| {
        s.start_edit(Pane::Main, MINE_IN_REVIEW);
        s.composer_mut(Pane::Main).set_text("reworded");
        s.send_now(Pane::Main);
        s.start_edit(Pane::Main, MINE_IN_REVIEW);
        s.composer_mut(Pane::Main).set_text("reworded again");
    });
    rt.update_if(|s, _| s.on_edited(Pane::Main, MINE_IN_REVIEW, Ok(())));
    assert_eq!(text(&rt), "reworded again");
    press(&mut rt, Key::Escape, Mods::default());
    assert_eq!(text(&rt), "half a thought");
}

/// A picture dropped on the box while an edit is on its way stays there,
/// after the draft, however the edit ends.
#[test]
fn a_picture_dropped_while_an_edit_is_on_its_way_joins_the_draft() {
    let dir = tempfile::tempdir().expect("a directory");
    let picture = dir.path().join("dropped.png");
    std::fs::write(&picture, art::portrait("fx-paste", 32)).expect("a picture");
    for failed in [false, true] {
        let mut rt = composing(DESIGN_REVIEW);
        typed(&mut rt, "half a thought");
        rt.update(|s, _| {
            s.start_edit(Pane::Main, MINE_IN_REVIEW);
            s.composer_mut(Pane::Main).set_text("reworded");
            s.send_now(Pane::Main);
            assert!(matches!(s.composer(Pane::Main).sending, Some(teams_rune::Sending::Edit { .. })));
        });
        // (The box takes no paste meanwhile.)
        rt.update(|s, _| s.stage_files(Pane::Main, std::slice::from_ref(&picture)));
        settle(&mut rt);
        let answer = if failed { Err(anyhow::anyhow!("503")) } else { Ok(()) };
        rt.update_if(|s, _| s.on_edited(Pane::Main, MINE_IN_REVIEW, answer));
        assert_eq!(text(&rt).trim_end(), "half a thought\n\n[image 1]", "failed: {failed}");
        assert_eq!(rt.state.composer(Pane::Main).staged.images.len(), 1);
        // The box is the draft's: what is typed is kept.
        rt.update(|s, _| s.open(Pane::Main, MIRA, None));
        assert!(rt.state.m.read().compose.drafts.get(DESIGN_REVIEW).is_some_and(|draft| draft.starts_with("half a thought")));
        assert_eq!(rt.state.m.read().compose.message_stash.entries.entries().iter().any(|e| e.text == "reworded"), failed);
    }
}

#[test]
fn an_edit_let_go_brings_back_no_token_without_its_picture() {
    let mut s = fixtures();
    s.m.write().compose.drafts = teams_model::drafts::Drafts::new([(DESIGN_REVIEW.to_owned(), "look [image 1]".to_owned())].into());
    s.open(Pane::Main, DESIGN_REVIEW, None);
    s.start_edit(Pane::Main, MINE_IN_REVIEW);
    s.cancel_compose_context(Pane::Main);
    assert_eq!(s.composer(Pane::Main).edit.text.trim(), "look");
}
