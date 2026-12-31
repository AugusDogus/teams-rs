//! The composer as the GPUI app lays it out (`ComposerView::render`,
//! `render_compose_context`, `render_pending_images`, `render_typing`,
//! `render_toast`), in rune-kit's look: floating over the foot of the
//! transcript, centred and at most 720 pt wide, a box on the Kit's first
//! layer (the glass while glass is on) whose text sits over a row of the
//! kit's buttons (GIF, emoji, attach, the hint, and Send, dimmed with
//! nothing to send), none of which takes the box's keyboard; over it the
//! typing line, the staged pictures and files, and the reply or edit bar;
//! the mention list (`suggestions::list`) over the box's left edge. The box
//! stays rune's own text input, not the kit's TextArea, which has no paste
//! hook or strike-through (`docs/app.md`, gap G8).

use std::ops::Range;

use rune::{Align, Color, El, LineFill, PillStyle, Side, Span, SurfaceFit, TextHighlight, TextStyle, Tx, col, el, icon, row, text, text_input};
use anomaly_rune_ui::{Button, ButtonSize, ButtonTone};
use rune_kit::{ControlSize, IconButton, IconButtonVariant};
use teams_core::util::MarkupStyle;

use super::{Composer, Context, Note, PickerItem};
use crate::chrome;
use crate::icons;
use crate::layers::PickerFor;
use crate::look::{self, Look, color};
use crate::media::{Pic, lightbox::Viewed};
use crate::state::{Pane, Teams};
use crate::suggestions::{self, Hang};
use crate::transcript::TypingLine;

/// The transcript column's cap, which the box keeps to.
pub const MAX_W: f32 = 720.0;
pub(super) const BOX_RADIUS: f32 = 16.0;
/// The air at the box's sides.
pub(crate) const SIDE_PAD: f32 = 22.0;
/// How far down its column the box starts.
const BOX_TOP_GAP: f32 = 4.0;
/// How tall the tabs on the box's top edge stand (who is typing, the
/// stash's).
pub(super) const TAB_H: f32 = 20.0;
/// How far a banner over the box reaches under the edge of what it stands
/// on, so the two read as one panel.
const OVERLAP: f32 = BOX_TOP_GAP + 1.0;

/// The key of `pane`'s composer, whose height the transcript keeps clear
/// below its last message.
pub fn key_path(pane: Pane) -> String {
    format!("{}/composer", pane.key())
}

/// The typing line: one text, or in streamer mode its names apart,
/// scrambled and blurred as names are drawn (the GPUI app's
/// `typing_line` leaves them in the clear).
fn typing_line(line: &TypingLine, t: &Look) -> El {
    let font = t.kit.ty.text_xsmall;
    if !t.streamer {
        return text(line.words()).key("typing").font(font).color(t.secondary);
    }
    row().key("typing").children(line.pieces().into_iter().map(|(name, words)| {
        let piece = if name { t.name(words) } else { text(words) };
        piece.font(font).color(t.secondary)
    }))
}

