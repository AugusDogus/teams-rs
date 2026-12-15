//! The look: rune-kit's [`Kit`] the window draws with, and the colours our
//! own surfaces take from it under the names the views have always read.
//!
//! OpenCode's theme (`rune_theme_opencode::kit`, as hokum and deadbolt
//! draw with it) is the default and is taken exactly. T3 Code's palettes
//! and the themes imported from VS Code (`teams_model::theme`, chosen in
//! the GPUI app's prefs.json, which both apps share) recolour it: their
//! colours become the Kit's, and the Kit keeps OpenCode's type, radii,
//! glyphs, shadows and motion. Contrast reshapes the text and borders of
//! any of them; glass (frosted floating surfaces, on until turned off)
//! is a choice of its own. The type the views share is here too:
//! OpenCode's, under the names the views use.

use std::cell::RefCell;
use std::rc::Rc;

use rune::{Color, TextStyle};
use rune_kit::{Kit, PaletteSeed, StateColors};
use teams_model::theme::{self as model, ImportedTheme, OPENCODE, Rgba};

use crate::prefs::Prefs;

/// The colours a view draws with, under the names the views have read
/// since the first build (the GPUI app's `Theme`'s, the first few shorter),
/// and the [`Kit`] they are the tokens of.
pub struct Look {
    pub dark: bool,
    /// Which look this is: a memo whose rows draw from it hashes it, so a
    /// change of theme, or of streamer mode, redraws them.
    pub rev: u64,
    /// Streamer mode: names scrambled and blurred, pictures blurred
    /// (`streamer`).
    pub streamer: bool,
    message_text_scale: f32,
    display: std::cell::Cell<(f32, bool)>,
    /// Whether floating surfaces (menus, dialogs, notices) are frosted
    /// glass ([`model::Theme::glass_surface`]) rather than the Kit's
    /// opaque raised surfaces.
    pub glass: bool,
    /// The chat pane's background (`canvas`).
    pub canvas: Color,
    pub sidebar: Color,
    /// `text`, `text_secondary`, `text_tertiary`, `text_ghost`.
    pub text: Color,
    pub secondary: Color,
    pub tertiary: Color,
    pub ghost: Color,
    /// The accent as a fill (a button, a dot, a selected edge).
    pub accent: Color,
    pub on_accent: Color,
    /// The accent as ink, for text on the canvas (OpenCode's lighter
    /// `text_accent` in the dark); a palette's own accent otherwise.
    pub accent_text: Color,
    /// The accent as a one-point edge on what is ours or in focus but not
    /// focused (our reaction chips, the org view's person; the GPUI app's
    /// `t.accent` there): OpenCode's `border_focus`, as it has always
    /// drawn them; a palette's accent, never its focus ring.
    pub accent_edge: Color,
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
    pub border_strong: Color,
    /// Cards and others' bubbles.
    pub raised: Color,
    /// Our own bubbles and their text.
    pub message: Color,
    pub message_text: Color,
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
    /// and the rules between rows and cells (rune-kit's `MarkdownStyle::
    /// from_kit` recipe, whose fields are its own).
    pub table: Color,
    pub table_head: Color,
    pub table_head_text: Color,
    pub table_rule: Color,
    /// What a dialog dims the window with: the Kit's scrim, or with glass
    /// the canvas the dialog's backdrop blurs (T3 Code's).
    pub scrim: Color,
    /// rune-kit's tokens.
    pub kit: Kit,
    /// The colours as the palettes' type, for what still reads them (the
    /// glass recipes, a backdrop): the palette's, or OpenCode's mapped onto
    /// it ([`theme_of_kit`]); its glass opacity 1 while glass is off.
    pub theme: model::Theme,
}

/// One of the palettes' sRGB colours as rune's linear one, alpha as it is.
pub fn color(c: Rgba) -> Color {
    let d = rune::color::srgb_decode;
    Color { r: d(c.r), g: d(c.g), b: d(c.b), a: c.a }
}

