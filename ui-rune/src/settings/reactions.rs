//! Quick reactions settings in Settings > General > Messages.
//!
//! Renders an interactive hover-bar-shaped dock of pinned reactions: 40pt
//! draggable tiles that live-reorder on a spring as you drag, click in place to
//! replace via the emoji picker, reveal a corner remove badge on hover, and
//! offer an inline `+` tile right in the bar (up to 8 reactions).

use anomaly_rune_ui::{Button, ButtonSize, ButtonTone};
use rune::{Cursor, Cx, Drag, El, Key, KeyEvent, Mods, Phase, Tx, col, el, icon, row, text};

use crate::icons;
use crate::layers::PickerFor;
use crate::look::{self, Look};
use crate::reactions::{chips::face_or_glyph, emoji_name};
use crate::state::{Pane, Teams};

/// Pinned tile geometry (fixed horizontal stride for jitter-free live reorder).
const TILE: f32 = 40.0;
const GHOST_TILE: f32 = 44.0;
const GAP: f32 = 6.0;
const STRIDE: f32 = TILE + GAP;
const REMOVE_SIDE: f32 = 16.0;
const DRAG_SLOP: f32 = 4.0;

const _: () = assert!(TILE >= 36.0 && GHOST_TILE >= TILE && STRIDE == TILE + GAP);

/// Active drag state for reordering a pinned quick reaction tile.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct PinDrag {
    pub key: String,
    pub origin_index: usize,
    pub current_index: usize,
    pub origin_pinned: Vec<String>,
    pub start_point: [f32; 2],
    pub pointer: [f32; 2],
    pub moved: (f32, f32),
    pub dragging: bool,
}

fn pin_tile_key(key: &str) -> String {
    format!("quick-react-pin-{key}")
}

impl Teams {
    fn drag_quick_pin(&mut self, key: &str, index: usize, d: &Drag, tx: &mut Tx) {
        match d.phase {
            Phase::Down => {
                let origin_pinned = self.m.read().prefs.quick_reactions_pinned.clone();
                let pt = d.window_point();
                self.ui.settings.pin_drag = Some(PinDrag {
                    key: key.to_owned(),
                    origin_index: index,
                    current_index: index,
                    origin_pinned,
                    start_point: pt,
                    pointer: pt,
                    moved: (0.0, 0.0),
                    dragging: false,
                });
            }
            Phase::Move => {
                let Some(drag) = self.ui.settings.pin_drag.as_mut() else { return };
                drag.moved = (d.dx, d.dy);
                drag.pointer = d.window_point();
                if !drag.dragging && d.dx * d.dx + d.dy * d.dy > DRAG_SLOP * DRAG_SLOP {
                    drag.dragging = true;
                    self.ui.settings.pin_hover = None;
                }
                if !drag.dragging {
                    return;
                }
                let len = {
                    let m = self.m.read();
                    m.emoji.quick(&m.prefs.quick_reactions_pinned).len()
                };
                if len <= 1 {
                    return;
                }
                let delta_slots = (d.dx / STRIDE).round() as isize;
                let target = (drag.origin_index as isize + delta_slots).clamp(0, (len - 1) as isize) as usize;
                let from = drag.current_index;
                if target != from {
                    drag.current_index = target;
                    if self.reorder_pinned_quick_reaction_live(from, target) {
                        tx.motion(Look::current().kit.motion.control);
                    }
                }
            }
            Phase::Up => {
                let Some(drag) = self.ui.settings.pin_drag.take() else { return };
                if d.cancelled() {
                    self.m.write().prefs.quick_reactions_pinned = drag.origin_pinned;
                    return;
                }
                if !drag.dragging {
                    // Tap without dragging: open the emoji picker anchored to this tile to replace it in place.
                    tx.instant();
                    let anchor = pin_tile_key(&drag.key);
                    self.open_reaction_picker(Pane::Main, PickerFor::QuickReaction(Some(drag.origin_index)), anchor);
                    return;
                }
                if drag.current_index != drag.origin_index {
                    self.prefs_changed();
                }
            }
        }
    }