/// `pane`'s composer, its open conversation's, to pin over the foot of the
/// transcript; the typing line (`typing`) floats over it. Its mention list
/// (a kit PopupList) goes into `floating`, mounted over the window
/// (`chrome`).
pub fn view(s: &Teams, pane: Pane, typing: Option<TypingLine>, t: &Look, floating: &mut Vec<El>) -> El {
    let c = s.composer(pane);
    let mut column = col().key("composer").w_full();
    if s.notification_only(pane) {
        let note = anomaly_rune_ui::Callout::new("bot-read-only", anomaly_rune_ui::Tone::Neutral, "You cannot send messages to this bot");
        return column.pt(BOX_TOP_GAP).pb(16.0).child(composer_column(note.build(t.paint())));
    }
    // WebGL can show the scrolled transcript through the gaps around the
    // avatar and text field. Fade it out just above the floating tabs.
    #[cfg(target_arch = "wasm32")]
    if !s.ui.at_bottom[pane.ix()] {
        column = column.fill(t.canvas).child(el().pin(Some(0.0), Some(-TAB_H), Some(0.0), None).h(TAB_H).gradient(t.canvas.alpha(0.0), t.canvas).inert());
    }
    // A tab on the box's own surface, as the GPUI app's: bare words here
    // sat on whatever message had scrolled under them.
    let typing = typing.map(|line| {
        let sf = surface(t);
        let tab = row().key("typing-tab").h(TAB_H).px(8.0).items_center().corners([8.0, 8.0, 0.0, 0.0]).fill(sf.fill).border_sides([1.0, 1.0, 0.0, 1.0], sf.outline).child(typing_line(&line, t));
        tab.backdrop_blur(sf.blur)
    });
    let (stash, stash_tab) = if pane != Pane::Forward { super::stash::dock(s, pane, t) } else { (None, None) };
    let card = super::suggested::card(s, pane, t);
    // What is as wide as the box over it: a draft's banner, the stash's
    // list, the staged files. Under any of them the reply's bar is as
    // wide with its top corners square, so they read as one panel, and
    // the small tabs (who is typing, the stash's) stand on that panel's
    // top edge, clear of its round corners (the GPUI app's
    // `render_composer_dock`: the stash's tab sat on the corner, and a
    // round-cornered bar under a banner left the banner's sides hanging).
    let banner = card.is_some() || stash.is_some();
    let wide = banner || c.has_strip();
    let bar = context_bar(pane, c, t, wide);
    let tabs = |inset: f32, sink: f32, typing: Option<El>, stash_tab: Option<El>| {
        // Over the column's top edge and taking no height, so the
        // transcript stays where it is as typing comes and goes; `sink`
        // points down it, a point into what they stand on.
        let tabs = row().w_full().items_end().children(typing).child(el().grow(1.0)).children(stash_tab);
        row().key("tab-dock").pin(Some(0.0), Some(sink - TAB_H), Some(0.0), None).h(TAB_H).items_end().child(composer_column(tabs.px(inset)))
    };
    let any_tab = typing.is_some() || stash_tab.is_some();
    if wide {
        if any_tab {
            column = column.child(tabs(2.0 * BOX_RADIUS, 1.0, typing, stash_tab));
        }
        // The banners over the box give way to it: where the pane is too
        // short for all of them (five pictures in a narrow pane stand a
        // row each) they keep what height is left and scroll, and the box
        // stays where it can be typed in. Left to their height they
        // pushed the box out under the pane's foot, where rune before
        // 73e878f went down drawing it (Augie's crash of 2026-12-11).
        let mut over: Vec<El> = Vec::new();
        if banner {
            let stash = stash.map(|list| if card.is_some() { list.corners([0.0; 4]) } else { list });
            over.push(composer_column(col().px(BOX_RADIUS).children(card).children(stash)).key("suggested-dock"));
        }
        if c.has_strip() {
            // On the box's own surface, a banner over it as the reply's
            // bar is: on nothing, its files' names sat on the messages
            // scrolled under them (the GPUI app keeps them inside the
            // box). Square under a draft's banner or the stash's list.
            let strip = attached_banner(t, col().w_full().px(6.0).pb(8.0).child(staged(s, pane, c, t)));
            let strip = if banner { strip.corners([0.0; 4]) } else { strip };
            over.push(composer_column(col().px(BOX_RADIUS).child(strip)).key("staged-dock"));
        }
        // Each a little under the edge of what it stands on, as before.
        let last = over.len().saturating_sub(1);
        let over = over.into_iter().enumerate().map(|(n, banner)| if n < last { banner.mb(-OVERLAP) } else { banner });
        column = column.child(
            col().key("composer-banners").w_full().shrink().min_h(0.0).mb(-OVERLAP).scroll(rune::ScrollSpec { stick_bottom: false }).children(over),
        );
        if let Some(bar) = bar {
            column = column.child(composer_column(bar.mx(BOX_RADIUS).mb(-(BOX_TOP_GAP + 1.0))).key("context-dock"));
        }
    } else if let Some(bar) = bar {
        // The bar alone: the tabs beside it in its row, the typing tab at
        // its left and the stash's at its right, each on the box's top
        // edge where it is straight.
        let line = row().mx(BOX_RADIUS).mb(-(BOX_TOP_GAP + 1.0)).gap(4.0).items_end().children(typing).child(bar.grow(1.0).min_w(0.0)).children(stash_tab);
        column = column.child(composer_column(line).key("context-dock"));
    } else if any_tab {
        // (The box sits a little down its column.)
        column = column.child(tabs(BOX_RADIUS, BOX_TOP_GAP + 1.0, typing, stash_tab));
    }
    mentions(s, pane, c, t, floating);
    column.child(composer_box(s, pane, c, t))
}

/// The box's column: centred, at most [`MAX_W`] wide, with the box's side
/// padding, so what sits over the box lines up with it.
fn composer_column(inner: El) -> El {
    row().w_full().px(SIDE_PAD).justify_center().child(col().w_full().max_w(MAX_W).child(inner))
}