impl Look {
    pub fn chip_ink(&self, kind: model::chip::Kind, body: Color) -> Color {
        use model::chip::{is_dark, solve};
        let surface = |fill: Color| {
            let Rgba { r, g, b, .. } = rgba(fill);
            [f64::from(r), f64::from(g), f64::from(b)]
        };
        let canvas = surface(self.canvas);
        let composer = if self.glass { color(self.theme.glass_surface().surface) } else { self.kit.c.layer_01 };
        let over = |fill: Color| {
            let alpha = f64::from(fill.a);
            let rgb = surface(fill);
            std::array::from_fn(|index| rgb[index] * alpha + canvas[index] * (1.0 - alpha))
        };
        let bubble = over(self.message);
        let other_shade = is_dark(bubble) != is_dark(canvas);
        if other_shade && body == self.message_text && body != self.text {
            return body;
        }
        let mut surfaces = vec![canvas, over(composer), over(self.raised)];
        if !other_shade {
            surfaces.push(bubble);
        }
        color(solve(kind.accent(), &surfaces))
    }
}

/// A rune colour as the palettes' sRGB one.
pub fn rgba(c: Color) -> Rgba {
    let e = rune::color::srgb_encode;
    Rgba { r: e(c.r), g: e(c.g), b: e(c.b), a: c.a }
}

/// The disc behind a person's or chat's initials, and the initials' colour
/// (the GPUI app's `avatar_colors`): a hue of its own per key.
pub fn avatar(seed: &str) -> (Color, Color) {
    (color(Rgba::hsla(teams_model::avatar_hue(seed), 0.5, 0.45, 1.0)), Color::WHITE)
}

/// The palette a saved choice names for an appearance: T3 Code's built-in
/// ones and the imported ones; `None` is OpenCode's, for no choice, the
/// `opencode` id, or an id naming nothing this window has (the GPUI app
/// likewise draws its own palette for one it doesn't know).
pub fn palette_of(choice: Option<&str>, dark: bool, imported: &[ImportedTheme]) -> Option<model::Theme> {
    let id = choice.filter(|id| *id != OPENCODE)?;
    if let Some(p) = model::palette_for(Some(id), dark) {
        return Some(model::Theme::from_palette(p.colors(dark), dark));
    }
    imported.iter().find(|t| t.id == id && t.dark == dark).map(|t| model::Theme::from_palette(&t.colors, dark))
}

/// The colours a saved choice draws with, as the palettes' type: the
/// palette's, or OpenCode's ([`theme_of_kit`]). For a theme's preview.
pub fn theme_of(choice: Option<&str>, dark: bool, imported: &[ImportedTheme]) -> model::Theme {
    palette_of(choice, dark, imported).unwrap_or_else(|| theme_of_kit(rune_theme_opencode::kit(dark)))
}

/// OpenCode's Kit as the palettes' type, token by token (kit-plan §1.4):
/// the canvas is its base, the sidebar and insets its deep ground, cards
/// and others' bubbles its first layer and ours its second, the washes
/// its hover and press, the edges its borders, the text its four inks.
pub fn theme_of_kit(k: &Kit) -> model::Theme {
    let c = &k.c;
    let r = rgba;
    model::Theme {
        is_dark: k.dark,
        glass_opacity: 1.0,
        canvas: r(c.bg_base),
        sidebar: r(c.bg_deep),
        sidebar_item_background: r(c.pressed),
        sidebar_row_hover: r(c.hover),
        sidebar_row_active: r(c.pressed),
        sidebar_text: r(c.text_base),
        sidebar_text_muted: r(c.text_muted),
        raised: r(c.layer_01),
        message: r(c.layer_02),
        message_text: r(c.text_base),
        action: r(c.bg_icon_button_contrast),
        on_action: r(c.submit_fg),
        composer: r(c.layer_01),
        inset: r(c.bg_deep),
        overlay: r(c.hover),
        overlay_strong: r(c.pressed),
        border: r(c.border_base),
        border_strong: r(c.border_strong),
        sidebar_border: r(c.border_muted),
        text: r(c.text_base),
        text_secondary: r(c.text_muted),
        text_tertiary: r(c.text_faint),
        text_ghost: r(c.icon_faint),
        accent: r(c.bg_accent),
        focus: r(c.border_focus),
        selection: r(k.selection()),
        code_bg: r(c.layer_01),
        code_text: r(c.text_base),
        inverse: r(c.bg_inverse),
        on_inverse: r(c.text_inverse),
        warning: r(c.warning.fg),
        success: r(c.success.fg),
        success_fill: r(c.success.fg),
        favorite: r(rune_theme_opencode::scale("amber", k.dark, 9)),
        danger: r(c.danger.fg),
        danger_soft: r(c.danger.bg),
    }
}

