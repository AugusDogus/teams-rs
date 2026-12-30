//! The emoji grid (the GPUI app's `render_reaction_picker`): a search over
//! the catalog and the tenant's custom emoji, sectioned as the official
//! client's (recent, custom, then the catalog's categories), nine to a
//! row, under the element it was opened from. A cell reacts to the
//! message with its emoji (or takes ours back), or puts it in the
//! composer; Enter in the search picks the first match, Escape closes it.
//! It is the layer stack's `Layer::ReactionPicker`.

use std::borrow::Cow;
use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use rune::{Align, El, GrowthSpec, KeyEvent, ScrollSpec, Side, TextEdit, Tx, col, el, row, text};
use rune_kit::{IconButton, IconButtonVariant, TextInput};
use teams_model::emoji::{ADD_CUSTOM_EMOJI, PICKER_ROW, PickerRow, picker_rows, picker_sections};

use super::chips::face;
use super::{emoji_name, popup, reaction_pic};
use crate::icons;
use crate::layers::{Layer, PickerFor, ReactionPicker};
use crate::look::Look;
use crate::media::Region;
use crate::state::{Pane, Teams};

pub(super) const PANEL_W: f32 = 332.0;
const GRID_H: f32 = 320.0;
const CELL: f32 = 32.0;

/// The key of the point a picker opened at a place in the window (not by
/// an element) hangs from.
const AT_POINT: &str = "reaction-picker-point";

/// The picker's own state beside its layer slot.
#[derive(Default)]
pub struct PickerUi {
    /// The search field.
    pub search: TextEdit,
    pub(super) conversation: Option<String>,
    /// Where in the window it opened, when it opened at a point
    /// ([`Teams::open_reaction_picker_at`]).
    pub at: Option<(f32, f32)>,
    /// The grid's rows as last made, and what they were made from.
    rows: RefCell<Option<(RowsKey, Rc<Vec<PickerRow>>)>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct RowsKey {
    query: String,
    rev: u64,
    mine: Vec<String>,
}

impl Teams {
    /// Open the emoji grid for `target` under the element keyed `anchor`:
    /// a message's React (or a chip's), or the composer's emoji button.
    /// Its search starts empty, with the keyboard in it.
    pub fn open_reaction_picker(&mut self, pane: Pane, target: PickerFor, anchor: String) {
        self.ui.reacts.local.close();
        self.ui.reacts.picker.conversation = self.open_id(pane);
        let search = &mut self.ui.reacts.picker.search;
        *search = TextEdit::new("");
        search.focused = true;
        self.ui.layers.reaction_picker = Some(ReactionPicker { pane, target, anchor });
    }

    /// Open the emoji grid for `target` where a menu was (the message
    /// menu's smile-plus, the GPUI app's `ppos`): at the point it opened
    /// at, or under the element it hung from.
    pub fn open_reaction_picker_at(&mut self, pane: Pane, target: PickerFor, place: &crate::menus::Place) {
        match place {
            crate::menus::Place::At(x, y) => {
                self.open_reaction_picker(pane, target, AT_POINT.to_owned());
                self.ui.reacts.picker.at = Some((*x, *y));
            }
            crate::menus::Place::By { key, .. } => self.open_reaction_picker(pane, target, key.clone()),
        }
    }

    /// The grid's rows for the open picker (none while it is closed).
    pub fn picker_rows(&self) -> Rc<Vec<PickerRow>> {
        if self.ui.reacts.local.open() {
            return Rc::default();
        }
        let Some(open) = &self.ui.layers.reaction_picker else { return Rc::default() };
        let mine = match &open.target {
            PickerFor::Message(msg) => self.my_reactions(open.pane, msg),
            PickerFor::Composer => Vec::new(),
            PickerFor::QuickReaction(_) => self.m.read().prefs.quick_reactions_pinned.clone(),
        };
        let key = RowsKey { query: self.ui.reacts.picker.search.text.clone(), rev: self.m.read().emoji.rev, mine };
        let mut cached = self.ui.reacts.picker.rows.borrow_mut();
        if let Some((k, rows)) = cached.as_ref()
            && *k == key
        {
            return rows.clone();
        }
        let book = &self.m.read().emoji;
        let rows = Rc::new(picker_rows(picker_sections(&key.query, &book.catalog, &book.custom, &book.recent)));
        *cached = Some((key, rows.clone()));
        rows
    }