    fn quick_pin_key(&mut self, key: &str, index: usize, can_remove: bool, ev: &KeyEvent, tx: &mut Tx) -> bool {
        if ev.mods != Mods::default() {
            return false;
        }
        match &ev.key {
            Key::Enter => {
                tx.instant();
                self.open_reaction_picker(Pane::Main, PickerFor::QuickReaction(Some(index)), pin_tile_key(key));
                true
            }
            Key::Text(s) if s == " " => {
                tx.instant();
                self.open_reaction_picker(Pane::Main, PickerFor::QuickReaction(Some(index)), pin_tile_key(key));
                true
            }
            Key::Left => {
                tx.motion(Look::current().kit.motion.control);
                self.move_pinned_quick_reaction(index, -1);
                true
            }
            Key::Right => {
                tx.motion(Look::current().kit.motion.control);
                self.move_pinned_quick_reaction(index, 1);
                true
            }
            Key::Delete | Key::Backspace if can_remove => {
                tx.instant();
                self.toggle_pinned_quick_reaction(key);
                true
            }
            _ => false,
        }
    }
}

/// Settings row for pinned quick reactions.
pub(super) fn rows(s: &Teams, t: &Look) -> Vec<El> {
    let p = t.paint();
    let pinned = s.quick_reactions();
    let has_custom = !s.m.read().prefs.quick_reactions_pinned.is_empty();
    let strip = interactive_bar(s, t, &pinned);
    let desc = format!(
        "Shown on message hover and in the message menu. Drag to reorder, click any reaction to replace it, or hover to remove (up to {}).",
        teams_model::emoji::MAX_QUICK_REACTIONS
    );
    let mut head = row()
        .w_full()
        .gap(12.0)
        .items_center()
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(text("Quick reactions").font(look::LABEL_STRONG).color(t.text))
                .child(text(desc).font(look::SMALL).color(t.secondary).wrap()),
        );
    if has_custom {
        let reset = Button::new("Reset")
            .tone(ButtonTone::GhostMuted)
            .size(ButtonSize::Small)
            .on_press(|s: &mut Teams, tx: &mut Tx| {
                tx.instant();
                s.reset_pinned_quick_reactions();
            })
            .build(p)
            .key("quick-react-reset");
        head = head.child(reset);
    }
    let list_row = col()
        .key("row-quick-reactions-list")
        .w_full()
        .padding(12.0)
        .gap(10.0)
        .child(head)
        .child(strip);
    vec![super::view::highlight(s, t, "row-quick-reactions-list", list_row)]
}

