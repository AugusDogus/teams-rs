//! Shared chrome helpers built on rune-kit and anomaly-rune-ui tokens.
//! Standard menus use `rune_kit::Menu` (`menus::kit_menu`) and dialogs wrap
//! `anomaly_rune_ui::ModalSheet` / `ModalPanel`; the helpers here cover the
//! remaining stand-ins documented in `docs/app.md` ("Rune gaps").
//!
//! - Surfaces: [`floating`] (menus, pickers, cards, notices) and
//!   [`overlay`] (dialogs, the palette) take glass while it is on, else
//!   the Kit's opaque surfaces (a raised popover is
//!   `rune_kit::popover::raised`); [`raised_in`] places one with the
//!   kit's overlay entrance, which rune-kit keeps crate-private.
//! - [`menu`], [`menu_item`], [`menu_row`], [`menu_check`],
//!   [`menu_choice`], [`menu_separator`] and [`menu_heading`]: fallback
//!   menu surfaces for the custom panels `rune_kit::Menu` cannot yet host
//!   (`docs/app.md`'s Rune gaps); [`bar_menu_item`] for nonmodal call bar
//!   and presence actions while editing the status message.
//! - [`Dialog`]: wraps `anomaly_rune_ui::ModalSheet` with host surfaces and
//!   our interaction modal scope.
//! - [`notice_pill`] and [`rise`]: deadbolt's status pill.
//! - [`keeps_focus`]: a kit button that must not take the keyboard.
//! - [`filled`]: a solid danger or success button (the call bar's Leave,
//!   Decline and Accept), using a kit button with a custom skin.
//! - [`instant`]: no motion at all.
//!
//! Kit overlays a view builds (a Select's list, a Combobox's, a PopupList)
//! go in the `floating` Vec its caller hands it, which the window mounts
//! over its own (`view::root`, `call::window::root`; the main window's
//! ringing call and agent cards over them); a layer's own go in as the
//! last children of the full-window El the layer returns.

use rune::{Align, Color, El, Icon, KeyEvent, Shadow, Side, Transition, Vec2, col, el, icon, row, text};
use rune_kit::{Button, ButtonSkin, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit};
use teams_model::theme::Glass;

use crate::look::{self, Look};
use crate::state::Teams;

/// No motion: whole the frame it mounts, gone the frame after it leaves.
pub fn instant() -> Transition {
    Transition::none()
}

/// `e` on what menus, pickers, cards and notices float on: frosted glass
/// while glass is on, else the Kit's floating surface (a kit Menu's: the
/// first layer under the floating elevation), opaque and unblurred.
pub fn floating(t: &Look, e: El) -> El {
    if t.glass { on_glass(e, &t.theme.glass_surface()) } else { t.kit.elevate(e.fill(t.kit.c.layer_01), &t.kit.elevation.floating) }
}

/// Full panel blur turns the text behind a short chip into a solid band.
pub(crate) fn transcript_chip(t: &Look, e: El) -> El {
    if !t.glass {
        return floating(t, e);
    }
    let mut glass = t.theme.glass_surface();
    glass.blur = glass.blur.min(3.0);
    on_glass(e, &glass)
}

/// `e` on what a dialog and the palette sit on: the dialog glass while
/// glass is on, else the Kit's dialog surface (the first layer under the
/// overlay elevation).
pub fn overlay(t: &Look, e: El) -> El {
    if t.glass { on_glass(e, &t.theme.dialog_glass()) } else { t.kit.elevate(e.fill(t.kit.c.layer_01), &t.kit.elevation.overlay) }
}

/// The theme's saturation applies to the blurred backdrop, before the surface tint.
pub(crate) fn glass_blur(glass: &Glass) -> rune::BackdropBlur {
    rune::BackdropBlur::new(glass.blur).saturate(glass.saturation)
}

/// `e` on `glass`: its surface and outline over what is behind blurred,
/// its shadows, and in the dark a hair of light along its top.
fn on_glass(e: El, glass: &Glass) -> El {
    let mut e = e.fill(look::color(glass.surface)).border(1.0, look::color(glass.outline)).backdrop_blur(glass_blur(glass));
    for s in glass.shadows() {
        e = e.box_shadow(Shadow { x: s.x, y: s.y, blur: s.blur, spread: s.spread, color: look::color(s.color), inset: s.inset });
    }
    e
}

