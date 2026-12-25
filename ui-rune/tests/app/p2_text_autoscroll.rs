//! Middle-click autoscroll on the lists of selectable text, as the GPUI
//! app's (`autoscroll_on_middle_click` on the transcript, the text viewer
//! and an event's invitation): a middle drag scrolls each at Chromium's
//! speed, and a primary drag over their text still selects it.

use rune::{PointerButton, Runtime};
use teams_rune::scrollbar::Surface;
use teams_rune::testing::{self, element, settle, tap};
use teams_rune::{Pane, Teams};

const FRAME: f64 = 1.0 / 60.0;

fn offset(rt: &Runtime<Teams>, surface: Surface) -> f32 {
    rt.state.scroll_pos(surface).map_or(-1.0, |p| p.offset[1])
}

/// A middle press in the middle of `key`'s element, dragged `dy` points
/// and held there for half a second, then let go: how far the list moved.
fn middle_drag(rt: &mut Runtime<Teams>, surface: Surface, key: &str, dy: f32) -> f32 {
    let [x, y, w, h] = element(rt, key).rect;
    let (x, y) = (x + w / 2.0, y + h / 2.0);
    let before = offset(rt, surface);
    rt.pointer_move(x, y);
    rt.button_down(x, y, PointerButton::Middle);
    rt.frame(FRAME);
    assert!(rt.state.autoscrolling().is_some_and(|a| a.surface == surface), "{key}: a middle press anchors a session");
    for step in 1..=6 {
        rt.pointer_move(x, y + dy * step as f32 / 6.0);
        rt.frame(FRAME);
    }
    for _ in 0..30 {
        rt.frame(FRAME);
    }
    rt.button_up(x, y + dy, PointerButton::Middle);
    rt.frame(FRAME);
    assert!(rt.state.autoscrolling().is_none(), "{key}: a drag, over on release");
    offset(rt, surface) - before
}

/// A primary drag across the first text keyed `key` (or starting with it,
/// for `prefix`) under `within` that shows in `within`'s element: what it
/// selects.
fn drag_select(rt: &mut Runtime<Teams>, within: &str, key: &str, prefix: bool) -> Option<String> {
    let [_, top, _, h] = element(rt, within).rect;
    let named = |k: &str| if prefix { k.starts_with(key) } else { k == key };
    let found = rt.elements().into_iter().find(|e| {
        e.path.contains(within) && e.key.as_deref().is_some_and(named) && e.text.is_some() && e.rect[1] > top && e.rect[1] + e.rect[3] < top + h
    });
    let Some(r) = found.map(|e| e.rect) else { panic!("no {key} text shown in {within}") };
    let y = r[1] + r[3] / 2.0;
    rt.pointer_move(r[0] + 1.0, y);
    rt.pointer_down(r[0] + 1.0, y);
    rt.pointer_move(r[0] + r[2] - 1.0, y);
    rt.frame(FRAME);
    let selected = rt.selected_text();
    rt.pointer_up(r[0] + r[2] - 1.0, y);
    rt.frame(FRAME);
    selected
}

#[test]
fn a_middle_drag_scrolls_the_transcript_and_a_drag_over_its_text_still_selects() {
    let mut rt = testing::runtime(testing::showcase());
    settle(&mut rt);
    let surface = Surface::Transcript(Pane::Main);
    // Above the anchor: the list goes up, toward the older messages.
    let moved = middle_drag(&mut rt, surface, "transcript", -60.0);
    assert!(moved < -40.0, "it scrolled up: {moved}");
    settle(&mut rt);
    let selected = drag_select(&mut rt, "transcript", "b0.0", false);
    assert!(selected.is_some_and(|t| t.len() > 3), "the text selects");
}

#[test]
fn a_middle_drag_scrolls_the_text_viewer_and_a_drag_over_a_line_still_selects() {
    let mut s = teams_rune::viewers::scenes::shared();
    let text: String = (0..500).map(|i| format!("line number {i}\n")).collect();
    let lines = std::rc::Rc::new(text.lines().map(str::to_owned).collect());
    s.m.write().previews.insert(teams_rune::viewers::scenes::PLAN_URL, teams_rune::viewers::FilePreview::Text { text: std::rc::Rc::from(text), lines, truncated: false });
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    tap(&mut rt, &format!("file-{}-0", teams_rune::viewers::scenes::SHARED_MSG));
    settle(&mut rt);
    let moved = middle_drag(&mut rt, Surface::TextViewer, "text-viewer-lines", 60.0);
    assert!(moved > 40.0, "it scrolled down: {moved}");
    settle(&mut rt);
    let selected = drag_select(&mut rt, "text-viewer-lines", "t", false);
    assert!(selected.is_some_and(|t| t.starts_with("line number")), "the line selects");
    assert!(rt.state.ui.layers.text_viewer.is_some(), "still open");
}

