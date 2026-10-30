//! The composer drawn as the GPUI app draws it (`ComposerView::render`,
//! `render_compose_context`, `render_pending_images`, `render_typing`,
//! `render_toast`): floating over the foot of the transcript, centred and
//! at most 900 pt wide, a frosted box with rounded corners whose text sits
//! over a row of controls (GIF, emoji, attach, the hint, and the round
//! send button, dimmed with nothing to send); over it the typing line, the
//! staged pictures and files, and the reply or edit bar; the mention
//! picker above the box's left edge.

use rune::{Align, Color, Cursor, El, PillStyle, Side, Span, SurfaceFit, TextStyle, Tx, auto_grow, col, el, icon, row, text, text_input};
use teams_core::util::{MarkupStyle, markup_spans};

use super::{Composer, Context, Note, PickerItem};
use crate::icons;
use crate::look::{self, Look, color};
use crate::media::Pic;
use crate::state::{Pane, Teams};
use crate::transcript::TypingLine;

/// The transcript column's cap, which the box keeps to.
pub const MAX_W: f32 = 900.0;
/// The air at the box's sides.
const SIDE_PAD: f32 = 20.0;
/// The box's corner radius, and how far down its column it starts.
const BOX_RADIUS: f32 = 22.0;
const BOX_TOP_GAP: f32 = 4.0;
/// The box's text.
const FIELD: TextStyle = look::BODY;
const HINT: TextStyle = TextStyle::new(11.0, 400.0).lh(14.0);
const BAR: TextStyle = TextStyle::new(12.0, 400.0).lh(16.0);
const BAR_TITLE: TextStyle = TextStyle::new(12.0, 500.0).lh(16.0);
const TYPING: TextStyle = TextStyle::new(12.0, 400.0).lh(16.0);
const ROW: TextStyle = TextStyle::new(13.0, 400.0).lh(18.0);
const LABEL: TextStyle = TextStyle::new(11.0, 400.0).lh(14.0);
const GIF: TextStyle = TextStyle::new(11.0, 700.0).lh(14.0);
const TOAST: TextStyle = TextStyle::new(12.5, 400.0).lh(17.0);
const DROP_TITLE: TextStyle = TextStyle::new(15.0, 600.0).lh(20.0);
const DROP_NOTE: TextStyle = TextStyle::new(12.0, 400.0).lh(16.0);

/// The key of `pane`'s composer, whose height the transcript keeps clear
/// below its last message.
pub fn key_path(pane: Pane) -> String {
    format!("{}/composer", pane.key())
}

/// The typing line: one text, or in streamer mode its names apart,
/// scrambled and blurred as names are drawn (the GPUI app's
/// `typing_line` leaves them in the clear).
fn typing_line(line: &TypingLine, t: &Look) -> El {
    if !t.streamer {
        return text(line.words()).key("typing").font(TYPING).color(t.secondary);
    }
    row().key("typing").children(line.pieces().into_iter().map(|(name, words)| {
        let piece = if name { t.name(words) } else { text(words) };
        piece.font(TYPING).color(t.secondary)
    }))
}

/// `pane`'s composer, its open conversation's, to pin over the foot of the
/// transcript; the typing line (`typing`) floats over it. Kit overlays
/// it builds (a PopupList of mentions) go into `_floating`, mounted over
/// the window (`chrome`).
pub fn view(s: &Teams, pane: Pane, typing: Option<TypingLine>, t: &Look, _floating: &mut Vec<El>) -> El {
    let c = s.composer(pane);
    let mut column = col().key("composer").w_full();
    if let Some(line) = typing {
        column = column.child(
            row().pin(Some(0.0), Some(-18.0), Some(0.0), None).justify_center().child(row().w_full().max_w(MAX_W).px(30.0).child(typing_line(&line, t))),
        );
    }
    if !c.staged.is_empty() {
        column = column.child(composer_column(staged(s, pane, c, t)));
    }
    if let Some(bar) = context_bar(pane, c, t) {
        column = column.child(composer_column(bar));
    }
    column = column.child(composer_box(s, pane, c, t));
    if let Some(picker) = picker(s, pane, c, t) {
        column = column.child(picker);
    }
    column
}

/// The box's column: centred, at most [`MAX_W`] wide, with the box's side
/// padding, so what sits over the box lines up with it.
fn composer_column(inner: El) -> El {
    row().w_full().px(SIDE_PAD).justify_center().child(col().w_full().max_w(MAX_W).child(inner))
}

