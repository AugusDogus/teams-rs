//! The look: the user's theme as the GPUI app draws it (`src/theme.rs`),
//! from the palettes' data in `teams_model::theme` and the choices in the
//! GPUI app's prefs.json, as rune colours, and as a rune-kit [`Kit`] for
//! the kit's components. The type sizes the views share are here too.
//!
//! The window blends in sRGB as GPUI does, so Waku's translucent tokens are
//! drawn as they are: the Kit's solving of them for linear-light blending is
//! off (`blend_over` is `None`) and each is Waku's own value.

use std::cell::RefCell;
use std::rc::Rc;

use rune::{Color, TextStyle};
use rune_kit::{Kit, PaletteSeed, StateColors};
use teams_model::theme::{self as model, Rgba};

use crate::prefs::Prefs;

/// The colours a view draws with: every token of the GPUI app's `Theme`,
/// under its names there (the first few under the shorter names the
/// views have used since the first build), and the [`Kit`] made of them.
pub struct Look {
    pub dark: bool,
    /// Which look this is: a memo whose rows draw from it hashes it, so a
    /// change of theme, or of streamer mode, redraws them.
    pub rev: u64,
    /// Streamer mode: names scrambled and blurred, pictures blurred
    /// (`streamer`).
    pub streamer: bool,
    /// The chat pane's background (`canvas`).
    pub canvas: Color,
    pub sidebar: Color,
    /// `text`, `text_secondary`, `text_tertiary`, `text_ghost`.
    pub text: Color,
    pub secondary: Color,
    pub tertiary: Color,
    pub ghost: Color,
    pub accent: Color,
    /// The open chat's row (`sidebar_row_active`).
    pub row_active: Color,
    /// Every hairline (`border`).
    pub border: Color,
    /// A sidebar row under the pointer.
    pub row_hover: Color,
    /// A chosen item in a list, and nav rows under the pointer
    /// (`sidebar_item_background`).
    pub sidebar_item: Color,
    pub sidebar_text: Color,
    pub sidebar_muted: Color,
    pub sidebar_border: Color,
    pub border_strong: Color,
    pub raised: Color,
    pub message: Color,
    pub message_text: Color,
    pub action: Color,
    pub on_action: Color,
    pub composer: Color,
    pub inset: Color,
    /// A glyph button under the pointer, and other light washes.
    pub overlay: Color,
    pub overlay_strong: Color,
    /// Selected text, in fields and in selectable text alike.
    pub selection: Color,
    pub code_bg: Color,
    pub code_text: Color,
    pub inverse: Color,
    pub on_inverse: Color,
    pub warning: Color,
    pub success: Color,
    pub favorite: Color,
    pub danger: Color,
    pub danger_soft: Color,
    /// A message's table: its ground, its header row's, the header's text
    /// and the rules between rows and cells (gpui-component's own
    /// defaults for the appearance, which the GPUI app leaves as they are).
    pub table: Color,
    pub table_head: Color,
    pub table_head_text: Color,
    pub table_rule: Color,
    /// rune-kit's tokens, from these (plan §2.7).
    pub kit: Kit,
    /// What these were made from.
    pub theme: model::Theme,
}

/// One of the palettes' sRGB colours as rune's linear one, alpha as it is.
pub fn color(c: Rgba) -> Color {
    let d = rune::color::srgb_decode;
    Color { r: d(c.r), g: d(c.g), b: d(c.b), a: c.a }
}

/// The hover or press overlay that shows an element at `opacity` over
/// `ground`, what it sits on (rune's hover and press draw over the fill,
/// where the GPUI app fades the element: `.hover(|d| d.opacity(0.9))` is
/// `.hover(look::faded(ground, 0.9))`).
pub fn faded(ground: Color, opacity: f32) -> Color {
    ground.alpha(ground.a * (1.0 - opacity).clamp(0.0, 1.0))
}

/// The disc behind a person's or chat's initials, and the initials' colour
/// (the GPUI app's `avatar_colors`): a hue of its own per key.
pub fn avatar(seed: &str) -> (Color, Color) {
    (color(Rgba::hsla(teams_model::avatar_hue(seed), 0.5, 0.45, 1.0)), Color::WHITE)
}