/// The point of a surface beside its anchor on `side`, aligned `align`,
/// that the kit's overlay entrance grows it from (in its own unit square:
/// the corner or edge nearest the anchor), as rune-kit's crate-private
/// `anchor_origin` has it.
pub fn anchor_origin(side: Side, align: Align) -> Vec2 {
    let along = match align {
        Align::Start => 0.0,
        Align::Center => 0.5,
        Align::End => 1.0,
    };
    match side {
        Side::Top => Vec2::new(along, 1.0),
        Side::Bottom => Vec2::new(along, 0.0),
        Side::Left => Vec2::new(1.0, along),
        Side::Right => Vec2::new(0.0, along),
    }
}

/// `content` beside the element keyed `anchor` (drawn before it), on
/// `side`, `gap` points off, fitted to the window above or below it (as
/// `rune_kit::popover::anchored` places a surface), with the kit's
/// overlay entrance: a fade and a 0.96 scale from the anchor's side on
/// the overlay spring. rune-kit's own (`anchor_at`) is crate-private and
/// `popover::anchored` has none, and its Popover anchors only to a
/// trigger it wraps (G6).
pub fn raised_in(k: &Kit, content: El, anchor: &str, side: Side, align: Align, gap: f32) -> El {
    let placed = if matches!(side, Side::Top | Side::Bottom) { content.anchored_fit(anchor, side, align, gap) } else { content.anchored(anchor, side, align, gap) };
    placed.transition(Transition::scale_anchor(0.96, anchor_origin(side, align))).token_motion(k.motion.overlay)
}

/// A menu's panel (rune_kit::Menu's surface, a stand-in for it where the
/// kit's can't serve: G3, G5) on [`floating`]: 2 points around its rows,
/// 6 round, and as the kit's a `menu` focus group, so Up and Down (Home
/// and End) walk its focusable rows, wrapping, Enter and Space press the
/// one in reach and typing a row's first letters reaches it. A press on
/// it is its own, not what is under it.
pub fn menu(t: &Look) -> El {
    floating(t, col().role("menu").focus_group().padding(2.0).radius(6.0).items_stretch()).on_press(|_: &mut Teams| {}).cursor(rune::Cursor::Default)
}

/// A menu row's shape, unlit.
fn menu_row_shape(key: impl rune::memo::IntoMemoKey) -> El {
    row().key(key).role("menuitem").h(28.0).pl(12.0).pr(6.0).gap(8.0).radius(4.0).center_y()
}

/// A menu row keyed `key` with nothing in it yet, for one of other things
/// (a face and a name, a dot and two lines): 28 points, focusable and lit
/// as a kit `MenuItem` is, by one highlight in the Kit's hover wash for
/// the pointer and the keyboard alike (`El::focus_highlight`: the pointer
/// over it gives it the focus, unless a text field has it). Handlers go
/// on it.
pub fn menu_row(t: &Look, key: impl rune::memo::IntoMemoKey) -> El {
    menu_row_shape(key).focusable(true).focus_highlight(t.kit.c.hover)
}

/// A menu row that does nothing (a member who can't be removed): the
/// row's shape and role, never lit and no stop of the keyboard's, as the
/// GPUI app's rows without a press have no hover.
pub fn menu_row_still(key: impl rune::memo::IntoMemoKey) -> El {
    menu_row_shape(key)
}

/// `row` held lit, as a kit `MenuItem` whose submenu is out is: the
/// hover wash as its fill, and no highlight over it to double it.
pub fn menu_row_held(t: &Look, row: El) -> El {
    row.fill(t.kit.c.hover).focus_highlight(Color::TRANSPARENT)
}

/// A menu row with its label (and an icon before it), as a kit
/// `MenuItem`: the label in the kit's compact type.
pub fn menu_item(t: &Look, key: impl rune::memo::IntoMemoKey, glyph: Option<&'static Icon>, label: impl Into<String>) -> El {
    labelled(t, menu_row(t, key), glyph, label.into())
}

/// A row of a menu with a text field (presence's status message),
/// which must leave the keyboard where it is: lit under the pointer and
/// while pressed as the kit's rows are, whatever has the keyboard (a
/// highlight row gives way to a focused field), and focusable, with the
/// Kit's focus ring inside its edge when the keyboard reaches it.
pub fn bar_menu_item(t: &Look, key: impl rune::memo::IntoMemoKey, glyph: Option<&'static Icon>, label: impl Into<String>) -> El {
    labelled(t, bar_menu_row(t, key), glyph, label.into())
}

/// [`bar_menu_item`]'s row with nothing in it yet, also for a menu whose
/// own text field has the keyboard (presence's while its status message
/// is typed). Handlers go on it.
pub fn bar_menu_row(t: &Look, key: impl rune::memo::IntoMemoKey) -> El {
    t.kit.interactive(menu_row_shape(key)).focusable(true).focus_ring(1.0, -1.0, t.kit.c.border_focus)
}