fn composer_box(s: &Teams, pane: Pane, c: &Composer, t: &Look) -> El {
    let glass = t.theme.glass_surface();
    let rich = s.composer_rich();
    // While a send or an edit goes out the box takes no typing, its text
    // dimmed (the GPUI app's `Textarea::disabled(sending)`, drawn in the
    // muted colour); the field has the keyboard back once it lands.
    let sending = c.sending.is_some();
    let mut field = text_input(&c.edit, FIELD)
        .key("composer-input")
        .w_full()
        .color(if sending { t.secondary } else { t.text })
        .placeholder("Type a message, press Enter", t.tertiary)
        .caret(t.text, t.selection)
        .on_edit(move |s: &mut Teams| &mut s.ui.composer[pane.ix()].edit)
        .on_input_change(move |s: &mut Teams, _| s.composer_changed(pane))
        .on_input_key(move |s: &mut Teams, ev, tx| s.composer_key(pane, ev, tx))
        .on_input_paste(move |s: &mut Teams, content, _| s.paste_into_composer(pane, content))
        .on_submit(move |s: &mut Teams, tx| s.send(pane, tx))
        .on_secondary_press(move |s: &mut Teams, p, _| s.open_field_menu(crate::menus::field::Field::Composer(pane), (p.x, p.y)));
    if rich {
        let (spans, strikes) = decorations(&c.edit.text, t);
        let (accent, text_color, streamer) = (t.accent, t.text, t.streamer);
        field = field.decorations(spans).pill_style(move |id| {
            let glyph: &'static rune::Icon = if id.starts_with("image:") { &icons::IMAGE } else { &icons::USERS };
            // A mention's name is the draft's own text, which streamer
            // mode can't scramble: its chip is drawn without it (the GPUI
            // app's draws it smudged).
            let ink = if streamer && !id.starts_with("image:") { text_color.alpha(0.0) } else { text_color };
            PillStyle::new().bg(accent.alpha(0.16)).fg(ink).icon(glyph)
        });
        // After everything else on the field, which would otherwise lay
        // its own (none) over them.
        for (start, end) in strikes {
            field = field.strike(start, end, None);
        }
    }
    let text_area = col().w_full().min_h(70.0).child(auto_grow(field, 1, 8));
    let text_area = if sending { text_area.inert() } else { text_area };
    let can_send = c.sending.is_none() && c.has_content();
    let send = col()
        .key("composer-send")
        .size(32.0, 32.0)
        .radius(16.0)
        .center()
        .fill(t.action)
        .child(icon(&icons::SEND, 15.0).color(t.on_action));
    let send = if can_send { send.cursor(Cursor::Pointer).on_press_tx(move |s: &mut Teams, tx| s.send(pane, tx)) } else { send.opacity(0.3) };
    let gif = row()
        .key("composer-gif")
        .h(28.0)
        .px(6.0)
        .radius(7.0)
        .center()
        .hover(t.overlay)
        .press(t.overlay_strong)
        .cursor(Cursor::Pointer)
        .child(text("GIF").font(GIF).color(t.secondary))
        .on_press(move |s: &mut Teams| s.open_gif_picker(pane, "composer-gif".to_owned()));
    let emoji = tool("composer-emoji", &icons::SMILE_PLUS, t).on_press(move |s: &mut Teams| s.open_composer_emoji(pane));
    let attach = tool("composer-attach", &icons::PAPERCLIP, t).on_press_tx(move |s: &mut Teams, tx: &mut Tx| s.attach(pane, tx));
    let tools = row().gap(2.0).ml(-6.0).grow(1.0).min_w(0.0).items_center().child(gif).child(emoji).child(attach).child(hint(s, pane, c, t));
    let controls = row().w_full().pt(6.0).items_center().child(tools).child(send);
    let mut b = col()
        .key("composer-box")
        .w_full()
        .radius(BOX_RADIUS)
        .border(1.0, color(glass.outline))
        .fill(color(glass.surface))
        .backdrop_blur(glass.blur)
        .px(14.0)
        .pt(10.0)
        .pb(8.0)
        .child(text_area)
        .child(controls);
    // The theme's own shadow only (none in the dark), not the deep one
    // floating panels fall back on, and in the dark a hair of light along
    // the top edge inside, 16 pt in from each side, as the GPUI app's box.
    if let Some(sh) = glass.shadow {
        b = b.box_shadow(rune::Shadow { x: sh.x, y: sh.y, blur: sh.blur, spread: sh.spread, color: color(sh.color), inset: sh.inset });
    }
    if let Some(light) = glass.highlight {
        b = b.child(el().key("composer-highlight").pin(Some(16.0), Some(1.0), Some(16.0), None).h(1.0).fill(color(light)));
    }
    row().w_full().px(SIDE_PAD).justify_center().child(col().w_full().max_w(MAX_W).pt(BOX_TOP_GAP).pb(12.0).child(b))
}