/// What the box, and the bar attached over it, are drawn on: the glass
/// while glass is on (T3 Code's, as the GPUI app's box: its surface, its
/// outline and the blur behind), else the Kit's first layer edged in its
/// base border (kit-plan §4.2).
struct Surface {
    fill: Color,
    outline: Color,
    blur: rune::BackdropBlur,
}

fn surface(t: &Look) -> Surface {
    if t.glass {
        let g = t.theme.glass_surface();
        Surface { fill: color(g.surface), outline: color(g.outline), blur: chrome::glass_blur(&g) }
    } else {
        Surface { fill: t.kit.c.layer_01, outline: t.kit.c.border_base, blur: rune::BackdropBlur::default() }
    }
}

pub(super) fn attached_banner(t: &Look, element: El) -> El {
    let sf = surface(t);
    let element = element.corners([BOX_RADIUS, BOX_RADIUS, 0.0, 0.0]).fill(sf.fill)
        .border_sides([1.0, 1.0, 0.0, 1.0], sf.outline);
    element.backdrop_blur(sf.blur)
}

/// The key of the column `pane`'s box sits in, which its mention list
/// hangs over: the pane's own, as the list is mounted over the whole
/// window, where another pane's box is keyed `composer-box` too.
fn frame_key(pane: Pane) -> String {
    format!("{}-composer-frame", pane.key())
}

