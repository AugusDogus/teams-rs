//! Dragging in the sidebar, offline over the synthetic fixtures: a chat in
//! one of the user's sections dragged onto another of its chats shows an
//! accent edge on the side it would land, onto Recent's header or one of
//! its rows lights it (out of its section), and its name follows the
//! pointer; a section's header dragged onto another's shows its side; a
//! chat in Recent doesn't drag. Letting go is a change on the folder
//! service, which the offline window holds with the notice: nothing moves.

use rune::Runtime;
use teams_model::{ChatDrop, FolderVm};
use teams_rune::testing::{self, DESIGN_REVIEW, INCIDENTS, channel, settle};
use teams_rune::{DropMark, Held, Pane, SideDrop, Teams};

const OPS_STANDUP: &str = "19:fx-ops-standup@thread.v2";
const MIRA: &str = "19:fx-me_fx-mira@unq.gbl.spaces";

fn shown(state: Teams) -> Runtime<Teams> {
    let mut rt = testing::runtime(state);
    settle(&mut rt);
    rt
}

/// Press on the row keyed `from` and drag it, past a click's slop, onto
/// the row keyed `onto`, a frame a step.
fn drag_onto(rt: &mut Runtime<Teams>, from: &str, onto: &str) {
    let (x, y) = rt.find(from).unwrap_or_else(|| panic!("no row {from}"));
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(1.0 / 60.0);
    move_onto(rt, (x, y), onto);
}

/// Carry a held press from `at` onto the row keyed `onto`.
fn move_onto(rt: &mut Runtime<Teams>, at: (f32, f32), onto: &str) -> (f32, f32) {
    let (tx, ty) = rt.find(onto).unwrap_or_else(|| panic!("no row {onto}"));
    for step in 1..=8 {
        let k = step as f32 / 8.0;
        rt.pointer_move(at.0 + (tx - at.0) * k, at.1 + 8.0 + (ty - at.1 - 8.0) * k);
        rt.frame(1.0 / 60.0);
    }
    rt.frame(1.0 / 60.0);
    (tx, ty)
}

fn chats_in(rt: &Runtime<Teams>, section: &str) -> Vec<String> {
    rt.state.m.read().sidebar.folders.iter().find(|f| f.id == section).map(|f| f.chats.iter().map(|c| c.id.clone()).collect()).unwrap_or_default()
}

/// Whether an element keyed `key` is built inside the row keyed `row`.
fn inside(rt: &Runtime<Teams>, row: &str, key: &str) -> bool {
    let Some(path) = rt.elements().into_iter().find(|e| e.key.as_deref() == Some(row)).map(|e| e.path) else { return false };
    rt.elements().into_iter().any(|e| e.key.as_deref() == Some(key) && e.path.starts_with(&format!("{path}/")))
}

fn drop_on(rt: &Runtime<Teams>, target: &str) -> Option<(SideDrop, DropMark)> {
    let drag = rt.state.ui.side_drag.clone()?;
    rt.state.side_drop_on(&drag, target)
}

#[test]
fn a_chat_dragged_onto_a_row_shows_where_it_goes_and_the_offline_window_holds_the_move() {
    let mut rt = shown(channel());
    let pinned = chats_in(&rt, "fx-pinned");
    assert_eq!(pinned, [DESIGN_REVIEW, OPS_STANDUP]);
    let (design, ops) = (format!("c-{DESIGN_REVIEW}"), format!("c-{OPS_STANDUP}"));
    drag_onto(&mut rt, &design, &ops);
    let drag = rt.state.ui.side_drag.clone().expect("a drag");
    assert!(drag.dragging && drag.over.as_deref() == Some(ops.as_str()), "{drag:?}");
    // Dragged down onto the next chat of its section: after it, an accent
    // edge along that row's foot.
    let after = ChatDrop::OnChat { section: "fx-pinned".to_owned(), chat: OPS_STANDUP.to_owned(), after: true };
    assert_eq!(drop_on(&rt, &ops), Some((SideDrop::Chat(after), DropMark::After)));
    assert!(inside(&rt, &ops, "drop-edge") && !inside(&rt, &design, "drop-edge"));
    // Its name follows the pointer.
    let ghost = testing::element(&rt, "side-drag-ghost");
    let label: Vec<String> = rt.elements().into_iter().filter(|e| e.path.starts_with(&format!("{}/", ghost.path))).filter_map(|e| e.text).collect();
    assert_eq!(label, ["Design review"]);

    // Onto Recent's header, and onto one of its chats: out of its section,
    // the row lit.
    let at = rt.find(&ops).expect("ops");
    let at = move_onto(&mut rt, at, "h-__recent");
    assert_eq!(drop_on(&rt, "h-__recent"), Some((SideDrop::Chat(ChatDrop::OutOfSections), DropMark::Lit)));
    assert_eq!(rt.state.drop_mark("h-__recent"), Some(DropMark::Lit));
    assert_eq!(rt.state.drop_mark(&ops), None, "the row it left shows nothing");
    let mira = format!("c-{MIRA}");
    let (x, y) = move_onto(&mut rt, at, &mira);
    assert_eq!(drop_on(&rt, &mira), Some((SideDrop::Chat(ChatDrop::OutOfSections), DropMark::Lit)));
    // A section's header takes it to its top.
    assert_eq!(drop_on(&rt, "h-fx-pinned").map(|(d, _)| d), Some(SideDrop::Chat(ChatDrop::SectionTop("fx-pinned".to_owned()))));

    // Let go: the offline window holds the change, and nothing moves or
    // opens.
    rt.pointer_up(x, y);
    settle(&mut rt);
    assert_eq!(rt.state.notice_text(), Some(Held::Offline.notice("Moving a chat").as_str()));
    assert_eq!(chats_in(&rt, "fx-pinned"), pinned);
    assert!(rt.state.ui.side_drag.is_none() && rt.find("side-drag-ghost").is_none());
    assert!(!inside(&rt, &mira, "drop-edge") && rt.state.drop_mark(&mira).is_none());
    assert_eq!(rt.state.open_id(Pane::Main).as_deref(), Some(INCIDENTS), "the release opened nothing");
}