/// A 28 pt tool button.
fn tool(key: &str, glyph: &'static rune::Icon, t: &Look) -> El {
    col().key(key).size(28.0, 28.0).radius(7.0).center().hover(t.overlay).press(t.overlay_strong).cursor(Cursor::Pointer).child(icon(glyph, 16.0).color(t.secondary))
}

/// The line beside the tools: what went wrong, else that this copy may not
/// send here, else the GPUI app's hint once there is text.
fn hint(s: &Teams, pane: Pane, c: &Composer, t: &Look) -> El {
    let (line, tint, shown) = match &c.note {
        Some(Note::Refused(why)) => (why.clone(), t.warning, true),
        Some(Note::Problem(why)) => (why.clone(), t.danger, true),
        // The call's chat panel has no room for a line beside the buttons
        // (the GPUI app's `narrow`): neither the hint nor the observer's.
        None if pane == Pane::Meeting => (String::new(), t.ghost, false),
        None if s.svc.online() && !s.can_send_here(pane) => ("Read-only copy: only your notes chat takes messages from it".to_owned(), t.tertiary, true),
        None => ("Enter to send · Shift+Enter for a new line".to_owned(), t.ghost, !c.edit.text.trim().is_empty()),
    };
    let label = text(line).key("composer-hint").font(HINT).color(if shown { tint } else { Color::TRANSPARENT }).truncate();
    col().ml(10.0).grow(1.0).min_w(0.0).child(label)
}

/// The box's markdown as it will look: each span of the send's rules
/// (`markup_spans`), markers included, styled; strike-through apart, as
/// byte ranges, which spans don't carry.
fn decorations(text: &str, t: &Look) -> (Vec<Span>, Vec<(usize, usize)>) {
    let mut spans = Vec::new();
    let mut strikes = Vec::new();
    for (range, marks) in markup_spans(text) {
        let mut span = Span::new(range.start, range.end);
        if marks.has(MarkupStyle::BOLD) {
            span = span.weight(700.0);
        }
        if marks.has(MarkupStyle::ITALIC) {
            span = span.italic();
        }
        if marks.has(MarkupStyle::UNDERLINE) {
            // The text's own colour (rune's convention for a clear one).
            span.underline = Some(Color::TRANSPARENT);
        }
        if marks.has(MarkupStyle::LINK) {
            span.color = Some(t.accent);
            span.underline = Some(t.accent);
        }
        if marks.has(MarkupStyle::CODE) {
            span = span.mono();
            span.color = Some(t.code_text);
            span.bg = Some(t.code_bg);
        }
        if marks.has(MarkupStyle::STRIKE) {
            strikes.push((range.start, range.end));
        }
        spans.push(span);
    }
    (spans, strikes)
}

/// The bar attached over the box: an edit, or a reply (who and what).
fn context_bar(pane: Pane, c: &Composer, t: &Look) -> Option<El> {
    // T3 Code's attached banner, as the GPUI app's: inset by the box's
    // corner radius, its top corners 16 pt, the box's glass and outline,
    // and running 1 pt into the box (drawn over it) with no bottom edge.
    // rune's border is a whole ring, so the outline is a ring on a child
    // reaching past the bar's foot, which the bar's clip cuts off.
    const TOP: [f32; 4] = [16.0, 16.0, 0.0, 0.0];
    let bar = |title: &str, detail: Option<El>| {
        let glass = t.theme.glass_surface();
        let outline = el().key("compose-context-edge").pin(Some(0.0), Some(0.0), Some(0.0), Some(-1.0)).corners(TOP).border(1.0, color(glass.outline)).inert();
        row()
            .key("compose-context")
            .mx(BOX_RADIUS)
            .mb(-(BOX_TOP_GAP + 1.0))
            .px(4.0)
            .pt(5.0)
            .pb(6.0)
            .min_h(24.0)
            .gap(4.0)
            .items_center()
            .corners(TOP)
            .clip_corners(TOP)
            .fill(color(glass.surface))
            .backdrop_blur(glass.blur)
            .child(outline)
            .child(text(title).font(BAR_TITLE).color(t.text).pl(6.0))
            .child(col().grow(1.0).min_w(0.0).children(detail))
    };
    let cancel = |t: &Look| {
        col().key("compose-ctx-cancel").size(24.0, 24.0).radius(8.0).center().hover(t.overlay).cursor(Cursor::Pointer).child(icon(&icons::X, 14.0).color(t.secondary))
    };
    let detail = match &c.context {
        Context::New => return None,
        Context::Edit(_) => bar("Editing message", None),
        Context::Reply(r) => {
            let preview: String = r.preview.chars().take(80).collect();
            let who = row()
                .min_w(0.0)
                .gap(4.0)
                .child(t.name(&r.author).font(BAR_TITLE).color(t.text))
                .child(text(preview).font(BAR).color(t.secondary).truncate().shrink());
            bar("Replying to", Some(who))
        }
    };
    Some(detail.child(cancel(t).on_press(move |s: &mut Teams| s.cancel_compose_context(pane))))
}