/// What a look is made from: the appearance, the palette chosen for it,
/// the contrast and the glass.
#[derive(Clone, PartialEq)]
struct Key {
    dark: bool,
    choice: Option<String>,
    contrast: u16,
    glass_opacity: u16,
    streamer: bool,
}

thread_local! {
    /// The look the last view drew with, and how many looks there have been.
    static CURRENT: RefCell<(Option<(Key, Rc<Look>)>, u64)> = const { RefCell::new((None, 0)) };
}

impl Look {
    /// The look `prefs` choose when the system's appearance is dark or
    /// not, streamer mode as they have it, made once per change of any,
    /// and the one [`Look::current`] gives until the next.
    pub fn install(prefs: &Prefs, system_dark: bool) -> Rc<Look> {
        let dark = prefs.theme.is_dark(system_dark);
        let key = Key {
            dark,
            choice: if dark { prefs.dark_theme.clone() } else { prefs.light_theme.clone() },
            contrast: prefs.contrast,
            glass_opacity: prefs.glass_opacity,
            streamer: prefs.streamer_mode,
        };
        CURRENT.with(|current| {
            let mut current = current.borrow_mut();
            if let Some((cached, look)) = &current.0
                && *cached == key
            {
                return look.clone();
            }
            current.1 += 1;
            let theme = model::theme_among(key.choice.as_deref(), dark, &prefs.imported_themes).with_look(prefs.look());
            let look = Rc::new(Look { streamer: key.streamer, ..Look::of(theme, current.1) });
            current.0 = Some((key, look.clone()));
            look
        })
    }

    /// The look the window last drew with (Waku's dark one before any).
    pub fn current() -> Rc<Look> {
        let installed = CURRENT.with(|current| current.borrow().0.as_ref().map(|(_, look)| look.clone()));
        installed.unwrap_or_else(|| Rc::new(Look::of(model::Theme::dark(), 0)))
    }

    /// `theme` as rune colours and a Kit.
    pub fn of(theme: model::Theme, rev: u64) -> Look {
        let t = &theme;
        let table = TableTokens::of(t.is_dark);
        let mut look = Look {
            dark: t.is_dark,
            rev,
            streamer: false,
            canvas: color(t.canvas),
            sidebar: color(t.sidebar),
            text: color(t.text),
            secondary: color(t.text_secondary),
            tertiary: color(t.text_tertiary),
            ghost: color(t.text_ghost),
            accent: color(t.accent),
            row_active: color(t.sidebar_row_active),
            border: color(t.border),
            row_hover: color(t.sidebar_row_hover),
            sidebar_item: color(t.sidebar_item_background),
            sidebar_text: color(t.sidebar_text),
            sidebar_muted: color(t.sidebar_text_muted),
            sidebar_border: color(t.sidebar_border),
            border_strong: color(t.border_strong),
            raised: color(t.raised),
            message: color(t.message),
            message_text: color(t.message_text),
            action: color(t.action),
            on_action: color(t.on_action),
            composer: color(t.composer),
            inset: color(t.inset),
            overlay: color(t.overlay),
            overlay_strong: color(t.overlay_strong),
            selection: color(t.selection),
            code_bg: color(t.code_bg),
            code_text: color(t.code_text),
            inverse: color(t.inverse),
            on_inverse: color(t.on_inverse),
            warning: color(t.warning),
            success: color(t.success),
            favorite: color(t.favorite),
            danger: color(t.danger),
            danger_soft: color(t.danger_soft),
            table: color(table.ground),
            table_head: color(table.head),
            table_head_text: color(table.head_text),
            table_rule: color(table.rule),
            kit: Kit::neutral(t.is_dark),
            theme,
        };
        look.kit = look.make_kit();
        look
    }