/// `row` labelled `label`, its words in the kit's compact type after
/// `glyph`, if it has one.
fn labelled(t: &Look, row: El, glyph: Option<&'static Icon>, label: String) -> El {
    let k = &t.kit;
    row.label(label.clone())
        .children(glyph.map(|g| icon(g, 14.0).color(k.c.icon_base)))
        .child(text(label).font(k.ty.ui_compact).color(k.c.text_base).truncate().grow(1.0).shrink())
}

/// A kit `MenuItem`'s check at a row's end: shown while `on`, its room
/// kept while not.
pub fn menu_check(t: &Look, on: bool) -> El {
    el().size(16.0, 16.0).center().child(icon(t.kit.glyph.check_small, 14.0).color(t.kit.c.icon_base).opacity(if on { 1.0 } else { 0.0 }))
}

/// `row` as a choice among its menu's, ticked while `on` (the kit's check
/// at its end), the menu opening on it from the keyboard while it is, as
/// a kit `MenuItem` that is checked (NSPopUpButton).
pub fn menu_choice(t: &Look, row: El, on: bool) -> El {
    row.child(menu_check(t, on)).focus_selected(on)
}

/// The line between a menu's groups.
pub fn menu_separator(t: &Look) -> El {
    rune_kit::Divider::horizontal().build(&t.kit).my(2.0)
}

/// A heading over a menu's group of rows.
pub fn menu_heading(t: &Look, label: impl Into<String>) -> El {
    row().h(28.0).px(12.0).center_y().child(text(label.into()).font(t.kit.ty.small_medium).color(t.kit.c.text_faint))
}

/// A short form shares Anomaly's scrollable body, fixed footer and focus shield.
/// Keep calls and permission requests outside the modal interaction scope.
pub(crate) fn form(t: &Look, key: &str, panel: anomaly_rune_ui::ModalPanel) -> El {
    form_with(t, key, panel, Teams::dismiss_top_layer)
}

pub(crate) fn form_busy(t: &Look, key: &str, mut panel: anomaly_rune_ui::ModalPanel, busy: bool) -> El {
    if !busy {
        panel = panel.close_button(Teams::dismiss_top_layer);
    }
    mount_sheet(t, key, panel.build(t.paint()), Teams::dismiss_top_layer, !busy, busy)
}

pub(crate) fn form_with(t: &Look, key: &str, panel: anomaly_rune_ui::ModalPanel, close: fn(&mut Teams)) -> El {
    sheet(t, key, panel.close_button(close).build(t.paint()), close)
}

pub(crate) fn sheet(t: &Look, key: &str, panel: El, close: fn(&mut Teams)) -> El {
    mount_sheet(t, key, panel, close, true, false)
}

pub(crate) fn mount_sheet(t: &Look, key: &str, panel: El, close: fn(&mut Teams), outside: bool, busy: bool) -> El {
    use anomaly_rune_ui::{ModalSheet, ScrimBounds};
    let p = t.paint();
    let mut layers = Vec::new();
    let content = overlay(t, panel);
    ModalSheet::new(key, content)
        .bounds(ScrimBounds::Window)
        .click_outside(outside)
        .close_disabled(busy)
        .scope("interaction-scope")
        .on_close(close)
        .mount(p, &mut layers);
    let sheet = el().key(format!("{key}-sheet")).absolute(0.0, 0.0).w_full().h_full();
    let sheet = if t.glass { sheet.backdrop_blur(teams_model::theme::BACKDROP_BLUR) } else { sheet };
    sheet.children(layers)
}

/// An Anomaly sheet for wide workspaces with their own scrolling regions
/// and, for recap, a masked title. Keep those out of ModalPanel's scroller.
/// Escape, Close
/// and a press off the panel (unless [`Dialog::keep`]) call `close`, which
/// clears the dialog's own state: [`Teams::dismiss_top_layer`] for a
/// layer, its own close for one that isn't.
pub struct Dialog {
    key: String,
    title: String,
    /// The title drawn by the caller in the title's type and ink (a name
    /// in it blurred in streamer mode); `title` stays its words.
    title_with: Option<Box<dyn FnOnce(rune::TextStyle, Color) -> El>>,
    description: Option<String>,
    width: f32,
    close: fn(&mut Teams),
    keep: bool,
    busy: bool,
    keys: Option<fn(&mut Teams, &KeyEvent) -> bool>,
    body: Vec<El>,
}