/// The staged pictures' thumbnails and the staged files, each with its
/// mask and its remove button and the name it goes out under.
fn staged(s: &Teams, pane: Pane, c: &Composer, t: &Look) -> El {
    let mut strip = row().key("staged").mx(4.0).mt(4.0).mb(2.0).gap(8.0).flex_wrap();
    let corner = |key: String, glyph: &'static rune::Icon, on: bool| {
        col()
            .key(key)
            .size(20.0, 20.0)
            .radius(10.0)
            .center()
            .fill(if on { t.accent } else { Color::BLACK.alpha(0.6) })
            .cursor(Cursor::Pointer)
            .child(icon(glyph, 12.0).color(Color::WHITE))
    };
    let card = |key: String, frame: El, name: &str, anonymised: bool| {
        col()
            .key(key)
            .w(132.0)
            .gap(3.0)
            .child(frame)
            .child(text(name).font(LABEL).color(if anonymised { t.tertiary } else { t.secondary }).truncate().px(2.0))
    };
    for (ix, im) in c.staged.images.iter().enumerate() {
        let mut frame = col().h(80.0).w_full().radius(8.0).border(1.0, t.border).fill(t.inset).clip_rounded(8.0);
        if let Some(picture) = s.m.read().media.picture(&Pic::Message(im.id.clone())) {
            frame = frame.child(el().w_full().h_full().pixels_fit(picture.pixels(), SurfaceFit::Fill));
        }
        let buttons = row()
            .pin(None, Some(3.0), Some(3.0), None)
            .gap(3.0)
            .child(corner(format!("anon-img-{ix}"), &icons::VENETIAN_MASK, im.name.anonymise).help(mask_help(im.name.anonymise)).on_press(move |s: &mut Teams| s.toggle_anonymise(pane, false, ix)))
            .child(corner(format!("rm-img-{ix}"), &icons::X, false).on_press(move |s: &mut Teams| s.remove_staged_image(pane, ix)));
        strip = strip.child(card(format!("staged-img-{ix}"), frame.child(buttons), im.name.upload(), im.name.anonymise));
    }
    for (ix, f) in c.staged.files.iter().enumerate() {
        let ext = f.name.own.rsplit_once('.').map(|(_, e)| e.to_uppercase()).unwrap_or_default();
        let buttons = row()
            .pin(None, Some(3.0), Some(3.0), None)
            .gap(3.0)
            .child(corner(format!("anon-file-{ix}"), &icons::VENETIAN_MASK, f.name.anonymise).help(mask_help(f.name.anonymise)).on_press(move |s: &mut Teams| s.toggle_anonymise(pane, true, ix)))
            .child(corner(format!("rm-file-{ix}"), &icons::X, false).on_press(move |s: &mut Teams| s.remove_staged_file(pane, ix)));
        let frame = col()
            .h(80.0)
            .w_full()
            .radius(8.0)
            .border(1.0, t.border)
            .fill(t.inset)
            .center()
            .gap(4.0)
            .child(icon(&icons::FILE, 26.0).color(t.tertiary))
            .child(text(ext).font(TextStyle::new(10.5, 600.0).lh(13.0)).color(t.tertiary))
            .child(buttons);
        strip = strip.child(card(format!("staged-file-{ix}"), frame, f.name.upload(), f.name.anonymise));
    }
    strip
}

/// A staged attachment's mask's tooltip: which name it goes out under,
/// and what a press does (the GPUI app's).
fn mask_help(anonymised: bool) -> &'static str {
    if anonymised { "Sent under a made-up name; click to send its real name" } else { "Sent under its real name; click to make one up" }
}

