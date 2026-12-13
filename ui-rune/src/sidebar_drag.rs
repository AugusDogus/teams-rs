//! Dragging in the sidebar, as the GPUI app's (`DraggedChat` and
//! `DraggedSection` in `src/ui/sidebar.rs`, `drop_chat` and `drop_section`
//! in `src/ui/app/folders.rs`): a chat filed under one of the user's
//! sections drags onto another section's chat (before it when dragged up
//! the list, after it when dragged down), onto a section's header (to its
//! top), or onto Recent, its header or a row (out of its section); a
//! section's header drags above or below another's. The row under the
//! pointer says where it would go, an accent edge on the side it would land
//! or lit as under the pointer, and the dragged row's name follows the
//! pointer. Letting go goes through the folder service (`folders.rs`),
//! behind the write gate: the live copy moves the row at once and reads the
//! sidebar again, an observer's or an offline window's holds it with the
//! notice and nothing moves.

use rune::{Cx, Drag, El, Phase, Tx, el, row};
use teams_model::{ChatDrop, SideRow};

use crate::look::{self, Look};
use crate::sidebar_rows::side_row_key;
use crate::state::Teams;

/// Recent's section key: a chat dropped on it leaves its section.
const RECENT: &str = "__recent";

/// How far a press may wander, in points, before it is a drag.
const SLOP: f32 = 4.0;

/// Attached to each eligible row so picking a child also finds its drop target.
pub(super) struct DropRow(pub String);

/// A sidebar row being dragged.
#[derive(Clone, Debug, PartialEq)]
pub struct SideDrag {
    pub what: Dragged,
    /// Its row's key in the list (`c-…`, `h-…`).
    pub key: String,
    /// Its name, on the label that follows the pointer.
    pub label: String,
    /// How far the pointer has gone since the press, in window points.
    pub moved: (f32, f32),
    /// Past a click's few points: a drag, which a release drops.
    pub dragging: bool,
    /// The row the pointer is over, by key, while dragging.
    pub over: Option<String>,
}

/// What is being dragged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Dragged {
    /// A chat filed under one of the user's sections.
    Chat { id: String },
    /// One of the user's sections, by its header.
    Section { key: String },
}

/// Where a drag let go on a row goes.
#[derive(Clone, Debug, PartialEq)]
pub enum SideDrop {
    Chat(ChatDrop),
    /// Section `key` takes `onto`'s place.
    Section { key: String, onto: String },
}

/// What the row under a drag draws (the GPUI app's `drag_over` looks).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DropMark {
    /// An accent edge along its top: it goes before this row.
    Before,
    /// Along its bottom: after it.
    After,
    /// Lit as under the pointer: to this section's top, or out of
    /// sections.
    Lit,
}

/// One of the user's own sections (the built-in ones' keys start `__`).
pub fn user_section(key: &str) -> bool {
    !key.starts_with("__")
}

impl Teams {
    /// The section row `ix` of the list sits under, if any (none while
    /// the list is filtered: no headers).
    pub fn section_at(&self, ix: usize) -> Option<String> {
        let rows = &self.m.read().sidebar.rows;
        rows[..ix.min(rows.len())].iter().rev().find_map(|r| match r {
            SideRow::Section { key, .. } => Some(key.clone()),
            _ => None,
        })
    }

    /// The gesture on a row that drags (`what`, keyed `key`, named
    /// `label`): a press notes it, a move past a click's slop drags it,
    /// and a release over a row that takes it drops it there.
    pub(super) fn drag_side_row(&mut self, what: &Dragged, key: &str, label: &str, d: &Drag, tx: &mut Tx) {
        match d.phase {
            Phase::Down => {
                self.ui.side_drag = Some(SideDrag { what: what.clone(), key: key.to_owned(), label: label.to_owned(), moved: (0.0, 0.0), dragging: false, over: None });
            }
            Phase::Move => {
                let Some(drag) = self.ui.side_drag.as_mut() else { return };
                drag.moved = (d.dx, d.dy);
                drag.dragging |= d.dx * d.dx + d.dy * d.dy > SLOP * SLOP;
                if drag.dragging {
                    // Rune captures hover on the source. Pick the presented row
                    // under the pointer even when the list has been scrolled.
                    let [x, y] = d.window_point();
                    tx.element_at_in("sidebar-rows", x, y, |s: &mut Teams, hit, _| {
                        if let Some(drag) = &mut s.ui.side_drag {
                            drag.over = hit.and_then(|p| p.data::<DropRow>().map(|row| row.0.clone()));
                        }
                    });
                }
            }
            Phase::Up => {
                let Some(drag) = self.ui.side_drag.take() else { return };
                if d.cancelled() || !drag.dragging {
                    return;
                }
                // The release can be over a different row from the last move.
                let [x, y] = d.window_point();
                tx.element_at_in("sidebar-rows", x, y, move |s: &mut Teams, hit, _| {
                    let Some(hit) = hit else { return };
                    let Some(row) = hit.data::<DropRow>() else { return };
                    let Some((drop, _)) = s.side_drop_on(&drag, &row.0) else { return };
                    match (drop, &drag.what) {
                        (SideDrop::Chat(drop), Dragged::Chat { id }) => s.drop_chat(id, drop),
                        (SideDrop::Section { key, onto }, _) => s.drop_section(&key, &onto),
                        (SideDrop::Chat(_), Dragged::Section { .. }) => {}
                    }
                });
            }
        }
    }

