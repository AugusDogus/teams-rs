//! Suggestions share Kit's virtual list. The field keeps the keyboard,
//! and clicks outside the raised surface reach the window underneath.

use rune::{Align, Drag, El, Phase, Side, Tx, col, el, row, text};
use rune_kit::{PopupItem, PopupList};

use crate::look::Look;
use crate::state::Teams;

pub fn person(id: &str, name: &str, face: El, t: &Look) -> PopupItem {
    PopupItem::new(id, t.shown(name))
        .leading(face)
        .label_with(t.name(name).font(t.kit.ty.ui_compact).color(t.kit.c.text_base).truncate())
}

/// Where a list hangs.
pub struct Hang<'a> {
    pub anchor: &'a str,
    pub side: Side,
    pub align: Align,
    pub gap: f32,
    pub width: f32,
}

/// The field owns the active index. Kit highlights pointer hover separately.
#[allow(clippy::too_many_arguments)]
pub fn list(key: &str, hang: Hang, label: &str, heading: Option<String>, items: Vec<PopupItem>, active: Option<usize>, on_choose: impl Fn(&mut Teams, &str, &mut Tx) + Clone + 'static, t: &Look) -> El {
    let k = &t.kit;
    let items = items.into_iter().map(|item| {
        // Pointer down commits before the field loses focus. Keep Kit's
        // normal activation for assistive technology. Picking closes the list.
        let pick = on_choose.clone();
        let id = item.id().to_owned();
        item.trailing(el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).a11y_hidden()
            .on_drag(move |s: &mut Teams, d: &mut Drag, tx: &mut Tx| {
                if d.phase == Phase::Down {
                    pick(s, &id, tx);
                }
            }))
    });
    let list = PopupList::new(key, hang.anchor).label(label).active(active)
        .items(items).on_choose(on_choose).build_list(k);
    let content = col()
        .key(format!("{key}-content"))
        .preserve_focus_on_press(true)
        .w(hang.width)
        .padding(4.0)
        .on_press(|_: &mut Teams| {}).cursor(rune::Cursor::Default)
        .instant_changes()
        .children(heading.map(|heading| row().h(22.0).px(8.0).center_y().child(text(heading).key(format!("{key}-heading")).font(k.ty.small_medium).color(k.c.text_faint).truncate())))
        .child(list);
    let surface = crate::reactions::popup::surface(t, content, k.radius.md);
    crate::chrome::raised_in(k, surface, hang.anchor, hang.side, hang.align, hang.gap)
}