impl Dialog {
    pub fn new(key: impl Into<String>, title: impl Into<String>, close: fn(&mut Teams)) -> Dialog {
        Dialog { key: key.into(), title: title.into(), title_with: None, description: None, width: 480.0, close, keep: false, busy: false, keys: None, body: Vec::new() }
    }

    pub fn private_title(key: &str, name: &str, t: &Look, close: fn(&mut Teams)) -> Self {
        let title = t.name(name);
        Self::new(key, t.shown(name), close).title_with(move |font, ink| title.font(font).color(ink).truncate())
    }

    /// Draw the title with `f`, given the type and ink it would be set in
    /// (as rune_kit's `Button::label_with`): a title with a name in it,
    /// blurred in streamer mode, which a kit Dialog's String title can't
    /// be (G16). The title given to [`Dialog::new`] stays its label.
    pub fn title_with(mut self, f: impl FnOnce(rune::TextStyle, Color) -> El + 'static) -> Dialog {
        self.title_with = Some(Box::new(f));
        self
    }

    /// Keys the panel takes before the control focused in it does (rune
    /// focuses a modal's first control as it opens, its Close here, which
    /// Space would press): `keys` says whether it took one.
    pub fn keys(mut self, keys: fn(&mut Teams, &KeyEvent) -> bool) -> Dialog {
        self.keys = Some(keys);
        self
    }

    /// The line under the title.
    pub fn description(mut self, d: impl Into<String>) -> Dialog {
        self.description = Some(d.into());
        self
    }

    /// The panel's widest (480 points by default, as the kit's).
    pub fn width(mut self, w: f32) -> Dialog {
        self.width = w;
        self
    }

    /// A press off the panel doesn't close it (a form with typing in it).
    pub fn keep(mut self) -> Dialog {
        self.keep = true;
        self
    }

    /// Block dismissal and interaction while committing the form.
    pub fn busy(mut self, busy: bool) -> Dialog {
        self.busy = busy;
        self
    }

    pub fn child(mut self, e: El) -> Dialog {
        self.body.push(e);
        self
    }

    pub fn build(self, t: &Look) -> El {
        let k = &t.kit;
        let close = self.close;
        let dismiss = IconButton::new(k.glyph.close).variant(IconButtonVariant::Ghost).control_size(ControlSize::Regular).label("Close").help("Close").disabled(self.busy).on_press(close).build(k);
        let dismiss = dismiss.key("close").size(20.0, 20.0).mt(-2.0).mr(-2.0);
        let title_font = if self.description.is_some() { rune::TextStyle { size: 15.0, tracking: -0.13, ..k.ty.ui_medium }.lh(20.0) } else { k.ty.ui_medium.lh(16.0) };
        let words = match self.title_with {
            Some(f) => f(title_font, k.c.text_base),
            // (A long one is cut, not left to push Close off the panel.)
            None => text(self.title.clone()).font(title_font).color(k.c.text_base).truncate(),
        };
        let mut title = col().grow(1.0).min_w(0.0).gap(4.0).child(words.key("dialog-title"));
        if let Some(d) = self.description {
            title = title.child(text(d).font(k.ty.ui.lh(20.0)).color(k.c.text_muted).wrap().w_full());
        }
        let body = col().key("body").w_full().children(self.body);
        let panel = col().key(format!("{}-dialog", self.key)).role("dialog").label(self.title).w_full().max_w(self.width).radius(anomaly_rune_ui::modal::MODAL_RADIUS)
            .child(row().key("header").w_full().padding(16.0).items_start().child(title).child(dismiss))
            .child(if self.busy { body.inert() } else { body });
        let panel = match self.keys {
            Some(keys) => panel.on_key(move |s: &mut Teams, ev: &KeyEvent, _: &mut rune::Tx| keys(s, ev)),
            None => panel,
        };
        mount_sheet(t, &self.key, panel, close, !self.keep, self.busy)
    }
}

/// A notice that rises 12 points into place with a fade and leaves the
/// way it came (deadbolt's `rise`).
pub fn rise() -> Transition {
    Transition::offset(0.0, 12.0).combined(Transition::opacity())
}

/// deadbolt's status pill (a stand-in for rune_kit::Toast: G15): `pill`
/// keyed `key`, centred on [`floating`]. The containing row supplies the transition.
pub fn notice_pill(t: &Look, key: impl rune::memo::IntoMemoKey, pill: El) -> El {
    floating(t, pill.key(key).role("status").min_w(0.0).shrink().self_center().px(14.0).py(10.0).radius(t.kit.radius.lg))
}