    /// Where `drag` let go on row `target` goes, and how that row looks
    /// meanwhile; none where it doesn't take it (the GPUI app's rules: a
    /// section onto another of the user's; a chat onto a chat in one of
    /// the user's sections, a section's header or Recent).
    pub fn side_drop_on(&self, drag: &SideDrag, target: &str) -> Option<(SideDrop, DropMark)> {
        let rows = &self.m.read().sidebar.rows;
        let from = rows.iter().position(|r| side_row_key(r) == drag.key)?;
        let ix = rows.iter().position(|r| side_row_key(r) == target)?;
        let edge = if from < ix { DropMark::After } else { DropMark::Before };
        match (&drag.what, &rows[ix]) {
            (Dragged::Section { key }, SideRow::Section { key: onto, .. }) if user_section(onto) && key != onto => {
                Some((SideDrop::Section { key: key.clone(), onto: onto.clone() }, edge))
            }
            (Dragged::Chat { .. }, SideRow::Section { key: onto, .. }) if onto == RECENT => Some((SideDrop::Chat(ChatDrop::OutOfSections), DropMark::Lit)),
            (Dragged::Chat { .. }, SideRow::Section { key: onto, .. }) if user_section(onto) => Some((SideDrop::Chat(ChatDrop::SectionTop(onto.clone())), DropMark::Lit)),
            (Dragged::Chat { id }, SideRow::Conv(chat)) if chat.id != *id => match self.section_at(ix)?.as_str() {
                RECENT => Some((SideDrop::Chat(ChatDrop::OutOfSections), DropMark::Lit)),
                section if user_section(section) => {
                    Some((SideDrop::Chat(ChatDrop::OnChat { section: section.to_owned(), chat: chat.id.clone(), after: from < ix }), edge))
                }
                _ => None,
            },
            _ => None,
        }
    }

    /// How row `key` looks under the drag, if one is over it.
    pub fn drop_mark(&self, key: &str) -> Option<DropMark> {
        let drag = self.ui.side_drag.as_ref().filter(|d| d.dragging && d.over.as_deref() == Some(key))?;
        self.side_drop_on(drag, key).map(|(_, mark)| mark)
    }
}

/// `row` (a row's own drawn box) with what a drag over it draws: an
/// accent edge along its top or bottom, or the row lit.
pub fn marked(row: El, mark: Option<DropMark>, t: &Look) -> El {
    let edge = |top: bool| el().key("drop-edge").h(2.0).radius(1.0).fill(t.accent).pin(Some(0.0), top.then_some(0.0), Some(0.0), (!top).then_some(0.0));
    match mark {
        None => row,
        Some(DropMark::Before) => row.child(edge(true)),
        Some(DropMark::After) => row.child(edge(false)),
        Some(DropMark::Lit) => row.fill(t.row_hover),
    }
}

/// The dragged row's name in a pill, carried with the pointer where the
/// row was picked up (the GPUI app's `DragGhost`), while dragging.
pub fn ghost(s: &Teams, cx: &mut Cx<Teams>) -> Option<El> {
    let drag = s.ui.side_drag.as_ref().filter(|d| d.dragging)?;
    let [x, y, ..] = cx.window_layout(&format!("sidebar-rows/{}", drag.key))?;
    let t = Look::current();
    let k = &t.kit;
    // Lifted as the kit's `SidebarRow` is while it is dragged: opaque, the
    // pressed wash over the sidebar's ground, on the raised elevation.
    let pill = row()
        .key("side-drag-ghost")
        .px(10.0)
        .py(6.0)
        .radius(k.radius.md)
        .fill(k.on(k.c.pressed, t.sidebar))
        .child(t.name(&drag.label).font(look::LABEL).color(t.text))
        .pin(Some(x + drag.moved.0), Some(y + drag.moved.1), None, None)
        .inert();
    Some(k.elevate(pill, &k.elevation.raised))
}