/// What a look is made from: the appearance, the palette chosen for it,
/// the contrast, the glass and its opacity, streamer mode, and how the
/// window blends (the Kit's translucent tokens are resolved for it).
#[derive(Clone, PartialEq)]
struct Key {
    dark: bool,
    choice: Option<String>,
    contrast: u16,
    glass_opacity: u16,
    glass: Option<bool>,
    accent: Option<String>,
    panel_animation_ms: u16,
    message_text_size: u16,
    streamer: bool,
    use_24_hour: bool,
    srgb: bool,
}

type CachedLook = (Option<(Key, Rc<Look>)>, u64);

thread_local! {
    /// The look the last view drew with, and how many looks there have been.
    static CURRENT: RefCell<CachedLook> = const { RefCell::new((None, 0)) };
}

impl Look {
    /// The look `prefs` choose when the system's appearance is dark or
    /// not, streamer mode as they have it, made once per change of any,
    /// and the one [`Look::current`] gives until the next.
    pub fn install(prefs: &Prefs, system_dark: bool) -> Rc<Look> {
        teams_core::clock::install(prefs.use_24_hour);
        let dark = prefs.theme.is_dark(system_dark);
        let key = Key {
            dark,
            choice: if dark { prefs.dark_theme.clone() } else { prefs.light_theme.clone() },
            contrast: prefs.contrast,
            glass_opacity: prefs.glass_opacity,
            glass: prefs.glass,
            accent: prefs.accent_color.clone(),
            panel_animation_ms: prefs.panel_animation_ms,
            message_text_size: crate::settings::Dial::MessageTextSize.get(prefs),
            streamer: prefs.streamer_mode,
            use_24_hour: prefs.use_24_hour,
            srgb: rune::theme::blends_srgb(),
        };
        CURRENT.with(|current| {
            let mut current = current.borrow_mut();
            if let Some((cached, look)) = &current.0
                && *cached == key
            {
                return look.clone();
            }
            current.1 += 1;
            let look = Rc::new(Look { streamer: key.streamer, ..Look::of_prefs(prefs, dark, current.1) });
            current.0 = Some((key, look.clone()));
            look
        })
    }

    /// The look the window last drew with (OpenCode's dark one before any).
    pub fn current() -> Rc<Look> {
        let installed = CURRENT.with(|current| current.borrow().0.as_ref().map(|(_, look)| look.clone()));
        installed.unwrap_or_else(|| Rc::new(Look::opencode(true, model::Look { contrast: 100, glass_opacity: 100 }, false, 0)))
    }

    /// A quote's edge, in a message and in the box: the accent as ink, so
    /// what is quoted is told at a glance from what is said about it
    /// (Augie, 2026-12-09, of answering a long message point by point).
    pub fn quote_edge(&self) -> Color {
        self.accent_text
    }

    /// A quote's ground: a wash of its edge's colour.
    pub fn quote_ground(&self) -> Color {
        self.accent_text.alpha(0.14)
    }

    /// A quote's words: stepped back from the words around them.
    pub fn quote_ink(&self) -> Color {
        self.secondary
    }

    /// Tint the secondary text in palette space so a receipt under a link
    /// stays distinct from the link's full accent.
    pub fn seen_ink(&self) -> Color {
        color(Rgba::mix(rgba(self.secondary), rgba(self.accent_text), 0.2))
    }

    /// The look `prefs` choose for the appearance `dark`.
    pub fn of_prefs(prefs: &Prefs, dark: bool, rev: u64) -> Look {
        let choice = if dark { prefs.dark_theme.as_deref() } else { prefs.light_theme.as_deref() };
        // Glass is on until turned off, under every theme.
        let glass = prefs.glass.unwrap_or(true);
        let mut look = match palette_of(choice, dark, &prefs.imported_themes) {
            None => Look::opencode(dark, prefs.look(), glass, rev),
            Some(theme) => Look::palette(theme.with_look(prefs.look()), glass, rev),
        };
        if let Some(accent) = prefs.accent_color.as_deref().and_then(rune_kit::Hsv::from_hex) {
            look.apply_accent(accent);
        }
        look.message_text_scale = f32::from(crate::settings::Dial::MessageTextSize.get(prefs)) / f32::from(crate::prefs::DEFAULT_MESSAGE_TEXT_SIZE);
        let ms = prefs.panel_animation_ms.min(crate::settings::Dial::PanelAnimation.range().1);
        look.kit.motion.disclosure = if ms == 0 { rune::Spring::NONE } else { look.kit.motion.disclosure.with_duration(f32::from(ms) / 1000.0) };
        look
    }

