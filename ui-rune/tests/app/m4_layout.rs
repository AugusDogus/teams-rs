//! Bubbles laid out as the GPUI app lays them out, whatever they hold and
//! however narrow the transcript: our message that is only a quote is as
//! wide as its text (to the 560 pt cap) and its row as tall as it, and at
//! the window's smallest size every bubble stays inside the transcript (a
//! picture keeps its own size, as in the GPUI app).

use rune::{ElementInfo, Runtime};
use teams_rune::testing::{self, SHOWCASE, element, settle, showcase};
use teams_rune::{History, Pane, Teams};

/// The built elements of message `id`'s row.
fn row_elements(rt: &Runtime<Teams>, id: &str) -> Vec<ElementInfo> {
    let row = element(rt, &format!("m-{id}")).path;
    rt.elements().into_iter().filter(|e| e.path == row || e.path.starts_with(&format!("{row}/"))).collect()
}

/// Message `id`'s bubble: the largest of its row's elements with the
/// Kit's large corners (what it holds with them, a reply card or a link
/// card, is inside it).
fn bubble(rt: &Runtime<Teams>, id: &str) -> Option<[f32; 4]> {
    let lg = teams_rune::look::Look::current().kit.radius.lg;
    row_elements(rt, id).into_iter().filter(|e| e.radius == lg).max_by(|a, b| (a.rect[2] * a.rect[3]).total_cmp(&(b.rect[2] * b.rect[3]))).map(|e| e.rect)
}

fn reveal(rt: &mut Runtime<Teams>, id: &str) {
    let key = format!("m-{id}");
    rt.update(|_, tx| tx.scroll_into_view(key.clone()));
    settle(rt);
}

#[test]
fn consecutive_messages_share_the_sender_header() {
    let mut s = testing::fixtures();
    s.open(Pane::Main, testing::DESIGN_REVIEW, None);
    let message = |id: &str, iso: &str| serde_json::from_value(serde_json::json!({
        "id": id, "sender": "Lila Reyes", "sender_id": "fx-ana", "html": "<p>Hi</p>",
        "time": "16:00", "iso": iso, "from_me": false, "reactions": [], "images": []
    })).expect("message fixture");
    if let Some(conv) = s.m.write().panes[Pane::Main.ix()].conv.as_mut() {
        conv.history = History::Known(vec![
            message("1", "2026-10-27T16:00:00Z"),
            message("2", "2026-10-27T16:04:00Z"),
            message("3", "2026-10-27T16:15:00Z"),
            message("4", "2026-10-27T17:16:00Z"),
        ]);
    }
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    let has = |id, key| row_elements(&rt, id).iter().any(|e| e.key.as_deref() == Some(key));
    assert!(has("1", "hdr") && !has("2", "hdr") && !has("3", "hdr") && has("4", "hdr"));
    assert!(has("2", "run-time") && has("3", "run-time"));
}

#[test]
fn our_message_that_is_only_a_quote_is_as_wide_as_its_text() {
    // A quote holding one paragraph of three lines, with inline code and a
    // link, sent by us: nothing else in the bubble.
    let html = "<blockquote><p><strong>Lila Reyes</strong> wrote at the stand-up this morning:<br>\
                run <code>cargo test --workspace</code> before tagging the release<br>\
                and check <a href=\"https://example.com/build/42\">the nightly build</a> first</p></blockquote>";
    let message = serde_json::json!({
        "id": "1700000000000", "sender": "Theo Hartley", "sender_id": "fx-me", "html": html,
        "time": "Oct 27, 10:00 AM", "iso": "2025-10-27T15:00:00.000Z",
        "from_me": true, "reactions": [], "images": [],
    });
    let mut s = testing::fixtures();
    // T3 Code's t3-chat, whose bubble text and body text differ.
    s.m.write().prefs = serde_json::from_str(r#"{"theme":"Dark","dark_theme":"builtin:t3-chat:dark","own_bubbles":true}"#).unwrap_or_else(|e| panic!("{e}"));
    s.open(Pane::Main, testing::DESIGN_REVIEW, None);
    if let Some(conv) = s.m.write().panes[0].conv.as_mut() {
        conv.history = History::Known(vec![serde_json::from_value(message).expect("a message")]);
    }
    s.m.write().panes[0].rev += 1;
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    let bubble = bubble(&rt, "1700000000000").unwrap_or_else(|| panic!("no bubble"));
    let text = row_elements(&rt, "1700000000000").into_iter().find(|e| e.key.as_deref() == Some("b0.0")).map(|e| e.rect).unwrap_or_default();
    // Its three lines as written (a line is 22.6 pt), not a word a line.
    assert!(text[3] < 4.0 * 22.6, "three lines, not one per word: {text:?} in {bubble:?}");
    assert!(bubble[2] > 300.0 && bubble[2] <= 560.0, "as wide as its longest line, to the cap: {bubble:?}");
    // Inset by the bubble's 12 pt, the quote's 3 pt edge and 15 pt.
    assert!(text[0] >= bubble[0] + 12.0 + 3.0 + 15.0 - 0.5 && text[0] + text[2] <= bubble[0] + bubble[2], "{text:?} in {bubble:?}");
    let row = element(&rt, "m-1700000000000").rect;
    assert!(row[1] + row[3] >= bubble[1] + bubble[3] - 0.5, "the row holds the bubble: {row:?} {bubble:?}");
    // The quote's text in the quote's own colour (stepped back from the
    // body's, `quotes.rs`), not our bubble's.
    let look = teams_rune::look::Look::current();
    let color = row_elements(&rt, "1700000000000").into_iter().find(|e| e.key.as_deref() == Some("b0.0")).and_then(|e| e.text_color);
    assert_eq!(color, Some(look.quote_ink()));
    assert_ne!(look.quote_ink(), look.message_text, "the two differ in this theme");
}

#[test]
fn at_the_smallest_window_every_bubble_stays_inside_the_transcript() {
    let mut s = showcase();
    // The user's sidebar width, in the GPUI app's smallest window.
    s.ui.shell.pane.set_width(338.0);
    let size = testing::min_size().unwrap_or((720.0, 480.0));
    let mut rt = testing::runtime_sized(s, size);
    settle(&mut rt);
    let ids: Vec<String> = rt.state.m.read().panes[0].conv.as_ref().map(|c| c.messages().iter().map(|m| m.id.clone()).collect()).unwrap_or_default();
    assert_eq!(rt.state.open_id(Pane::Main).as_deref(), Some(SHOWCASE));
    let mut checked = 0;
    for id in &ids {
        // A picture keeps its size (380 pt at most), as the GPUI app's does.
        if rt.state.m.read().panes[0].conv.as_ref().is_some_and(|c| c.messages().iter().any(|m| m.id == *id && !m.images.is_empty())) {
            continue;
        }
        reveal(&mut rt, id);
        let view = element(&rt, "transcript").rect;
        let Some(b) = bubble(&rt, id) else { continue };
        checked += 1;
        assert!(b[0] >= view[0] - 0.5 && b[0] + b[2] <= view[0] + view[2] + 0.5, "m-{id}'s bubble {b:?} in the transcript {view:?}");
        // Its first text inside it too, our own included.
        if let Some(text) = row_elements(&rt, id).into_iter().find(|e| e.key.as_deref() == Some("b0.0")) {
            let r = text.rect;
            assert!(r[0] >= b[0] - 0.5 && r[0] + r[2] <= b[0] + b[2] + 0.5, "m-{id}'s text {r:?} in its bubble {b:?}");
        }
    }
    assert!(checked >= 7, "most of the showcase has bubbles: {checked}");
}