    /// Emoji `key` picked (`on`: one of ours on the message): the picker
    /// closes, then the message takes the reaction (or loses ours), or the
    /// composer the emoji. The cell that makes a custom emoji asks for its
    /// picture (`new_emoji`).
    pub fn pick_emoji(&mut self, key: &str, on: bool, tx: &mut Tx) {
        if self.ui.reacts.local.open() {
            return;
        }
        let Some(open) = self.ui.layers.reaction_picker.clone() else { return };
        self.close_layer(Layer::ReactionPicker);
        if key == ADD_CUSTOM_EMOJI {
            self.new_custom_emoji(tx);
            return;
        }
        match open.target {
            PickerFor::Message(msg) => self.toggle_reaction(open.pane, &msg, key, !on),
            PickerFor::Composer => {
                let typed = self.m.read().emoji.typed(key);
                self.insert_emoji_into_composer(open.pane, key, &typed);
            }
            PickerFor::QuickReaction(Some(slot)) => self.set_pinned_quick_reaction_at(slot, key),
            PickerFor::QuickReaction(None) => self.toggle_pinned_quick_reaction(key),
        }
    }

    /// Enter in the search: the first emoji shown is picked.
    pub fn pick_first_emoji(&mut self, tx: &mut Tx) {
        if self.ui.reacts.local.open() {
            return self.pick_first_local(tx);
        }
        let mine = self.ui.layers.reaction_picker.as_ref().map(|p| match &p.target {
            PickerFor::Message(msg) => self.my_reactions(p.pane, msg),
            PickerFor::Composer => Vec::new(),
            PickerFor::QuickReaction(_) => self.m.read().prefs.quick_reactions_pinned.clone(),
        });
        let rows = self.picker_rows();
        let first = rows.iter().find_map(|r| match r {
            PickerRow::Cells(keys) => keys.first().cloned(),
            PickerRow::Header(_) => None,
        });
        if let (Some(key), Some(mine)) = (first, mine) {
            let on = mine.contains(&key);
            self.pick_emoji(&key, on, tx);
        }
    }

    /// A key in the focused search, before its editor: Escape goes down
    /// the window's chain (which closes the picker) rather than blurring.
    fn emoji_search_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        match ev.key {
            rune::Key::Escape => self.escape(tx),
            rune::Key::Tab if ev.mods.ctrl && !cfg!(target_arch = "wasm32")
                && self.ui.layers.reaction_picker.as_ref().is_some_and(|p| matches!(p.target, PickerFor::Message(_))) => {
                self.switch_emoji_tab(!self.ui.reacts.local.open(), tx);
                true
            }
            _ => false,
        }
    }

    /// The grid shows rows `rows`: their art is wanted.
    fn on_picker_rows(&mut self, rows: Range<usize>) -> bool {
        let all = self.picker_rows();
        let pics: Vec<_> = all
            .get(rows.start.min(all.len())..rows.end.min(all.len()))
            .unwrap_or_default()
            .iter()
            .flat_map(|r| match r {
                PickerRow::Cells(keys) => keys.iter().filter(|k| *k != ADD_CUSTOM_EMOJI).map(|k| reaction_pic(k)).collect(),
                PickerRow::Header(_) => Vec::new(),
            })
            .collect();
        for pic in &pics {
            self.want_picture(pic);
        }
        self.m.write().media.show(Region::EmojiPicker, pics);
        false
    }

    /// The picker closed: its art may go.
    pub(crate) fn reaction_picker_closed(&mut self) {
        self.m.write().media.show(Region::EmojiPicker, Vec::new());
        self.ui.reacts.local.close();
        self.ui.reacts.picker.conversation = None;
        self.ui.reacts.picker.search = TextEdit::new("");
        for pane in Pane::ALL {
            self.drop_hover_if_gone(pane);
        }
    }
}