#[test]
fn a_section_dragged_onto_another_shows_its_side_and_the_offline_window_holds_the_order() {
    let mut s = channel();
    s.m.write().sidebar.folders.push(FolderVm { id: "fx-later".to_owned(), name: "Later".to_owned(), chats: Vec::new() });
    s.refresh_sidebar();
    let mut rt = shown(s);
    drag_onto(&mut rt, "h-fx-later", "h-fx-pinned");
    // Dragged up onto the section above: before it, the edge along its top.
    assert_eq!(drop_on(&rt, "h-fx-pinned"), Some((SideDrop::Section { key: "fx-later".to_owned(), onto: "fx-pinned".to_owned() }, DropMark::Before)));
    assert!(inside(&rt, "h-fx-pinned", "drop-edge"));
    // A section takes no place among the chats, nor Recent's.
    assert_eq!(drop_on(&rt, &format!("c-{DESIGN_REVIEW}")), None);
    assert_eq!(drop_on(&rt, "h-__recent"), None);
    let (x, y) = rt.find("h-fx-pinned").expect("pinned");
    rt.pointer_up(x, y);
    settle(&mut rt);
    assert_eq!(rt.state.notice_text(), Some(Held::Offline.notice("Reordering sections").as_str()));
    let order: Vec<String> = rt.state.m.read().sidebar.folders.iter().map(|f| f.id.clone()).collect();
    assert_eq!(order, ["fx-pinned", "fx-later"], "as it was");
}

#[test]
fn a_chat_in_recent_and_a_click_drag_nothing() {
    let mut rt = shown(channel());
    // A Recent chat isn't in a section: pressing and moving it drags nothing.
    let mira = format!("c-{MIRA}");
    let (x, y) = rt.find(&mira).expect("mira");
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(1.0 / 60.0);
    move_onto(&mut rt, (x, y), &format!("c-{DESIGN_REVIEW}"));
    assert!(rt.state.ui.side_drag.is_none());
    rt.pointer_up(x, y);
    settle(&mut rt);
    // A click on a section's chat (no farther than a click wanders) is a
    // click: the chat opens, and no drag is left behind.
    rt.update(|s, _| s.ui.menus.notice = None);
    let design = format!("c-{DESIGN_REVIEW}");
    let (x, y) = rt.find(&design).expect("design review");
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(1.0 / 60.0);
    rt.pointer_move(x + 2.0, y + 1.0);
    rt.frame(1.0 / 60.0);
    rt.pointer_up(x + 2.0, y + 1.0);
    settle(&mut rt);
    assert_eq!(rt.state.open_id(Pane::Main).as_deref(), Some(DESIGN_REVIEW));
    assert!(rt.state.ui.side_drag.is_none() && rt.state.notice_text().is_none());
}

#[test]
fn the_ghost_rides_the_pointer_from_where_the_row_was_picked_up_in_a_scrolled_list() {
    // rune reads a virtual row where it draws (3fb959f), so the ghost
    // starts on its row however far the list is scrolled, and moves as the
    // pointer has.
    let mut rt = shown(testing::sidebar_of(60));
    let (x, y) = rt.find("sidebar").unwrap_or_else(|| panic!("no sidebar list"));
    for _ in 0..3 {
        rt.wheel(x, y, -200.0);
        rt.frame(1.0 / 60.0);
    }
    settle(&mut rt);
    let rows = testing::element(&rt, "sidebar-rows").rect;
    assert!(rows[1] < testing::element(&rt, "sidebar").rect[1] - 200.0, "scrolled: {rows:?}");
    // Two chats in view, the first dragged onto the second.
    let visible: Vec<String> = testing::keys(&rt, "c-").into_iter().filter(|k| rt.find(k).is_some_and(|(_, ky)| ky > 200.0 && ky < 600.0)).collect();
    let (from, onto) = (visible[0].clone(), visible[1].clone());
    let row = testing::element(&rt, &from).rect;
    let (sx, sy) = rt.find(&from).unwrap_or_default();
    drag_onto(&mut rt, &from, &onto);
    let ghost = testing::element(&rt, "side-drag-ghost").rect;
    let (px, py) = rt.pointer().unwrap_or_default();
    let want = (row[0] + px - sx, row[1] + py - sy);
    assert!((ghost[0] - want.0).abs() < 1.0 && (ghost[1] - want.1).abs() < 1.0, "the ghost at {ghost:?}, its row picked up at {row:?}, so {want:?}");
}