    pub(crate) fn note_display(&self, scale: f32, reduced: bool) {
        self.display.set((scale, reduced));
    }

    pub(crate) fn paint(&self) -> anomaly_rune_ui::Paint<'_> {
        use anomaly_rune_ui::{DensityProfile, Paint};
        let (scale, reduced) = self.display.get();
        Paint { k: &self.kit, host_surfaces: true, ..Paint::new(self.dark, DensityProfile::Utility, scale).with_reduced_motion(reduced) }
    }

    pub(crate) fn hint(&self, key: &str, caps: &[impl AsRef<str>]) -> rune::El {
        anomaly_rune_ui::surface::mini_caps(self.paint(), key, caps, 18.0)
            .label(caps.iter().map(AsRef::as_ref).collect::<Vec<_>>().join(" "))
    }

    pub fn message_font(&self, style: TextStyle) -> TextStyle {
        TextStyle {
            size: style.size * self.message_text_scale,
            line_height: style.line_height * self.message_text_scale,
            ..style
        }
    }

    fn apply_accent(&mut self, choice: rune_kit::Hsv) {
        use model::chip::{oklch_of, solve};
        let rgb = |c: Color| {
            let c = rgba(c);
            [c.r, c.g, c.b].map(f64::from)
        };
        let accent = oklch_of(rgb(choice.to_color()));
        let ink = color(solve(accent, &[rgb(self.canvas), rgb(self.raised)]));
        let fill = color(solve(accent, &[rgb(self.canvas), rgb(self.sidebar)]));
        let on_fill = crate::chrome::ink_on(&self.kit, fill);
        self.accent = fill;
        self.on_accent = on_fill;
        self.accent_text = ink;
        self.accent_edge = fill;
        let c = &mut self.kit.c;
        (c.bg_accent, c.text_accent, c.icon_accent, c.border_focus) = (fill, ink, ink, fill);
        (c.bg_icon_button_contrast, c.submit_fg, c.submit_icon, c.knob_on) = (fill, on_fill, on_fill, on_fill);
        self.selection = self.kit.selection();
        (self.theme.accent, self.theme.focus, self.theme.action, self.theme.on_action, self.theme.selection) =
            (rgba(fill), rgba(fill), rgba(fill), rgba(on_fill), rgba(self.selection));
    }

    /// OpenCode's look: its Kit exactly, our colours its tokens; under a
    /// contrast other than 100 its text and borders reshaped as a
    /// palette's are.
    pub fn opencode(dark: bool, look: model::Look, glass: bool, rev: u64) -> Look {
        let oc = rune_theme_opencode::kit(dark);
        let theme = theme_of_kit(oc).with_look(look);
        let c = &oc.c;
        let mut out = Look {
            dark,
            rev,
            streamer: false,
            message_text_scale: 1.0,
            display: std::cell::Cell::new((1.0, false)),
            glass,
            canvas: c.bg_base,
            sidebar: c.bg_deep,
            text: c.text_base,
            secondary: c.text_muted,
            tertiary: c.text_faint,
            ghost: c.icon_faint,
            accent: c.bg_accent,
            on_accent: Color::WHITE,
            accent_text: c.text_accent,
            accent_edge: c.border_focus,
            row_active: c.pressed,
            border: c.border_base,
            row_hover: c.hover,
            sidebar_item: c.pressed,
            sidebar_text: c.text_base,
            sidebar_muted: c.text_muted,
            border_strong: c.border_strong,
            raised: c.layer_01,
            message: c.layer_02,
            message_text: c.text_base,
            inset: c.bg_deep,
            overlay: c.hover,
            overlay_strong: c.pressed,
            selection: oc.selection(),
            code_bg: c.layer_01,
            code_text: c.text_base,
            inverse: c.bg_inverse,
            on_inverse: c.text_inverse,
            warning: c.warning.fg,
            success: c.success.fg,
            favorite: rune_theme_opencode::scale("amber", dark, 9),
            danger: c.danger.fg,
            danger_soft: c.danger.bg,
            table: c.bg_base,
            table_head: c.layer_01,
            table_head_text: c.text_base,
            table_rule: c.border_muted,
            scrim: if glass { color(theme.backdrop()) } else { c.scrim },
            kit: oc.clone(),
            theme: if glass { theme } else { model::Theme { glass_opacity: 1.0, ..theme } },
        };
        // A kit dialog dims the window as ours do.
        out.kit.c.scrim = out.scrim;
        if look.contrast != 100 {
            out.contrast_from(&theme);
            let ink = (out.text, out.secondary, out.tertiary, out.ghost, out.border, out.border_strong, color(theme.sidebar_border));
            let k = &mut out.kit.c;
            (k.text_base, k.text_strong, k.icon_base, k.std_text) = (ink.0, ink.0, ink.0, ink.0);
            (k.text_muted, k.text_weak, k.icon_muted) = (ink.1, ink.1, ink.1);
            k.text_faint = ink.2;
            (k.icon_faint, k.icon_weaker) = (ink.3, ink.3);
            (k.border_base, k.border_strong, k.border_muted) = (ink.4, ink.5, ink.6);
        }
        out
    }

    /// The text and border colours `theme` reshaped for its contrast.
    fn contrast_from(&mut self, theme: &model::Theme) {
        self.text = color(theme.text);
        self.secondary = color(theme.text_secondary);
        self.tertiary = color(theme.text_tertiary);
        self.ghost = color(theme.text_ghost);
        self.sidebar_text = color(theme.sidebar_text);
        self.sidebar_muted = color(theme.sidebar_text_muted);
        self.message_text = color(theme.message_text);
        self.code_text = color(theme.code_text);
        self.table_head_text = self.text;
        self.border = color(theme.border);
        self.border_strong = color(theme.border_strong);
    }

    /// A palette's look (T3 Code's or an imported one, its contrast and
    /// glass opacity applied): its colours, and the Kit derived from its
    /// canvas, text and accent with every role it names set, in
    /// OpenCode's type, radii, glyphs, shadows and motion.
    pub fn palette(theme: model::Theme, glass: bool, rev: u64) -> Look {
        let t = &theme;
        let mut look = Look {
            dark: t.is_dark,
            rev,
            streamer: false,
            message_text_scale: 1.0,
            display: std::cell::Cell::new((1.0, false)),
            glass,
            canvas: color(t.canvas),
            sidebar: color(t.sidebar),
            text: color(t.text),
            secondary: color(t.text_secondary),
            tertiary: color(t.text_tertiary),
            ghost: color(t.text_ghost),
            accent: color(t.accent),
            on_accent: Color::WHITE,
            accent_text: color(t.accent),
            accent_edge: color(t.accent),
            row_active: color(t.sidebar_row_active),
            border: color(t.border),
            row_hover: color(t.sidebar_row_hover),
            sidebar_item: color(t.sidebar_item_background),
            sidebar_text: color(t.sidebar_text),
            sidebar_muted: color(t.sidebar_text_muted),
            border_strong: color(t.border_strong),
            raised: color(t.raised),
            message: color(t.message),
            message_text: color(t.message_text),
            inset: color(t.inset),
            overlay: color(t.overlay),
            overlay_strong: color(t.overlay_strong),
            selection: color(t.selection),
            code_bg: color(t.code_bg),
            code_text: color(t.code_text),
            inverse: color(t.inverse),
            on_inverse: color(t.on_inverse),
            warning: color(t.warning),
            // T3 Code's one emerald for every success, words and fills
            // alike (`--success`, which no theme of its sets), as the
            // Kit's (`make_kit`).
            success: color(t.success_fill),
            favorite: color(t.favorite),
            danger: color(t.danger),
            danger_soft: color(t.danger_soft),
            table: color(t.canvas),
            table_head: Color::TRANSPARENT,
            table_head_text: color(t.text),
            table_rule: Color::TRANSPARENT,
            scrim: color(t.backdrop()),
            kit: Kit::neutral(t.is_dark),
            theme: if glass { theme } else { model::Theme { glass_opacity: 1.0, ..theme } },
        };
        look.kit = look.make_kit(&look.theme);
        (look.table_head, look.table_rule) = (look.kit.c.layer_01, look.kit.c.border_muted);
        if !glass {
            look.scrim = look.kit.c.scrim;
        }
        look.kit.c.scrim = look.scrim;
        look
    }

    /// The Kit of a palette's look: derived from the canvas, text and
    /// accent, every token the palette has its own value for set to it
    /// (translucent ones as authored: the window blends in sRGB; those no
    /// view reads as a [`Look`] field, the composer's ground and the send
    /// button's, from the palette `t`), in OpenCode's shape.
    fn make_kit(&self, t: &model::Theme) -> Kit {
        let oc = rune_theme_opencode::kit(self.dark);
        let mut kit = Kit::from_palette(PaletteSeed { bg: self.canvas, fg: self.text, accent: self.accent });
        (kit.ty, kit.radius, kit.motion, kit.glyph, kit.invalid_text) = (oc.ty, oc.radius, oc.motion, oc.glyph, oc.invalid_text);
        // OpenCode's shadows, their rings in the palette's border.
        kit.elevation = oc.elevation.clone();
        kit.ring = Some(|c: &rune_kit::Palette| c.border_base);
        // The grounds and layers as OpenCode's map onto ours ([`theme_of_kit`]'s
        // inverse): the deep ground the sidebar's (the shell's frame, a
        // call's tiles), the first layer and the raised surface the cards'
        // (a field's ground, a segmented track, a menu), the second our
        // bubbles', so each sits a step off what it is drawn on.
        let c = &mut kit.c;
        (c.page, c.bg_base, c.bg_deep) = (self.canvas, self.canvas, self.sidebar);
        (c.layer_01, c.layer_02, c.surface_raised, c.layer_03, c.surface_float) = (self.raised, self.message, self.raised, color(t.composer), color(t.composer));
        (c.text_base, c.text_strong, c.icon_base) = (self.text, self.text, self.text);
        (c.text_muted, c.text_weak, c.icon_muted) = (self.secondary, self.secondary, self.secondary);
        c.text_faint = self.tertiary;
        (c.icon_faint, c.icon_weaker) = (self.ghost, self.ghost);
        (c.bg_accent, c.text_accent, c.icon_accent) = (self.accent, self.accent, self.accent);
        // The focus ring in the palette's `ring` (T3 Code's `--ring`), which
        // can differ from its accent (T3 Chat's dark: pink over crimson).
        c.border_focus = color(t.focus);
        // The send button: the palette's message action and the ink on it.
        (c.bg_icon_button_contrast, c.submit_fg, c.submit_icon) = (color(t.action), color(t.on_action), color(t.on_action));
        (c.border_muted, c.border_weak, c.border_base, c.border_strong) = (self.border, self.border, self.border, self.border_strong);
        (c.hover, c.surface_hover, c.pressed) = (self.overlay, self.overlay, self.overlay_strong);
        let state = |fg: Color, bg: Color| StateColors { bg, fg, border: fg, icon: fg };
        c.danger = state(self.danger, self.danger_soft);
        // Filled as T3 Code fills success, whatever the palette (its red is
        // the palette's `destructive`, its green its own emerald).
        let success = color(t.success_fill);
        c.success = state(success, success.alpha(0.10));
        c.warning = state(self.warning, self.warning.alpha(0.10));
        kit
    }
}