/// A kit button built (`Button::build`, `IconButton::build`) that must
/// not take the keyboard: out of the Tab order, and a press on it leaves
/// the focused field (the composer, the filter) focused. rune focuses a
/// pressed focusable element whatever `preserve_focus_on_press` says, so
/// both are needed; a press with nothing focused moves nothing either, so
/// Space after a click on Mute reaches the window's keys, not the button.
pub fn keeps_focus(e: El) -> El {
    e.focusable(false).preserve_focus_on_press(true)
}

/// A picked recipient is one remove button. Leave typing and Backspace in the search field.
pub fn recipient(t: &Look, face: El, name: &str, remove: impl Fn(&mut Teams) + 'static) -> El {
    let title = t.name(name);
    let button = Button::new(format!("Remove {}", t.shown(name)))
        .control_size(ControlSize::Regular)
        .leading(face)
        .label_with(move |font, ink| title.font(font).color(ink).truncate().max_w(200.0).shrink().min_w(0.0))
        .trailing(icon(t.kit.glyph.close, 12.0).color(t.kit.c.icon_muted))
        .on_press(remove)
        .build(&t.kit);
    keeps_focus(button.max_w(250.0))
}

/// A kit icon button over text or a picture. Give the ghost button an
/// opaque base so the content under it cannot show through.
pub fn chip(t: &Look, glyph: &'static Icon, side: f32, label: &str) -> El {
    let k = &t.kit;
    let fill = k.c.layer_01;
    let button = IconButton::new(glyph).variant(IconButtonVariant::GhostMuted).side(side)
        .label(label).help(label)
        .skin_with(move |skin| skin.fill(fill))
        .build(k);
    keeps_focus(button)
}

/// A solid button's tone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// Red: a call's Leave and Decline, the agent card's Deny.
    Danger,
    /// Green: a call's Accept, the agent card's Allow.
    Success,
}

/// A solid button in `tone` with `label` (and an icon before it), a kit
/// Large push button's size (28 points, 14 across, the large radius), lit
/// under the pointer and while pressed as the kit's contrast buttons are,
/// its words and icon in whichever of the Kit's white and black reads
/// better on the fill (OpenCode's dark state colours are light, its light
/// ones dark, and a palette's either). Unkeyed and out of the Tab order: the caller
/// keys it and gives it its press.
pub fn filled(k: &Kit, label: impl Into<String>, glyph: Option<&'static Icon>, tone: Tone) -> El {
    // Both from the state colours' `fg` (OpenCode's v2 pair, a salmon red
    // and a soft green in the dark; its success `icon` is the legacy neon),
    // which a palette sets to its `destructive` and T3 Code's emerald.
    let fill = match tone {
        Tone::Danger => k.c.danger.fg,
        Tone::Success => k.c.success.fg,
    };
    let mut button = Button::new(label).control_size(ControlSize::Large).skin(filled_skin(k, fill));
    if let Some(glyph) = glyph {
        button = button.icon(glyph);
    }
    keeps_focus(button.build(k))
}

/// A disabled icon-button slot holding a centred spinner while work runs,
/// preserving footprint and accessible name.
pub(crate) fn busy_icon(s: &Teams, t: &Look, key: impl rune::memo::IntoMemoKey, spinner_key: &str, (side, spinner): (f32, f32), label: impl Into<String>, color: Option<Color>) -> El {
    row()
        .key(key)
        .size(side, side)
        .center()
        .role("button")
        .label(label)
        .disabled(true)
        .child(crate::sidebar::loader_colored(s, spinner_key, spinner, color, t).a11y_hidden())
}

/// A solid state colour for both text and icon actions.
pub(crate) fn filled_skin(k: &Kit, fill: Color) -> ButtonSkin {
    let ink = ink_on(k, fill);
    ButtonSkin::for_variant(k, ButtonVariant::Ghost)
        .fill(fill).ink(ink).icon(ink)
        .hover(k.on(k.c.contrast_hover, fill)).pressed(k.on(k.c.contrast_pressed, fill))
}

/// The Kit's white or black, whichever contrasts more with `fill` (WCAG's
/// ratio of relative luminances; rune's colours are linear): the ink for
/// words or a glyph on a state or accent fill.
pub(crate) fn ink_on(k: &Kit, fill: Color) -> Color {
    let l = fill.luminance();
    if (l + 0.05) / 0.05 > 1.05 / (l + 0.05) { k.c.black } else { k.c.white }
}