    /// The Kit (plan §2.7): derived from the canvas, text and accent, then
    /// every token Waku has its own value for set to it, translucent ones
    /// raw, and nothing re-solved for linear-light blending.
    fn make_kit(&self) -> Kit {
        let mut kit = Kit::from_palette(PaletteSeed { bg: self.canvas, fg: self.text, accent: self.accent });
        kit.blend_over = None;
        let c = &mut kit.c;
        (c.page, c.bg_base, c.bg_deep) = (self.canvas, self.canvas, self.inset);
        (c.layer_01, c.layer_02, c.surface_raised, c.layer_03, c.surface_float) = (self.sidebar, self.raised, self.raised, self.composer, self.composer);
        (c.text_base, c.text_strong, c.icon_base) = (self.text, self.text, self.text);
        (c.text_muted, c.text_weak, c.icon_muted) = (self.secondary, self.secondary, self.secondary);
        c.text_faint = self.tertiary;
        (c.icon_faint, c.icon_weaker) = (self.ghost, self.ghost);
        (c.bg_accent, c.text_accent, c.icon_accent, c.border_focus) = (self.accent, self.accent, self.accent, self.accent);
        // The send button: Waku's message action and the ink on it.
        (c.bg_icon_button_contrast, c.submit_fg, c.submit_icon) = (self.action, self.on_action, self.on_action);
        (c.border_muted, c.border_weak, c.border_base, c.border_strong) = (self.border, self.border, self.border, self.border_strong);
        (c.hover, c.surface_hover, c.pressed) = (self.overlay, self.overlay, self.overlay_strong);
        c.scrim = color(self.theme.backdrop());
        let state = |fg: Color, bg: Color| StateColors { bg, fg, border: fg, icon: fg };
        c.danger = state(self.danger, self.danger_soft);
        c.success = state(self.success, self.success.alpha(0.10));
        c.warning = state(self.warning, self.warning.alpha(0.10));
        kit
    }
}

/// gpui-component's table tokens in its Default Dark and Default Light
/// themes (`default-theme.json`: `table.background`, `list.head.background`,
/// which `table.head.background` falls back to, `table.head.foreground`,
/// `table.row.border`): the GPUI app's theme sync sets none of them.
struct TableTokens {
    ground: Rgba,
    head: Rgba,
    head_text: Rgba,
    rule: Rgba,
}

impl TableTokens {
    fn of(dark: bool) -> TableTokens {
        let alpha = |hex: u32, a: u32| Rgba::hex(hex).with_alpha(a as f32 / 255.0);
        if dark {
            TableTokens { ground: Rgba::hex(0x0a0a0a), head: alpha(0x171717, 0x66), head_text: Rgba::hex(0x525252), rule: alpha(0x262626, 0xb3) }
        } else {
            TableTokens { ground: Rgba::hex(0xffffff), head: Rgba::hex(0xfafafa), head_text: Rgba::hex(0x737373), rule: alpha(0xe5e5e5, 0xb3) }
        }
    }
}

/// GPUI's default line height, the golden ratio times the size: the
/// sidebar's and top bar's text, which names none of its own, sits in it.
const PHI: f32 = 1.618034;

/// Text at `size` and `weight` on GPUI's default line height.
const fn gpui(size: f32, weight: f32) -> TextStyle {
    TextStyle::new(size, weight).lh(size * PHI)
}

/// The top bar's title.
pub const HEADING: TextStyle = gpui(15.0, 600.0);
pub const SECTION: TextStyle = gpui(12.0, 500.0);
pub const ROW_TITLE: TextStyle = gpui(13.5, 400.0);
pub const ROW_TITLE_UNREAD: TextStyle = gpui(13.5, 600.0);
pub const ROW_PREVIEW: TextStyle = gpui(12.5, 400.0);
/// A sidebar row's age.
pub const AGE: TextStyle = gpui(11.0, 400.0);
pub const META: TextStyle = TextStyle::new(11.0, 400.0);
pub const SENDER: TextStyle = TextStyle::new(13.0, 600.0);
pub const BODY: TextStyle = TextStyle::new(14.0, 400.0).lh(20.0);
pub const NOTE: TextStyle = TextStyle::new(13.0, 400.0).lh(19.0);
/// The sidebar's 13 pt labels (nav rows, channels, teams, the filter).
pub const LABEL: TextStyle = gpui(13.0, 400.0);
pub const LABEL_STRONG: TextStyle = gpui(13.0, 600.0);
/// The sidebar's title.
pub const TITLE: TextStyle = gpui(14.0, 600.0);
/// The top bar's counts and states beside the title.
pub const SMALL: TextStyle = gpui(12.0, 400.0);