/// OpenCode's text styles (its `Type`, `rune_theme_opencode::kit`'s `ty`):
/// Inter at its variable weights, with the kit's tracking.
const fn inter(size: f32, weight: f32, line: f32, tracking: f32) -> TextStyle {
    TextStyle::new(size, weight).lh(line).tracking(tracking)
}

/// The kit's `ui`: controls and body copy, 13 on a 20 line.
const UI: TextStyle = inter(13.0, 440.0, 20.0, -0.04);
/// `ui_medium`: buttons, titles.
const UI_MEDIUM: TextStyle = inter(13.0, 530.0, 20.0, -0.04);
/// `small`: captions, 11 on a 12 line.
const SMALL_TYPE: TextStyle = inter(11.0, 440.0, 12.0, 0.05);
/// `body`: 14 on a 21 line, and its medium weight.
const BODY_TYPE: TextStyle = inter(14.0, 400.0, 21.0, 0.0);
const BODY_MEDIUM_TYPE: TextStyle = inter(14.0, 500.0, 21.0, 0.0);
/// `text_small`: 13 on 19.5.
const TEXT_SMALL: TextStyle = inter(13.0, 400.0, 19.5, 0.0);
/// `text_xsmall` and its medium weight: 12 on 18.
const TEXT_XSMALL: TextStyle = inter(12.0, 400.0, 18.0, 0.0);
const TEXT_XSMALL_MEDIUM: TextStyle = inter(12.0, 500.0, 18.0, 0.0);
/// Figures of one width, so counts and times don't shift as they change.
const TNUM: &str = "'tnum' 1";