/// The picker, while open: on the kit's raised popover surface (the glass
/// while glass is on), arriving as the kit's popovers do, its search the
/// kit's plain field.
pub fn view(s: &Teams, _size: [f32; 2]) -> Option<El> {
    let open = s.ui.layers.reaction_picker.as_ref()?;
    let t = Look::current();
    let k = &t.kit;
    let local = s.ui.reacts.local.open();
    let source = (!cfg!(target_arch = "wasm32") && matches!(open.target, PickerFor::Message(_))).then(|| {
        let mut toggle = IconButton::new(&icons::MONITOR)
            .variant(IconButtonVariant::GhostMuted)
            .side(24.0)
            .pressed(local)
            .label("Local emoji")
            .help(if local { "Show Teams emoji" } else { "Show local emoji" })
            .shortcut("Ctrl+Tab");
        if local {
            let (ink, fill) = (t.accent_text, t.accent.alpha(0.14));
            toggle = toggle.skin_with(move |skin| skin.icon(ink).fill(fill));
        }
        toggle.on_press(move |s: &mut Teams, tx: &mut Tx| s.switch_emoji_tab(!local, tx))
            .build(k).key("emoji-source").mr(4.0).press_on_return()
    });
    let search = TextInput::new(&s.ui.reacts.picker.search)
        .plain()
        .width(None)
        .leading_icon(k.glyph.search)
        .leading_icon_size(14.0)
        .placeholder(if local { "Search local emoji" } else { "Search emoji" })
        .on_edit(|s: &mut Teams| &mut s.ui.reacts.picker.search)
        .on_key(|s: &mut Teams, ev: &KeyEvent, tx: &mut Tx| s.emoji_search_key(ev, tx))
        .on_submit(|s: &mut Teams, tx: &mut Tx| {
            tx.instant();
            s.pick_first_emoji(tx);
        })
        .build(k)
        .key("emoji-search");
    let header = row().w_full().padding(2.0).items_center().child(search.grow(1.0).min_w(0.0)).children(source);
    let grid = if local { super::local::grid(s, &t) } else { teams_grid(s, open) };
    // Avoid re-blurring the transcript on every local animation frame.
    let panel = col().key("reaction-picker").w(PANEL_W);
    let panel = if local { rune_kit::popover::raised(k, panel, k.radius.lg) } else { popup::surface(&t, panel, k.radius.lg) };
    let panel = panel.child(header).child(rune_kit::Divider::horizontal().build(k)).child(grid);
    let panel = popup::raised_at(&t, panel, &open.anchor, Side::Bottom, Align::Start, 4.0);
    let modal = s.settings_open() || s.ui.forward.is_some() || s.ui.layers.modal_open();
    let popover = popup::picker_backdrop("reaction-picker-scrim", Layer::ReactionPicker, panel, modal);
    // Opened at a point: the point it hangs from, drawn before it.
    match s.ui.reacts.picker.at.filter(|_| open.anchor == AT_POINT) {
        Some((x, y)) => Some(col().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).child(el().key(AT_POINT).absolute(x, y).size(0.0, 0.0)).child(popover)),
        None => Some(popover),
    }
}

fn teams_grid(s: &Teams, open: &ReactionPicker) -> El {
    let rows = s.picker_rows();
    let mine = match &open.target {
        PickerFor::Message(msg) => s.my_reactions(open.pane, msg),
        PickerFor::Composer => Vec::new(),
        PickerFor::QuickReaction(_) => s.m.read().prefs.quick_reactions_pinned.clone(),
    };
    let version = (s.ui.reacts.picker.search.text.clone(), s.m.read().emoji.rev, matches!(open.target, PickerFor::Composer), mine);
    let grid_rows = col()
        .key("emoji-rows")
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows(rows.len(), PICKER_ROW, |_: &Teams, i| Cow::Owned(format!("emoji-row-{i}")), |s: &Teams, i| grid_row(s, i))
        .virtual_rows_version(version)
        .on_visible_rows(|s: &mut Teams, rows| s.on_picker_rows(rows));
    let grid = col().key("emoji-grid").w_full().h(GRID_H).scroll(ScrollSpec { stick_bottom: false }).child(grid_rows);
    let surface = crate::scrollbar::Surface::EmojiPicker;
    let grid = crate::scrollbar::framed(s, surface, col().w_full().h(GRID_H), crate::autoscroll::on_middle(s, surface, grid));
    col().padding(6.0).child(grid)
}

/// Row `i` of the grid: a section's title, or up to nine cells, lit under
/// the pointer as the kit's rows, ours pressed in.
fn grid_row(s: &Teams, i: usize) -> El {
    let t = Look::current();
    let k = &t.kit;
    let rows = s.picker_rows();
    let Some(row_of) = rows.get(i) else { return col().h(PICKER_ROW) };
    match row_of {
        PickerRow::Header(title) => col().h(PICKER_ROW).px(4.0).pb(4.0).justify_end().child(text(title).font(k.ty.small).color(t.tertiary)),
        PickerRow::Cells(keys) => {
            let mine = s.ui.layers.reaction_picker.as_ref().and_then(|p| match &p.target {
                PickerFor::Message(msg) => Some(s.my_reactions(p.pane, msg)),
                PickerFor::Composer => None,
                PickerFor::QuickReaction(_) => Some(s.m.read().prefs.quick_reactions_pinned.clone()),
            });
            let mut r = row().h(PICKER_ROW).gap(2.0).items_center();
            for key in keys {
                let on = mine.as_ref().is_some_and(|m| m.contains(key));
                let cell = if key == ADD_CUSTOM_EMOJI {
                    IconButton::new(&icons::PLUS).label("Add custom emoji")
                } else {
                    let art = face(key, 24.0, &s.m.read().emoji, &s.m.read().media);
                    let button = IconButton::from_el(art).label(emoji_name(key));
                    if mine.is_some() { button.pressed(on) } else { button }
                };
                let kk = key.clone();
                let cell = cell.variant(IconButtonVariant::Ghost).side(CELL)
                    .on_press(move |s: &mut Teams, tx: &mut rune::Tx| {
                        tx.instant();
                        s.pick_emoji(&kk, on, tx);
                    })
                    .build(k).key(format!("emoji-{key}"));
                r = r.child(crate::chrome::keeps_focus(cell));
            }
            r
        }
    }
}