fn composer_box(s: &Teams, pane: Pane, c: &Composer, t: &Look) -> El {
    let k = &t.kit;
    let rich = s.composer_rich();
    // While a send or an edit goes out the box takes no typing, its text
    // dimmed (the GPUI app's `Textarea::disabled(sending)`, drawn in the
    // muted colour); the field has the keyboard back once it lands.
    let sending = c.sending.is_some();
    let forward = pane == Pane::Forward;
    let suggested = super::suggested::hint(s, pane, t);
    let spellcheck = s.m.read().prefs.spellcheck.unwrap_or(true);
    let style = t.message_font(look::BODY);
    let mut field = text_input(&c.edit, style)
        .key("composer-input")
        .label(if forward { "Optional message" } else { "Message" })
        .w_full()
        .color(if sending { t.secondary } else { t.text })
        .placeholder(if suggested.is_some() { String::new() } else { s.composer_placeholder(pane) }, t.tertiary)
        .caret(t.text, t.selection)
        .on_edit(move |s: &mut Teams| &mut s.ui.composer[pane.ix()].edit)
        .on_input_change(move |s: &mut Teams, _| s.composer_changed(pane))
        .on_input_key(move |s: &mut Teams, ev, tx| s.composer_key(pane, ev, tx))
        .on_input_paste(move |s: &mut Teams, content, tx| s.paste_offer(pane, content, tx))
        .on_submit(move |s: &mut Teams, tx| s.send(pane, tx))
        .spellcheck(spellcheck);
    // Both the editor and its scroll container cover the first line.
    // Keep typing and clicks here, but let the hint take wheel events.
    if suggested.is_some() {
        field = field.wheel_passes_below();
    }
    let (chips, exact) = if rich {
        let analysis = c.cache.text_analysis(&c.edit.text);
        let (mut spans, strikes) = decorations(&c.edit.text, &analysis.markup, t);
        let chips = s.box_chips_cached(pane);
        let exact = chips.is_empty() || s.box_chips_exact(pane);
        // Each chip's token at its label's size and weight; the pill drawn
        // clear, its icon's room kept for the picture, and the chip drawn
        // over it (`chips.rs`), its name blurred in streamer mode.
        if !chips.is_empty() {
            spans.extend(super::chips::spans(&chips, style, exact));
        }
        let clear = t.text.alpha(0.0);
        field = field.decorations(spans).pill_style(move |id| {
            let glyph: &'static rune::Icon = if id.starts_with("image:") { &icons::IMAGE } else { &icons::USERS };
            PillStyle::new().bg(clear).fg(clear).icon(glyph)
        });
        // After everything else on the field, which would otherwise lay
        // its own (none) over them.
        for (start, end) in strikes {
            field = field.strike(start, end, None);
        }
        // Its quotes as the transcript will draw them (`html_view`'s
        // `quote`): the accent down their left over a wash of it, their
        // words stepped back, so what is quoted and what is said about it
        // are told apart as they are typed.
        for run in &analysis.quotes {
            field = field.line_fill(LineFill::new(run.start, run.end).bg(t.quote_ground()).left_bar(3.0, t.quote_edge()).radius(4.0));
            // Each line's `>` is drawn clear: the edge stands where it is.
            let mut at = run.start;
            for line in c.edit.text[run.clone()].split('\n') {
                let mark = at + line.len() - line.trim_start().len();
                field = field
                    .text_highlight(TextHighlight::new(mark..mark + 1, Color::TRANSPARENT).color(Color::TRANSPARENT).pad(0.0))
                    .text_highlight(TextHighlight::new(mark + 1..at + line.len(), Color::TRANSPARENT).color(t.quote_ink()).pad(0.0));
                at += line.len() + 1;
            }
        }
        (Some(chips), exact)
    } else {
        (None, true)
    };
    // Grown with its text, its emoji drawn as their pictures (`art.rs`).
    let field = super::art::grow(s, pane, field, style, t.text, chips.as_deref().unwrap_or(&[]), exact);
    let mut text_area = col().key("composer-text-area").w_full().min_h(24.0);
    if let Some(suggested) = suggested {
        // Mount the empty field underneath the hint so the inline Tab button
        // stays clickable even on a one-line draft, while presses elsewhere in
        // the hint focus the field.
        text_area = text_area
            .cursor(rune::Cursor::Text)
            .on_press(move |s: &mut Teams| s.focus_composer(pane))
            .child(field.wheel_passes_below().pin(Some(0.0), Some(0.0), Some(0.0), None))
            .child(suggested);
    } else {
        text_area = text_area.child(field);
    }
    let text_area = if sending { text_area.inert() } else { text_area };
    let can_send = c.sending.is_none() && c.has_content();
    // The kit's buttons, kept from the keyboard: a press on one leaves the
    // box typing (`chrome::keeps_focus`).
    let send = if sending {
        chrome::keeps_focus(chrome::busy_icon(s, t, "composer-send", "composer-send-loading", (32.0, 15.0), "Sending", None))
    } else {
        let send = IconButton::new(&icons::SEND).variant(IconButtonVariant::Submit).control_size(ControlSize::Large).side(32.0)
            .label("Send").help("Send (Enter) · Shift+Enter for a new line")
            .disabled(!can_send)
            .on_press(move |s: &mut Teams, tx: &mut Tx| s.send(pane, tx))
            .build(k);
        chrome::keeps_focus(send.key("composer-send"))
    };
    let gif_open = s.ui.layers.gif_picker.as_ref().is_some_and(|g| g.pane == pane);
    let gif = IconButton::from_el_with(|ink| {
        el().h(15.0).px(3.5).center().radius(4.0).border(1.0, ink)
            .child(text("GIF").font(TextStyle::new(9.0, 600.0)).color(ink))
    })
    .variant(IconButtonVariant::GhostMuted).control_size(ControlSize::Large).side(32.0)
    .label("GIF").help("GIFs").expanded(gif_open)
    .on_press(move |s: &mut Teams| s.open_gif_picker(pane, gif_key(pane).to_owned()))
    .build(k);
    let emoji_open = s.ui.layers.reaction_picker.as_ref().is_some_and(|p| p.pane == pane && p.target == PickerFor::Composer);
    let emoji = tool(&icons::SMILE_PLUS, "Emoji", emoji_open).on_press(move |s: &mut Teams| s.open_composer_emoji(pane)).build(k);
    let attach = tool(&icons::PAPERCLIP, "Attach files", false).on_press(move |s: &mut Teams, tx: &mut Tx| s.attach(pane, tx)).build(k);
    let tools = row()
        .gap(4.0)
        .grow(1.0)
        .min_w(0.0)
        .items_center()
        .children((!forward).then(|| chrome::keeps_focus(attach.key("composer-attach").size(32.0, 32.0))))
        .child(chrome::keeps_focus(emoji.key(emoji_key(pane)).size(32.0, 32.0)))
        .children((!forward).then(|| chrome::keeps_focus(gif.key(gif_key(pane)))))
        .children((!forward).then(|| hint(s, pane, c, t)));
    // (A glyph is 6 in from its button's edge. A dialog's box has its
    // emoji at the right, as the official client's has, beside where its
    // picker opens.)
    let tools = if forward { tools.justify_end() } else { tools };
    // Disabled Send ignores the press. Let the row keep the box typing without
    // showing a clickable pointer cursor across blank toolbar space.
    let controls = row().w_full().items_center().preserve_focus_on_press(true)
        .cursor(rune::Cursor::Default)
        .on_background_press(move |s: &mut Teams| s.focus_composer(pane))
        .child(tools).children((!forward).then_some(send));
    if forward {
        // The Forward dialog's box is bare (the GPUI app's `bare`): the
        // dialog's own field is its frame, so no surface, edge, shadow or
        // floating column of its own, which drew a box inside a box.
        let bare = col().key("composer-box").w_full().pb(4.0).child(text_area.px(10.0)).child(controls.px(4.0));
        return col().key(frame_key(pane)).w_full().child(bare);
    }
    let sf = surface(t);
    let mut b = col()
        .key("composer-box")
        .w_full()
        .radius(BOX_RADIUS)
        .border(1.0, sf.outline)
        .fill(sf.fill)
        .backdrop_blur(sf.blur)
        .pt(6.0)
        .pb(12.0)
        .child(col().w_full().px(16.0).child(text_area))
        .child(controls.pl(10.0).pr(12.0));
    if t.glass {
        // The theme's own shadow only (none in the dark), not the deep one
        // floating panels fall back on, and in the dark a hair of light
        // along the top edge inside, 16 pt in from each side, as the GPUI
        // app's box.
        let glass = t.theme.glass_surface();
        if let Some(sh) = glass.shadow {
            b = b.box_shadow(rune::Shadow { x: sh.x, y: sh.y, blur: sh.blur, spread: sh.spread, color: color(sh.color), inset: sh.inset });
        }
        if let Some(light) = glass.highlight {
            b = b.child(el().key("composer-highlight").pin(Some(16.0), Some(1.0), Some(16.0), None).h(1.0).fill(color(light)));
        }
    } else {
        b = k.elevate(b, &k.elevation.floating);
    }
    row().w_full().px(SIDE_PAD).justify_center().child(col().key(frame_key(pane)).w_full().max_w(MAX_W).pt(BOX_TOP_GAP).pb(16.0).child(b))
}

