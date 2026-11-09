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
    let paragraphs: String = (1..=60).map(|i| format!("<p>Fixture agenda item {i}.</p>")).collect();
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
    assert!(selected.is_some_and(|t| t.contains("Fixture agenda item")), "the invitation's text selects");
}
