//! The people suggested as a field is typed in: the composer's @mention
//! list and New event's attendee suggestions, as the GPUI app's
//! (`src/ui/composer.rs` `mention_picker_list`, placed with no backdrop
//! and blocking presses only on itself; `new_event.rs`
//! `render_attendee_suggestions`, a hover card). Drawn as rune-kit's
//! PopupList draws its list (its rows, highlight, scroll area and raised
//! surface, at rune-kit 07c369b `popup_list.rs` `build_list` and `build`),
//! but ours: the kit's mounts a full-window scrim under the list whenever
//! it is given a close (`overlay::scrim`), which takes the next press for
//! itself, where the GPUI app's press does its job (a sidebar row opens,
//! a message is pressed); and the kit's row label is text, which streamer
//! mode can only scramble, where the GPUI app blurs a name
//! (`Look::name_el`). Neither list takes the keyboard: the field keeps
//! it, and each row keeps the field focused when pressed. A row is picked
//! as the press on it goes down (the GPUI app's `on_mouse_down`), and the
//! pointer over one only lights it (`menu::item`'s `hover`): the row the
//! keyboard chose stays the one Enter puts in.

use rune::{Align, Color, Drag, El, GrowthSpec, Phase, ScrollSpec, Side, Transition, Tx, col, row};

use crate::look::Look;
use crate::state::Teams;

/// A row's height, as the kit's.
const ROW_H: f32 = 28.0;
/// The tallest the list grows before it scrolls, as the kit's.
const MAX_H: f32 = 240.0;
/// How far its scrolling edges fade (rune-kit's `LIST_SCROLL_FADE`).
const SCROLL_FADE: f32 = 16.0;

/// One person offered.
pub struct Suggestion {
    /// What a press on it hands back.
    pub id: String,
    /// Their name as text may hold it: scrambled in streamer mode, the
    /// row's label for assistive technology.
    pub label: String,
    /// Their face, before the name.
    pub face: El,
    /// Their name drawn: blurred in streamer mode (`Look::name`).
    pub name: El,
    /// A line after the name (an address), muted.
    pub detail: Option<El>,
}

impl Suggestion {
    /// `name` (a person's) with `face`, by `id`; `detail` after it, if any.
    pub fn person(id: impl Into<String>, name: &str, face: El, detail: Option<&str>, t: &Look) -> Suggestion {
        let k = &t.kit;
        Suggestion {
            id: id.into(),
            label: t.shown(name).into_owned(),
            face,
            name: t.name(name).font(k.ty.ui_compact).color(k.c.text_base).shrink().truncate().a11y_hidden(),
            // An address as words, in streamer mode too, as the GPUI app's
            // attendee suggestions draw it.
            detail: detail.map(|d| rune::text(d.to_owned()).font(k.ty.ui_compact).color(k.c.text_weak).grow(1.0).shrink().truncate().a11y_hidden()),
        }
    }
}

/// Where a list hangs.
pub struct Hang<'a> {
    /// The element it is beside.
    pub anchor: &'a str,
    pub side: Side,
    pub align: Align,
    pub gap: f32,
    pub width: f32,
}

/// The list keyed `key` (its surface `KEY-content`, its rows
/// `KEY-option-ID`) beside `hang.anchor`: `items`, the `active` one (the
/// keyboard's) lit, the one under the pointer lit too, a press on one
/// choosing it as it goes down (`on_choose`); `label` names the list for
/// assistive technology. Nothing under it: a press off it goes where it
/// lands.
pub fn list(key: &str, hang: Hang, label: &str, items: Vec<Suggestion>, active: Option<usize>, on_choose: impl Fn(&mut Teams, &str, &mut Tx) + Clone + 'static, t: &Look) -> El {
    let k = &t.kit;
    let n = items.len();
    let mut rows = col().key("rows").w_full().growth(GrowthSpec::default()).virtualize(ROW_H).reveal_selected(true);
    for (i, item) in items.into_iter().enumerate() {
        let is_active = active == Some(i);
        let (pick, press) = (on_choose.clone(), on_choose.clone());
        let (id, pressed) = (item.id.clone(), item.id.clone());
        let name = if item.detail.is_some() { item.name } else { item.name.grow(1.0) };
        let line = row()
            .key(format!("{key}-option-{}", item.id))
            .role("option")
            .label(item.label)
            .position_in_set(i + 1, n)
            .focus_selected(is_active)
            .w_full()
            .h(ROW_H)
            .px(8.0)
            .gap(8.0)
            .center_y()
            .radius(4.0)
            .transition(Transition::opacity())
            // The keyboard's row in the hover wash; any other in it while
            // the pointer is over it, as the GPUI app's (the same wash, not
            // laid twice).
            .fill(if is_active { k.c.hover } else { Color::TRANSPARENT })
            .hover(if is_active { Color::TRANSPARENT } else { k.c.hover })
            .child(item.face)
            .child(name)
            .children(item.detail)
            .on_drag(move |s: &mut Teams, d: &mut Drag, tx: &mut Tx| {
                if d.phase == Phase::Down {
                    pick(s, &pressed, tx);
                }
            })
            // Assistive technology's press; a pointer's has picked already
            // and closed the list, so it does nothing.
            .on_press_tx(move |s: &mut Teams, tx: &mut Tx| press(s, &id, tx));
        rows = rows.child(line);
    }
    let viewport = col()
        .key("viewport")
        .role("listbox")
        .label(label.to_owned())
        .w_full()
        .h((n as f32 * ROW_H).min(MAX_H))
        .shrink()
        // A window too short for the list still shows one row to scroll.
        .min_h(if n == 0 { 0.0 } else { ROW_H })
        .scroll(ScrollSpec { stick_bottom: false })
        .scroll_edge_fade(SCROLL_FADE)
        .scroll_margin(SCROLL_FADE)
        .clip_soft(0.0)
        .child(rows);
    let scroll = rune_kit::scroll_bar(k, &format!("{key}-scroll-area"), "viewport", viewport).w_full().shrink().min_h(0.0);
    let content = col()
        .key(format!("{key}-content"))
        .preserve_focus_on_press(true)
        .w(hang.width)
        .padding(4.0)
        // A press on the surface (its padding) is its own.
        .on_press(|_: &mut Teams| {})
        .instant_changes()
        .child(col().key("list").preserve_focus_on_press(true).w_full().shrink().min_h(0.0).child(scroll));
    let surface = rune_kit::popover::raised(k, content, k.radius.md);
    crate::chrome::raised_in(k, surface, hang.anchor, hang.side, hang.align, hang.gap)
}