/// One of the box's tools: the kit's muted ghost icon button, 28 pt, lit
/// while what it opened is open; its label its tooltip.
fn tool(glyph: &'static rune::Icon, label: &str, open: bool) -> IconButton {
    IconButton::new(glyph).variant(IconButtonVariant::GhostMuted).control_size(ControlSize::Large).expanded(open).help(label)
}

/// The line beside the tools: what went wrong, else that this copy may not
/// send here.
fn hint(s: &Teams, pane: Pane, c: &Composer, t: &Look) -> El {
    let k = &t.kit;
    let (line, tint) = match &c.note {
        Some(Note::Refused(why)) => (why.clone(), t.warning),
        Some(Note::Problem(why)) => (why.clone(), t.danger),
        // The call's chat panel has no room for a line beside the buttons
        // (the GPUI app's `narrow`): neither the hint nor the observer's.
        None if pane == Pane::Meeting => (String::new(), t.ghost),
        None if s.svc.online() && !s.can_send_here(pane) => ("Read-only copy: only your notes chat takes messages from it".to_owned(), t.tertiary),
        // Nothing otherwise: which key sends is on the send button, under
        // the pointer (the GPUI app took its "Enter to send" line out, and
        // this one ran under Send in a narrow pane).
        None => (String::new(), t.ghost),
    };
    // Two lines at most beside the tools, and the whole of it under the
    // pointer: one line cut short said half of why a send was refused
    // with no way to read the rest.
    let label = text(line.clone()).key("composer-hint").font(k.ty.small).color(tint).max_lines(2);
    let label = if line.is_empty() { label } else { label.help(line) };
    col().ml(10.0).mr(10.0).grow(1.0).min_w(0.0).child(label)
}