/// The top bar's title.
pub const HEADING: TextStyle = UI_MEDIUM;
pub const SECTION: TextStyle = TEXT_XSMALL_MEDIUM;
pub const ROW_TITLE: TextStyle = UI;
pub const ROW_TITLE_UNREAD: TextStyle = UI_MEDIUM;
pub const ROW_PREVIEW: TextStyle = TEXT_XSMALL;
/// A sidebar row's age.
pub const AGE: TextStyle = SMALL_TYPE.features(TNUM);
pub const META: TextStyle = SMALL_TYPE.features(TNUM);
pub const SENDER: TextStyle = UI_MEDIUM;
pub const BODY: TextStyle = BODY_TYPE;
pub const NOTE: TextStyle = TEXT_SMALL;
/// The sidebar's 13 pt labels (nav rows, channels, teams, the filter).
pub const LABEL: TextStyle = UI;
pub const LABEL_STRONG: TextStyle = UI_MEDIUM;
/// The sidebar's title.
pub const TITLE: TextStyle = UI_MEDIUM;
/// The top bar's counts and states beside the title.
pub const SMALL: TextStyle = TEXT_XSMALL;
/// A caption: a divider's words, a receipt, a link's site, a file's kind.
pub const CAPTION: TextStyle = SMALL_TYPE;
/// The transcript's smaller lines (a quote, a pill, a call's or a
/// member's line, a forward's), and their medium weight (a quote's
/// author).
pub const XSMALL: TextStyle = TEXT_XSMALL;
pub const XSMALL_MEDIUM: TextStyle = TEXT_XSMALL_MEDIUM;
/// A channel post's subject.
pub const SUBJECT: TextStyle = BODY_MEDIUM_TYPE;
/// Code, in the code font.
pub const MONO: TextStyle = TextStyle::new(12.0, 400.0).mono().lh(18.0);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_text_styles_are_opencodes() {
        let ty = rune_theme_opencode::kit(true).ty;
        for (ours, theirs) in [
            (HEADING, ty.ui_medium),
            (SECTION, ty.text_xsmall_medium),
            (ROW_TITLE, ty.ui),
            (LABEL, ty.ui),
            (ROW_TITLE_UNREAD, ty.ui_medium),
            (LABEL_STRONG, ty.ui_medium),
            (SENDER, ty.ui_medium),
            (TITLE, ty.ui_medium),
            (ROW_PREVIEW, ty.text_xsmall),
            (SMALL, ty.text_xsmall),
            (AGE, ty.small.features(TNUM)),
            (META, ty.small.features(TNUM)),
            (BODY, ty.body),
            (NOTE, ty.text_small),
            (CAPTION, ty.small),
            (XSMALL, ty.text_xsmall),
            (XSMALL_MEDIUM, ty.text_xsmall_medium),
            (SUBJECT, ty.body_medium),
            (MONO, ty.mono),
        ] {
            assert_eq!(ours, theirs);
        }
    }

    #[test]
    fn no_choice_and_the_opencode_id_are_opencodes_kit_exactly() {
        for dark in [true, false] {
            let oc = rune_theme_opencode::kit(dark);
            for choice in [None, Some(OPENCODE.to_owned()), Some("builtin:no-such:dark".to_owned())] {
                let prefs = Prefs { dark_theme: choice.clone(), light_theme: choice, ..Prefs::default() };
                let look = Look::of_prefs(&prefs, dark, 1);
                assert_eq!(look.kit.c.bg_base, oc.c.bg_base);
                // Every colour token but the scrim, which over glass is
                // the dialog backdrop.
                let mut tokens = look.kit.c;
                tokens.scrim = oc.c.scrim;
                assert_eq!(format!("{tokens:?}"), format!("{:?}", oc.c), "every colour token");
                assert_eq!(look.kit.c.scrim, look.scrim);
                assert_eq!(format!("{:?}", look.kit.ty), format!("{:?}", oc.ty));
                assert_eq!((look.canvas, look.sidebar, look.raised, look.message), (oc.c.bg_base, oc.c.bg_deep, oc.c.layer_01, oc.c.layer_02));
                assert_eq!((look.text, look.secondary, look.tertiary, look.accent, look.accent_text), (oc.c.text_base, oc.c.text_muted, oc.c.text_faint, oc.c.bg_accent, oc.c.text_accent));
                // Glass is on until turned off, as under a palette and as
                // the GPUI app's surfaces always are; off, the Kit's own.
                assert!(look.glass, "glass is on unless turned off");
                let off = Look::of_prefs(&Prefs { glass: Some(false), ..prefs }, dark, 2);
                assert!(!off.glass);
                assert_eq!(format!("{:?}", off.kit.c), format!("{:?}", oc.c), "glass off: the Kit exactly");
                assert_eq!(off.scrim, oc.c.scrim);
                assert_eq!(off.theme.glass_opacity, 1.0, "what reads the glass draws opaque");
            }
        }
    }

    #[test]
    fn a_palette_recolours_opencodes_kit_and_keeps_its_shape() {
        let prefs = Prefs { dark_theme: Some("builtin:t3-chat:dark".to_owned()), ..Prefs::default() };
        let look = Look::of_prefs(&prefs, true, 1);
        let oc = rune_theme_opencode::kit(true);
        let t3 = palette_of(Some("builtin:t3-chat:dark"), true, &[]).unwrap_or_else(|| panic!("t3-chat's dark palette"));
        assert_eq!(look.kit.c.bg_base, color(t3.canvas));
        assert_eq!(look.kit.c.text_base, color(t3.text));
        assert_eq!(look.kit.c.bg_accent, color(t3.accent));
        assert_eq!(look.canvas, color(t3.canvas));
        assert_eq!(format!("{:?}", look.kit.ty), format!("{:?}", oc.ty));
        let mut motion = oc.motion;
        motion.disclosure = motion.disclosure.with_duration(f32::from(teams_model::motion::PANEL_MS) / 1000.0);
        assert_eq!(format!("{:?}{:?}", look.kit.radius, look.kit.motion), format!("{:?}{:?}", oc.radius, motion));
        assert!(std::ptr::eq(look.kit.glyph.close, oc.glyph.close) && std::ptr::eq(look.kit.glyph.search, oc.glyph.search));
        assert_eq!(look.kit.elevation.floating.len(), oc.elevation.floating.len());
        assert!(look.glass, "a palette's glass is on unless turned off");
        let off = Look::of_prefs(&Prefs { glass: Some(false), ..prefs }, true, 2);
        assert!(!off.glass && off.theme.glass_opacity == 1.0 && off.scrim == off.kit.c.scrim);
    }

    #[test]
    fn a_palettes_grounds_sit_on_the_kits_layers_as_opencodes_do() {
        // T3 Code's palette: in the dark its sidebar is darker than its
        // canvas and its cards lighter, as OpenCode's deep ground and first
        // layer are.
        let luminance = |c: Color| c.luminance();
        for choice in ["builtin:t3-chat:dark", "builtin:t3-chat:light"] {
            let dark = choice.ends_with(":dark");
            let prefs = Prefs { dark_theme: Some(choice.to_owned()), light_theme: Some(choice.to_owned()), ..Prefs::default() };
            let look = Look::of_prefs(&prefs, dark, 1);
            let c = &look.kit.c;
            assert_eq!((c.bg_deep, c.layer_01, c.layer_02, c.surface_raised), (look.sidebar, look.raised, look.message, look.raised), "{choice}");
            // Mapped back, the Kit names the palette's own grounds.
            let back = theme_of_kit(&look.kit);
            assert_eq!((color(back.sidebar), color(back.raised), color(back.message)), (look.sidebar, look.raised, look.message), "{choice}");
            if dark {
                assert!(luminance(c.layer_01) > luminance(c.bg_base), "{choice}: a field or track is a step above the canvas");
                assert!(luminance(c.layer_01) > luminance(c.bg_deep), "{choice}: and above the sidebar it sits in");
            }
        }
        let oc = rune_theme_opencode::kit(true);
        assert!(oc.c.layer_01.luminance() > oc.c.bg_base.luminance() && oc.c.bg_base.luminance() > oc.c.bg_deep.luminance(), "OpenCode's order, which a palette's follows");
    }

    #[test]
    fn contrast_reshapes_opencodes_text_and_borders_only() {
        let oc = rune_theme_opencode::kit(true);
        let prefs = Prefs { contrast: 150, ..Prefs::default() };
        let look = Look::of_prefs(&prefs, true, 1);
        assert_ne!(look.text, oc.c.text_base);
        assert_eq!(look.kit.c.text_base, look.text, "the kit's ink follows");
        assert_ne!(look.kit.c.border_base, oc.c.border_base);
        assert_eq!((look.canvas, look.kit.c.bg_base, look.accent), (oc.c.bg_base, oc.c.bg_base, oc.c.bg_accent));
    }
}