#[test]
fn a_middle_drag_scrolls_an_events_invitation_and_a_drag_over_it_still_selects() {
    use teams_model::calendar::CalView;
    let mut rt = testing::runtime_sized(testing::calendar::shown(CalView::WorkWeek), (1200.0, 900.0));
    settle(&mut rt);
    let paragraphs: String = (1..=60).map(|i| format!("<p>Agenda item {i}.</p>")).collect();
    let detail: teams_core::api::models::GraphEvent =
        serde_json::from_value(serde_json::json!({ "id": "fx-ev-customer", "subject": "Customer call", "body": { "contentType": "html", "content": paragraphs } })).unwrap_or_default();
    rt.update(move |s, _| {
        s.on_event_detail(Ok(detail));
        let e = s.m.read().calendar.events.iter().find(|e| e.id == "fx-ev-customer").cloned();
        if let Some(e) = e {
            s.open_event(e);
        }
    });
    settle(&mut rt);
    let moved = middle_drag(&mut rt, Surface::EventBody, "ev-dlg-body", 60.0);
    assert!(moved > 40.0, "it scrolled down: {moved}");
    assert!(rt.state.ui.layers.event_modal.is_some(), "the dialog stays");
    settle(&mut rt);
    let selected = drag_select(&mut rt, "ev-dlg-body", "ev-body.", true);
    assert!(selected.is_some_and(|t| t.contains("Agenda item")), "the invitation's text selects");
}

/// The x of a point along `y` from `from` to `to` that a primary click
/// opens a link at (`on_link`), or opens none at.
fn probe_link(rt: &mut Runtime<Teams>, (from, to): (f32, f32), y: f32, on_link: bool) -> Option<f32> {
    let mut x = from;
    while x < to {
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        settle(rt);
        let opened = !rt.take_url_requests().is_empty();
        if opened == on_link {
            return Some(x);
        }
        // Past the click slop, so no two pair into a double click.
        x += 5.0;
    }
    None
}

#[test]
fn a_middle_press_beside_a_messages_link_scrolls_and_a_click_on_the_link_opens_it() {
    const MINE_LINK: &str = "1761577800000";
    let mut rt = testing::runtime(testing::showcase());
    let key = format!("m-{MINE_LINK}");
    rt.update(move |_, tx| tx.scroll_into_view(key.clone()));
    settle(&mut rt);
    let surface = Surface::Transcript(Pane::Main);
    let row = element(&rt, &format!("m-{MINE_LINK}")).path;
    let body = rt.elements().into_iter().find(|e| e.path.starts_with(&format!("{row}/")) && e.key.as_deref() == Some("b0.0")).map(|e| e.rect);
    let Some([bx, by, bw, bh]) = body else { panic!("the message's text") };
    let y = by + bh / 2.0;
    let span = (bx + 2.0, bx + bw - 2.0);
    let Some(on) = probe_link(&mut rt, span, y, true) else { panic!("no link in the text") };
    let Some(off) = probe_link(&mut rt, span, y, false) else { panic!("no words beside the link") };

    // A middle click on the link opens it and leaves no session.
    rt.pointer_move(on, y);
    rt.frame(FRAME);
    rt.button_down(on, y, PointerButton::Middle);
    rt.frame(FRAME);
    rt.button_up(on, y, PointerButton::Middle);
    rt.frame(FRAME);
    assert_eq!(rt.take_url_requests(), ["https://example.com/build/42".to_owned()]);
    assert!(rt.state.autoscrolling().is_none(), "a link's click starts no autoscroll");

    // A middle click on its words beside the link opens nothing and stays
    // on, sticky, as on the rest of the list; the next press ends it.
    rt.pointer_move(off, y);
    rt.frame(FRAME);
    rt.button_down(off, y, PointerButton::Middle);
    rt.frame(FRAME);
    assert!(rt.state.autoscrolling().is_some_and(|a| a.surface == surface), "the press beside the link anchors a session");
    rt.button_up(off, y, PointerButton::Middle);
    rt.frame(FRAME);
    assert!(rt.take_url_requests().is_empty());
    assert!(rt.state.autoscrolling().is_some_and(|a| !a.held()), "a click stays on");
    rt.button_down(off, y, PointerButton::Middle);
    rt.button_up(off, y, PointerButton::Middle);
    rt.frame(FRAME);
    assert!(rt.state.autoscrolling().is_none(), "the next press ends it");
    assert!(rt.take_url_requests().is_empty());

    // Held there and dragged, it scrolls the transcript.
    let before = offset(&rt, surface);
    rt.pointer_move(off, y);
    rt.button_down(off, y, PointerButton::Middle);
    rt.frame(FRAME);
    for step in 1..=6 {
        rt.pointer_move(off, y - 60.0 * step as f32 / 6.0);
        rt.frame(FRAME);
    }
    for _ in 0..30 {
        rt.frame(FRAME);
    }
    rt.button_up(off, y - 60.0, PointerButton::Middle);
    rt.frame(FRAME);
    assert!(offset(&rt, surface) - before < -40.0, "it scrolled up: {}", offset(&rt, surface) - before);
    assert!(rt.state.autoscrolling().is_none(), "a drag, over on release");
}

#[test]
fn closing_the_viewer_ends_its_sticky_autoscroll() {
    let mut rt = testing::runtime(teams_rune::viewers::scenes::shared());
    settle(&mut rt);
    tap(&mut rt, &format!("file-{}-0", teams_rune::viewers::scenes::SHARED_MSG));
    settle(&mut rt);
    let [x, y, w, h] = element(&rt, "text-viewer-lines").rect;
    let (x, y) = (x + w / 2.0, y + h / 2.0);
    rt.pointer_move(x, y);
    rt.button_down(x, y, PointerButton::Middle);
    rt.frame(FRAME);
    rt.button_up(x, y, PointerButton::Middle);
    rt.pointer_move(x, y + 60.0);
    rt.frame(FRAME);
    assert!(rt.state.autoscrolling().is_some_and(|a| !a.held()));
    testing::press(&mut rt, rune::Key::Escape, rune::Mods::default());
    assert!(rt.state.ui.layers.text_viewer.is_none());
    assert!(rt.state.autoscrolling().is_none());
}