/// The box's markdown as it will look: each span of the send's rules
/// (`markup_spans`), markers included, styled; strike-through apart, as
/// byte ranges, which spans don't carry.
fn decorations(text: &str, markup: &[(Range<usize>, MarkupStyle)], t: &Look) -> (Vec<Span>, Vec<(usize, usize)>) {
    let mut spans = Vec::with_capacity(markup.len());
    let mut strikes = Vec::new();
    for (range, marks) in markup {
        // Red words' own markers step back: the words read as the red
        // they will be, not as words between equals signs.
        let mut range = range.clone();
        if marks.has(MarkupStyle::RED) {
            let run = &text[range.clone()];
            let (head, tail) = (if run.starts_with("==") { 2 } else { 0 }, if run.len() >= 4 && run.ends_with("==") { 2 } else { 0 });
            for marker in [range.start..range.start + head, range.end - tail..range.end] {
                if !marker.is_empty() {
                    let mut faint = Span::new(marker.start, marker.end);
                    faint.color = Some(t.ghost);
                    spans.push(faint);
                }
            }
            range = range.start + head..range.end - tail;
            if range.is_empty() {
                continue;
            }
        }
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
            span.color = Some(t.accent_text);
            span.underline = Some(t.accent_text);
        }
        if marks.has(MarkupStyle::RED) {
            span.color = Some(t.danger);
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
/// `square`, under a banner as wide as it: its top corners square to meet
/// that banner's sides.
fn context_bar(pane: Pane, c: &Composer, t: &Look, square: bool) -> Option<El> {
    // T3 Code's attached banner, as the GPUI app's: inset by the box's
    // corner radius, its top corners rounded, the box's surface and
    // outline, and running 1 pt into the box (drawn over it) with no
    // bottom edge.
    let k = &t.kit;
    let top = if square { [0.0; 4] } else { [BOX_RADIUS, BOX_RADIUS, 0.0, 0.0] };
    let (bar_text, bar_title) = (k.ty.text_xsmall, k.ty.text_xsmall_medium);
    let bar = |title: &str, detail: Option<El>| {
        let sf = surface(t);
        let bar = row()
            .key("compose-context")
            .px(4.0)
            .pt(5.0)
            .pb(6.0)
            .min_h(24.0)
            .gap(4.0)
            .items_center()
            .corners(top)
            .fill(sf.fill)
            .border_sides([1.0, 1.0, 0.0, 1.0], sf.outline)
            .child(text(title).font(bar_title).color(t.text).pl(6.0))
            .child(col().grow(1.0).min_w(0.0).children(detail));
        bar.backdrop_blur(sf.blur)
    };
    let (detail, cancel) = match &c.context {
        Context::New => return None,
        Context::Edit(_) => (bar("Editing message", None), "Cancel the edit"),
        Context::Reply(r) => {
            // One line, cut by the bar's width (not at 80 characters,
            // mid-word with no mark).
            let preview = t.message_preview(&r.preview).split_whitespace().collect::<Vec<_>>().join(" ");
            let who = row()
                .min_w(0.0)
                .gap(4.0)
                .child(t.name(&r.author).font(bar_title).color(t.text))
                .child(text(preview).font(bar_text).color(t.secondary).truncate().shrink());
            (bar("Replying to", Some(who)), "Cancel the reply")
        }
    };
    let cancel = IconButton::new(k.glyph.close)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .label(cancel)
        .help(cancel)
        .on_press(move |s: &mut Teams| s.cancel_compose_context(pane))
        .build(k);
    Some(detail.child(chrome::keeps_focus(cancel.key("compose-ctx-cancel"))))
}

/// The staged pictures' thumbnails and the staged files, each with its
/// mask and its remove button and the name it goes out under.
fn staged(s: &Teams, pane: Pane, c: &Composer, t: &Look) -> El {
    let k = &t.kit;
    let mut strip = row().key("staged").mx(4.0).mt(4.0).mb(2.0).gap(8.0).flex_wrap();
    // Opaque kit surfaces keep the controls readable over any thumbnail.
    let remove = |key: String| chrome::chip(t, &icons::X, 20.0, "Remove").key(key);
    let mask = |key: String, on: bool| {
        let button = IconButton::new(&icons::VENETIAN_MASK)
            .variant(if on { IconButtonVariant::Submit } else { IconButtonVariant::Neutral })
            .control_size(ControlSize::Small)
            .pressed(on)
            .label("Made-up name")
            .help(mask_help(on))
            .build(k);
        chrome::keeps_focus(button).key(key)
    };
    let card = |key: String, frame: El, name: &str, anonymised: bool| {
        col()
            .key(key)
            .w(132.0)
            .gap(3.0)
            .child(frame)
            .child(t.name(name).font(k.ty.small).color(if anonymised { t.tertiary } else { t.secondary }).truncate().px(2.0))
    };
    let frame = || col().h(80.0).w_full().radius(k.radius.lg).border(1.0, k.c.border_base).fill(k.c.bg_deep);
    // Keep the thumbnail and both overlay buttons separate hit targets.
    let thumbnail = |pic: &Pic, viewed: Viewed, n: usize| {
        s.m.read().media.picture(pic).map(|picture| {
            chrome::keeps_focus(el().w_full().h_full().pixels_fit(picture.pixels(), SurfaceFit::Fill))
                .key(format!("preview-img-{n}"))
                .role("button")
                .label(format!("Preview image {n}"))
                .help("Open image")
                .cursor(rune::Cursor::Pointer)
                .on_press(move |s: &mut Teams| s.open_lightbox_on(viewed.clone()))
        })
    };
    // The pictures the message being edited already has, first, as their
    // tokens count: each drawn (the GPUI app draws it in its token's
    // place; here the box showed "image 1" and no picture), with a cross
    // that takes it out of the message.
    for (n, pic) in c.kept_shown() {
        let preview = pic.and_then(|pic| match pic {
            Pic::Message(id) => thumbnail(pic, Viewed::Message(id.clone()), n),
            Pic::Remote(url) => thumbnail(pic, Viewed::Remote(url.clone()), n),
            _ => None,
        });
        let frame = frame().clip_rounded(k.radius.lg).children(preview);
        let remove = remove(format!("rm-kept-{n}"))
            .help("Take this picture out of the message")
            .on_press(move |s: &mut Teams| s.remove_kept_image(pane, n));
        let buttons = row().pin(None, Some(3.0), Some(3.0), None).gap(3.0).child(remove);
        strip = strip.child(card(format!("kept-img-{n}"), frame.child(buttons), &format!("image {n}"), false));
    }
    for (ix, im) in c.staged.images.iter().enumerate() {
        let viewed = Viewed::Staged { pane, id: im.id.clone() };
        let preview = thumbnail(&Pic::Message(im.id.clone()), viewed, c.kept_images() + ix + 1);
        let frame = frame().clip_rounded(k.radius.lg).children(preview);
        let buttons = row()
            .pin(None, Some(3.0), Some(3.0), None)
            .gap(3.0)
            .child(
                mask(format!("anon-img-{ix}"), im.name.anonymise)
                    .on_press(move |s: &mut Teams| s.toggle_anonymise(pane, false, ix)),
            )
            .child(remove(format!("rm-img-{ix}")).on_press(move |s: &mut Teams| s.remove_staged_image(pane, ix)));
        strip = strip.child(card(format!("staged-img-{ix}"), frame.child(buttons), im.name.upload(), im.name.anonymise));
    }
    for (ix, f) in c.staged.files.iter().enumerate() {
        let ext_raw = f.name.own.rsplit_once('.').map(|(_, e)| e).unwrap_or_default();
        let ext = ext_raw.to_uppercase();
        let glyph = if crate::video::is_video(&ext_raw.to_ascii_lowercase()) { &icons::VIDEO } else { &icons::FILE };
        let buttons = row()
            .pin(None, Some(3.0), Some(3.0), None)
            .gap(3.0)
            .child(
                mask(format!("anon-file-{ix}"), f.name.anonymise)
                    .on_press(move |s: &mut Teams| s.toggle_anonymise(pane, true, ix)),
            )
            .child(remove(format!("rm-file-{ix}")).on_press(move |s: &mut Teams| s.remove_staged_file(pane, ix)));
        let frame = frame()
            .center()
            .gap(4.0)
            .child(icon(glyph, 26.0).color(k.c.icon_faint))
            .child(text(ext).font(k.ty.small_medium).color(t.tertiary))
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

/// The key of `pane`'s mention list, over the window.
pub fn mentions_key(pane: Pane) -> String {
    format!("{}-mentions", pane.key())
}

/// The mention list over the box's left edge, into `floating`
/// (`suggestions::list`, Kit PopupList, with no backdrop):
/// the people matching what is typed, the chosen one lit, faces before
/// names, the names blurred in streamer mode. It takes no keyboard (the
/// box keeps Up, Down, Enter, Tab and Escape, `keys.rs`); a press on a row
/// puts it in; the pointer over one highlights it. As the GPUI app's, a press
/// off it does what it does where it lands, and the list closes as the
/// `@query` it is for does: Escape, a pick, the text no longer ending one
/// at the caret, or the caret leaving it (not drawn once the caret has
/// moved, and closed at the next key, `Teams::picker_current`).
fn mentions(s: &Teams, pane: Pane, c: &Composer, t: &Look, floating: &mut Vec<El>) {
    let Some(picker) = c.picker.as_ref().filter(|p| p.caret == c.edit.focus) else { return };
    let media = &s.m.read().media;
    let items = picker
        .items
        .iter()
        .map(|item| match item {
            PickerItem::Person { id, name } => {
                let picture = media.picture(&Pic::Avatar(id.clone()));
                suggestions::person(id, name, crate::avatar::person(name, id, picture.as_ref(), 18.0), t)
            }
            PickerItem::Emoji { id, name } => {
                let picture = media.picture(&crate::reactions::reaction_pic(id));
                let face = match picture {
                    Some(picture) => el().size(18.0, 18.0).pixels(picture.pixels()),
                    None => text(s.m.read().emoji.glyph(id)).size(18.0, 18.0),
                };
                let label = format!(":{name}:");
                rune_kit::PopupItem::new(id, label).leading(face)
            }
        })
        .collect();
    let frame = frame_key(pane);
    let hang = Hang { anchor: &frame, side: Side::Top, align: Align::Start, gap: 2.0, width: 280.0 };
    let choose = move |s: &mut Teams, id: &str, tx: &mut Tx| {
        tx.instant();
        s.pick_mention(pane, id);
    };
    // The `:name` list is headed by what was typed, as the GPUI app's
    // (`emoji_completion_list`); the people's has no heading there either.
    let emoji = matches!(picker.items.first(), Some(PickerItem::Emoji { .. }));
    let (label, heading) = if emoji {
        let query = c.edit.text.get(picker.at + 1..picker.caret).unwrap_or_default();
        ("Emoji suggestions", Some(format!("Emoji matching :{query}")))
    } else {
        ("People to mention", None)
    };
    floating.push(suggestions::list(&mentions_key(pane), hang, label, heading, items, Some(picker.selected), choose, t));
}

/// The pane below the hint owns the drop, including in a thread.
pub fn drop_zone(s: &Teams, pane: Pane, t: &Look) -> Option<El> {
    let title = s.m.read().panes[pane.ix()].conv.as_ref().filter(|_| s.composer(pane).drop_over > 0)?.title.clone();
    let zone = anomaly_rune_ui::DropZone::new("drop-zone-card", "Drop to attach")
        .icon(&icons::PAPERCLIP)
        .subtitle(format!("Staged on the message to {}", t.shown(&title)))
        .hovering(true)
        .build(t.paint())
        .max_w(400.0);
    let zone = if t.glass { chrome::floating(t, zone) } else { zone };
    Some(col().key("drop-zone").pin(Some(10.0), Some(10.0), Some(10.0), Some(10.0))
        .center().fill(t.accent.alpha(0.08)).border(2.0, t.accent).border_dash(4.0, 3.0)
        .radius(t.kit.radius.xl).inert().child(zone))
}

/// The toast over the foot of the transcript, above the box: its words,
/// Retry while it is about a send that failed, Copy where they take
/// reading, and its close, on the
/// notice's pill (`chrome::notice_pill`: it rises into place). Its
/// buttons leave the box typing.
pub fn toast(s: &Teams, pane: Pane, bottom: f32, t: &Look) -> Option<El> {
    let c = s.composer(pane);
    let toast = c.toast.as_ref()?;
    let shown = toast.masked.as_deref().filter(|_| t.streamer).unwrap_or(&toast.text);
    let k = &t.kit;
    // Its words as the notice's (`notice::words`): a failed request said
    // as what failed, why and the service's codes.
    let mut body = row().gap(10.0).items_center().child(crate::notice::words(shown, "toast-text", t));
    if c.failed.is_some() {
        let retry = Button::new("Retry").tone(ButtonTone::Ghost).size(ButtonSize::Small).on_press(move |s: &mut Teams| s.retry_failed_send(pane)).build(t.paint());
        body = body.child(chrome::keeps_focus(retry.key("toast-retry")));
    }
    // A failure, or words too long for a glance: a button copies them
    // whole.
    if crate::notice::long(shown) {
        let copy = crate::notice::copy_button(shown, &toast.copy, move |s| s.composer_mut(pane).toast.as_mut().map(|t| &mut t.copy))
            .build(k).key("toast-copy");
        body = body.child(chrome::keeps_focus(copy));
    }
    let close = IconButton::new(k.glyph.close).variant(IconButtonVariant::GhostMuted).control_size(ControlSize::Small).label("Dismiss").help("Dismiss").on_press(move |s: &mut Teams| s.close_toast(pane)).build(k);
    body = body.child(chrome::keeps_focus(close.key("toast-close")));
    // The pill rides its row in (a child mounted with its parent does), so
    // the row carries the pill's rise.
    let pill = chrome::notice_pill(t, "toast", body);
    Some(row().key("toast-row").pin(Some(0.0), None, Some(0.0), Some(bottom)).justify_center().transition(chrome::rise()).child(pill))
}

fn emoji_key(pane: Pane) -> &'static str {
    match pane {
        Pane::Main => "composer-emoji",
        Pane::Thread => "thread-composer-emoji",
        Pane::Meeting => "meeting-composer-emoji",
        Pane::Forward => "forward-emoji",
    }
}

fn gif_key(pane: Pane) -> &'static str {
    match pane {
        Pane::Main => "composer-gif",
        Pane::Thread => "thread-composer-gif",
        Pane::Meeting => "meeting-composer-gif",
        Pane::Forward => "forward-gif",
    }
}

impl Teams {
    /// The box's emoji button: the emoji grid for the composer (the
    /// reaction picker's layer), anchored to the button.
    pub fn open_composer_emoji(&mut self, pane: Pane) {
        self.open_reaction_picker(pane, crate::layers::PickerFor::Composer, emoji_key(pane).to_owned());
    }
}