fn interactive_bar(s: &Teams, t: &Look, pinned: &[String]) -> El {
    let k = &t.kit;
    let m = s.m.read();
    let active_drag = s.ui.settings.pin_drag.as_ref().filter(|d| d.dragging);
    let hovered_key = s.ui.settings.pin_hover.as_deref();
    let picker_slot = s.ui.layers.reaction_picker.as_ref().and_then(|p| match p.target {
        PickerFor::QuickReaction(slot) => Some(slot),
        _ => None,
    });

    let mut bar = row()
        .key("quick-react-strip")
        .gap(GAP)
        .px(10.0)
        .py(8.0)
        .items_center()
        .flex_wrap()
        .radius(k.radius.lg)
        .fill(k.c.bg_base)
        .border(1.0, k.c.border_base);

    let can_remove = pinned.len() > 1;
    for (i, key) in pinned.iter().enumerate() {
        let being_dragged = active_drag.is_some_and(|d| d.key == *key);
        let is_hovered = active_drag.is_none() && hovered_key == Some(key.as_str());
        let is_picking = picker_slot == Some(Some(i));
        let tile_id = pin_tile_key(key);

        let drag_key = key.clone();
        let body = if being_dragged {
            // Soft drop-well showing where the dragged reaction will land.
            // Keep `on_drag` mounted so the active drag receives Move and Up.
            el()
                .size(TILE, TILE)
                .radius(k.radius.md)
                .fill(t.accent.alpha(0.10))
                .border(1.5, t.accent.alpha(0.45))
                .cursor(Cursor::Grabbing)
                .on_drag(move |s: &mut Teams, d: &mut Drag, tx: &mut Tx| {
                    s.drag_quick_pin(&drag_key, i, d, tx);
                })
        } else {
            let border_color = if is_picking {
                t.accent
            } else if is_hovered {
                t.accent.alpha(0.55)
            } else {
                k.c.border_base
            };
            let border_w = if is_picking { 1.5 } else { 1.0 };
            let fill = if is_hovered || is_picking {
                k.on(k.c.hover, k.c.layer_01)
            } else {
                k.c.layer_01
            };
            let key_key = key.clone();
            let name = emoji_name(key);
            col()
                .size(TILE, TILE)
                .center()
                .radius(k.radius.md)
                .fill(fill)
                .border(border_w, border_color)
                .cursor(if active_drag.is_some() { Cursor::Grabbing } else { Cursor::Grab })
                .role("button")
                .label(format!("{name} (position {})", i + 1))
                .help(format!("{name}: drag to reorder, click to replace"))
                .focusable(true)
                .keyboard_focus_only()
                .on_drag(move |s: &mut Teams, d: &mut Drag, tx: &mut Tx| {
                    s.drag_quick_pin(&drag_key, i, d, tx);
                })
                .on_key(move |s: &mut Teams, ev: &KeyEvent, tx: &mut Tx| {
                    s.quick_pin_key(&key_key, i, can_remove, ev, tx)
                })
                .child(face_or_glyph(key, 22.0, &m.emoji, &m.media, t.text))
        };

        let hover_key = key.clone();
        let mut wrapper = el()
            .key(tile_id)
            .size(TILE, TILE)
            .token_motion(k.motion.control)
            .on_hover_change(move |s: &mut Teams, inside, _| {
                if inside {
                    if s.ui.settings.pin_drag.as_ref().is_none_or(|d| !d.dragging) {
                        s.ui.settings.pin_hover = Some(hover_key.clone());
                    }
                } else if s.ui.settings.pin_hover.as_deref() == Some(hover_key.as_str()) {
                    s.ui.settings.pin_hover = None;
                }
            })
            .child(body);

        if is_hovered && can_remove {
            let remove_key = key.clone();
            let remove_label = format!("Remove {}", emoji_name(key));
            let badge = col()
                .key(format!("quick-react-remove-{i}"))
                .size(REMOVE_SIDE, REMOVE_SIDE)
                .center()
                .radius(REMOVE_SIDE / 2.0)
                .fill(k.c.layer_02)
                .border(1.0, k.c.border_base)
                .cursor(Cursor::Pointer)
                .role("button")
                .label(remove_label.clone())
                .help(remove_label)
                .on_press(move |s: &mut Teams, tx: &mut Tx| {
                    tx.instant();
                    s.ui.settings.pin_hover = None;
                    s.toggle_pinned_quick_reaction(&remove_key);
                })
                .child(icon(&icons::X, 10.0).color(t.secondary))
                .pin(None, Some(-5.0), Some(-5.0), None);
            wrapper = wrapper.child(badge);
        }

        bar = bar.child(wrapper);
    }

    if pinned.len() < teams_model::emoji::MAX_QUICK_REACTIONS {
        let picking_add = picker_slot == Some(None);
        let add_border = if picking_add { t.accent } else { k.c.border_muted };
        let add = col()
            .key("quick-react-add")
            .size(TILE, TILE)
            .center()
            .radius(k.radius.md)
            .fill(if picking_add { k.on(k.c.hover, k.c.bg_base) } else { k.c.bg_base })
            .border(if picking_add { 1.5 } else { 1.0 }, add_border)
            .cursor(Cursor::Pointer)
            .role("button")
            .label("Add pinned reaction")
            .help("Add pinned reaction")
            .focusable(true)
            .keyboard_focus_only()
            .press_on_return()
            .on_press(|s: &mut Teams, tx: &mut Tx| {
                tx.instant();
                s.open_reaction_picker(Pane::Main, PickerFor::QuickReaction(None), "quick-react-add".to_owned());
            })
            .child(icon(&icons::PLUS, 16.0).color(t.secondary));
        bar = bar.child(add);
    }

    row().w_full().child(bar)
}

/// Floating lifted tile following the pointer while dragging a pinned quick reaction.
pub fn ghost(s: &Teams, _cx: &mut Cx<Teams>) -> Option<El> {
    let drag = s.ui.settings.pin_drag.as_ref().filter(|d| d.dragging)?;
    let t = Look::current();
    let k = &t.kit;
    let m = s.m.read();
    // Track X 1:1 with gentle vertical damping so the horizontal rail feels anchored.
    let x = drag.pointer[0] - GHOST_TILE * 0.5;
    let y = drag.start_point[1] + drag.moved.1 * 0.35 - GHOST_TILE * 0.5;
    let tile = col()
        .key("quick-pin-drag-ghost")
        .size(GHOST_TILE, GHOST_TILE)
        .center()
        .radius(k.radius.md)
        .fill(k.on(k.c.pressed, k.c.layer_02))
        .border(1.5, t.accent)
        .child(face_or_glyph(&drag.key, 24.0, &m.emoji, &m.media, t.text))
        .pin(Some(x), Some(y), None, None)
        .inert();
    Some(k.elevate(tile, &k.elevation.raised))
}