/// The picker over the box's left edge: the people matching what is
/// typed, the chosen one lit; a press puts one in.
fn picker(s: &Teams, pane: Pane, c: &Composer, t: &Look) -> Option<El> {
    let picker = c.picker.as_ref()?;
    // The menus' panel and glass, shadows and all (the GPUI app's
    // `menu::panel`).
    let mut list = crate::menu::glass(t, col().key("composer-picker").w(280.0).padding(4.0).gap(1.0).radius(8.0));
    for (ix, item) in picker.items.iter().enumerate() {
        let mut r = row().key(format!("pick-{ix}")).gap(8.0).items_center().px(10.0).py(5.0).radius(6.0).hover(t.overlay).cursor(Cursor::Pointer);
        if ix == picker.selected {
            r = r.fill(t.overlay);
        }
        r = match item {
            PickerItem::Person { id, name } => {
                let picture = s.m.read().media.picture(&Pic::Avatar(id.clone()));
                r.child(crate::avatar::person(name, id, picture.as_ref(), 22.0)).child(t.name(name).font(ROW).color(t.text).truncate().shrink())
            }
        };
        list = list.child(r.on_press(move |s: &mut Teams| s.pick(pane, ix)));
    }
    Some(col().pl(16.0).anchored("composer-box", Side::Top, Align::Start, 6.0).child(list))
}

/// `pane`'s drop zone while files are dragged over it (the GPUI app's
/// `render_drop_zone`): a dashed frame in the accent over the transcript
/// and the box, 10 pt in, with what dropping does. It takes nothing: the
/// pane under it takes the drop.
pub fn drop_zone(s: &Teams, pane: Pane, t: &Look) -> Option<El> {
    let title = s.m.read().panes[pane.ix()].conv.as_ref().filter(|_| s.composer(pane).drop_over > 0)?.title.clone();
    let card = col()
        .key("drop-zone-card")
        .items_center()
        .gap(8.0)
        .px(24.0)
        .py(18.0)
        .radius(12.0)
        .fill(t.raised)
        .border(1.0, t.border_strong)
        .child(icon(&icons::PAPERCLIP, 28.0).color(t.accent))
        .child(text("Drop to attach").font(DROP_TITLE).color(t.text))
        .child(row().child(text("Staged on the message to ").font(DROP_NOTE).color(t.tertiary)).child(t.name(&title).font(DROP_NOTE).color(t.tertiary)));
    Some(
        col()
            .key("drop-zone")
            .pin(Some(10.0), Some(10.0), Some(10.0), Some(10.0))
            .radius(12.0)
            .border(2.0, t.accent)
            .border_dash(6.0, 4.0)
            .fill(t.accent.alpha(0.08))
            .center()
            .inert()
            .child(card),
    )
}

/// The toast over the foot of the transcript, above the box: its line,
/// Retry while it is about a send that failed, and its close.
pub fn toast(s: &Teams, pane: Pane, bottom: f32, t: &Look) -> Option<El> {
    let c = s.composer(pane);
    let toast = c.toast.as_ref()?;
    // On the glass, shadows and all (the GPUI app's `t.glass`).
    let mut body = crate::menu::glass(t, row().key("toast").gap(10.0).items_center().px(12.0).py(7.0).radius(9.0))
        .child(text(&toast.text).key("toast-text").font(TOAST).color(t.text).wrap().max_w(520.0));
    if c.failed.is_some() {
        body = body.child(
            row()
                .key("toast-retry")
                .px(8.0)
                .py(2.0)
                .radius(6.0)
                .hover(t.overlay)
                .press(t.overlay_strong)
                .cursor(Cursor::Pointer)
                .child(text("Retry").font(TOAST).color(t.accent))
                .on_press(move |s: &mut Teams| s.retry_failed_send(pane)),
        );
    }
    body = body.child(
        col().key("toast-close").padding(2.0).radius(4.0).hover(t.overlay).cursor(Cursor::Pointer).child(icon(&icons::X, 12.0).color(t.tertiary)).on_press(move |s: &mut Teams| s.close_toast(pane)),
    );
    // It pops in 6 points from below, as the GPUI app's toast.
    Some(row().key("toast-row").pin(Some(0.0), None, Some(0.0), Some(bottom)).justify_center().transition(crate::motion::pop_in(0.0, 6.0)).child(body))
}

impl Teams {
    /// The box's emoji button: the emoji grid for the composer (the
    /// reaction picker's layer), anchored to the button.
    pub fn open_composer_emoji(&mut self, pane: Pane) {
        self.open_reaction_picker(pane, crate::layers::PickerFor::Composer, "composer-emoji".to_owned());
    }
}
