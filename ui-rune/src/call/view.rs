//! The call's surface over the window, as the GPUI app's
//! `render_call_overlay`: a header with the call's title and its clock,
//! the stage and, beside it, the side panel; the control bar along the
//! bottom: the microphone and camera in one pill, each with a chevron for
//! its menu, the screen share and a reaction in a second, the red Leave
//! apart, and the side panels' switches at the right end (the people with
//! their count, a meeting's notes, the chat with what arrived while it
//! was closed). Icons with their tooltips, no labels. The pre-join screen
//! and the ringing card are drawn here too, over the window.

use rune::{Color, Cursor, El, Icon, TextStyle, col, el, icon, row, text};

use crate::call::controls::{CallPopover, CallSide};
use crate::call::{ActiveCall, incoming, popovers, prejoin, side, stage};
use crate::icons;
use crate::look::{self, Look};
use crate::state::Teams;

/// The header's height (its hairline under it).
pub const HEADER_H: f32 = 44.0;
/// The control bar's height.
pub const BAR_H: f32 = 72.0;

const TITLE: TextStyle = TextStyle::new(14.0, 600.0).lh(20.0);
const BADGE: TextStyle = TextStyle::new(10.0, 600.0).lh(14.0);

/// What of a call covers the window `size` big: the pre-join screen, or
/// the call's surface, where the call is drawn in this window. Kit
/// overlays it builds go into `floating`, which its window mounts last.
pub fn view(s: &Teams, size: [f32; 2], floating: &mut Vec<El>) -> Option<El> {
    if !s.call_drawn_here() {
        return None;
    }
    let t = Look::current();
    let m = s.m.read();
    if let Some(call) = &m.call.call {
        Some(surface(s, call, size, &t, floating))
    } else {
        m.call.prejoin.as_ref().map(|pre| prejoin::view(s, pre, &t))
    }
}

/// The card of a call ringing, at the top of the main window over
/// everything else (the palette and the layers too).
pub fn ringing(s: &Teams) -> Option<El> {
    if s.m.win() != crate::host::Win::Main {
        return None;
    }
    incoming::view(s, &Look::current())
}

/// The in-call surface.
fn surface(s: &Teams, call: &ActiveCall, size: [f32; 2], t: &Look, floating: &mut Vec<El>) -> El {
    let header = row()
        .key("call-header")
        .w_full()
        .h(HEADER_H - 1.0)
        .pl(20.0)
        .pr(12.0)
        .gap(10.0)
        .items_center()
        .window_drag()
        .child(t.name(&call.title).key("call-title").font(TITLE).color(t.text).truncate().shrink())
        // A box for the clock as it reads now, room for it to grow (the
        // view runs again when the state changes the words).
        .child(text(call.clock.get().to_string()).key("call-clock").font(look::SMALL).color(t.tertiary).min_w(72.0).live_text(&call.clock))
        .child(el().grow(1.0));
    let side = s.m.read().call.ui.side.map(|which| side::view(s, call, which, t, floating));
    let panel_w = if side.is_some() { s.m.read().call.ui.panel_w } else { 0.0 };
    let middle = row()
        .key("call-middle")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(stage::view(s, call, size, panel_w, t))
        .children(popovers::float(s, call, t))
        .children(side);
    col()
        .key("call-surface")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .fill(t.canvas)
        // A press off the menus closes the one open; nothing under the
        // surface sees it.
        .on_press(|s: &mut Teams| s.close_call_popover())
        .child(header)
        .child(el().w_full().h(1.0).fill(t.border))
        .child(middle)
        .child(el().w_full().h(1.0).fill(t.border))
        .child(bar(s, call, t))
        .children(popovers::view(s, call, t))
}

/// A group of bar buttons on one rounded surface.
fn pill(key: &str, t: &Look) -> El {
    row().key(key).h(44.0).padding(4.0).gap(2.0).items_center().radius(10.0).fill(t.overlay)
}

/// A point `x` along a pill's top that one of its menus hangs over, as
/// the GPUI app offsets each from its pill (`popovers::view`).
fn menu_point(key: &str, x: f32) -> El {
    el().key(key).pin(Some(x), Some(0.0), None, None).size(0.0, 0.0).inert()
}

/// A bar button: an icon with a tooltip; `danger` draws it as the muted
/// microphone (red on its own red tint), `active` as a switched-on state.
fn button(key: &str, glyph: &'static Icon, tip: &str, danger: bool, active: bool, t: &Look) -> El {
    // The GPUI app's hovers replace the fill (the red tint at 0.3, the
    // accent at 0.85); rune's draw over it, so each is what turns the fill
    // into that.
    let (bg, fg, hover) = if danger {
        (t.danger.alpha(0.22), t.danger, t.danger.alpha((0.3 - 0.22) / (1.0 - 0.22)))
    } else if active {
        (t.accent, Color::WHITE, look::faded(t.canvas, 0.85))
    } else {
        (Color::TRANSPARENT, t.text, t.overlay_strong)
    };
    col().key(key).size(44.0, 36.0).radius(8.0).fill(bg).hover(hover).center().cursor(Cursor::Pointer).help(tip).child(icon(glyph, 18.0).color(fg))
}

/// The chevron beside a bar button, opening its menu.
fn chevron(key: &str, tip: &str, open: bool, danger: bool, t: &Look) -> El {
    col()
        .key(key)
        .size(22.0, 36.0)
        .radius(8.0)
        .fill(if open { t.overlay_strong } else { Color::TRANSPARENT })
        .hover(t.overlay_strong)
        .center()
        .cursor(Cursor::Pointer)
        .help(tip)
        .child(icon(if open { &icons::CHEVRON_UP } else { &icons::CHEVRON_DOWN }, 13.0).color(if danger { t.danger } else { t.secondary }))
}

/// The control bar: the controls centred between two equal halves, the
/// side panels' switches riding the right one.
fn bar(s: &Teams, call: &ActiveCall, t: &Look) -> El {
    let open = |kind: &str| s.m.read().call.ui.popover.as_ref().is_some_and(|p| p.kind() == kind);
    let muted = call.muted;
    let cam = call.camera;
    let av = pill("call-mic-pill", t)
        .child(button("call-mic", if muted { &icons::MIC_OFF } else { &icons::MIC }, if muted { "Unmute" } else { "Mute" }, muted, false, t).on_press(|s: &mut Teams| s.toggle_mute()))
        .child(chevron("call-mic-more", "Audio devices", open("devices"), muted, t).on_press(|s: &mut Teams| s.toggle_call_popover("devices")))
        .child(el().w(6.0))
        .child(button("call-video", if cam { &icons::VIDEO } else { &icons::VIDEO_OFF }, if cam { "Turn camera off" } else { "Turn camera on" }, false, false, t).on_press(|s: &mut Teams| s.toggle_camera()))
        .child(chevron("call-video-more", "Camera options", open("camera") || open("video"), false, t).on_press(|s: &mut Teams| s.toggle_call_popover("camera")))
        .child(menu_point(popovers::CAMERA_AT.0, popovers::CAMERA_AT.1))
        .child(menu_point(popovers::VIDEO_AT.0, popovers::VIDEO_AT.1));
    let sharing = call.sharing;
    let share = pill("call-share-pill", t)
        .child(button("call-share", &icons::SCREEN_SHARE, if sharing { "Stop sharing" } else { "Share your screen" }, false, sharing, t).on_press(|s: &mut Teams| s.toggle_share()))
        .child(button("call-react", &icons::SMILE_PLUS, "React", false, open("reactions"), t).on_press(|s: &mut Teams| s.toggle_call_popover("reactions")))
        .child(menu_point(popovers::REACTIONS_AT.0, popovers::REACTIONS_AT.1));
    let leave = col()
        .key("call-leave")
        .size(64.0, 44.0)
        .radius(10.0)
        .fill(t.danger)
        .hover(look::faded(t.canvas, 0.85))
        .center()
        .cursor(Cursor::Pointer)
        .help("Leave")
        .child(icon(&icons::PHONE_OFF, 20.0).color(Color::WHITE))
        .on_press(|s: &mut Teams| s.end_call());
    let controls = row().gap(12.0).items_center().child(av).child(share).child(leave);
    row()
        .key("call-bar")
        .w_full()
        .h(BAR_H - 1.0)
        .px(20.0)
        .items_center()
        .fill(t.canvas)
        .child(el().grow(1.0))
        .child(controls)
        .child(row().grow(1.0).justify_end().child(switches(s, call, t)))
}

/// The side panels' switches: the people (with the count), a meeting's
/// notes, the chat (with what arrived while it was closed); the open
/// panel's lit, and the chat's and notes' faded while the call has no
/// chat yet.
fn switches(s: &Teams, call: &ActiveCall, t: &Look) -> El {
    let side = s.m.read().call.ui.side;
    let has_chat = s.call_chat_conv().is_some();
    let count = stage::tiles(s, call, &s.m.read().call.ui.video).len();
    let people_open = side == Some(CallSide::People);
    let people = row()
        .key("call-people-count")
        .h(36.0)
        .px(10.0)
        .gap(5.0)
        .radius(8.0)
        .items_center()
        .fill(if people_open { t.accent } else { Color::TRANSPARENT })
        .hover(if people_open { look::faded(t.canvas, 0.85) } else { t.overlay_strong })
        .cursor(Cursor::Pointer)
        .help("People")
        .child(icon(&icons::USERS, 18.0).color(if people_open { Color::WHITE } else { t.text }))
        .child(text(format!("{count}")).font(look::LABEL).color(if people_open { Color::WHITE } else { t.text }))
        .on_press(|s: &mut Teams| s.toggle_call_side(CallSide::People));
    let faded = |b: El, side: CallSide| if has_chat { b.on_press(move |s: &mut Teams| s.toggle_call_side(side)) } else { b.opacity(0.4) };
    let notes = call.is_meeting.then(|| faded(button("call-notes", &icons::NOTEBOOK_PEN, "Notes", false, side == Some(CallSide::Notes), t), CallSide::Notes));
    let chat_open = side == Some(CallSide::Chat);
    let unseen = (!chat_open && call.chat_unseen > 0).then(|| {
        row()
            .key("call-chat-unseen")
            .pin(None, Some(-3.0), Some(-4.0), None)
            .min_w(16.0)
            .h(16.0)
            .px(4.0)
            .radius(8.0)
            .fill(t.danger)
            .center()
            .inert()
            .child(text(format!("{}", call.chat_unseen)).key("call-chat-unseen-count").font(BADGE).color(Color::WHITE))
    });
    let chat = el().child(faded(button("call-chat", &icons::MESSAGE_SQUARE, "Chat", false, chat_open, t), CallSide::Chat)).children(unseen);
    pill("call-switches", t).child(people).children(notes).child(chat)
}

impl Teams {
    /// The side panel's width now, while one is open.
    pub fn call_side_w(&self) -> Option<f32> {
        self.m.read().call.ui.side.map(|_| self.m.read().call.ui.panel_w)
    }

    /// Whether the open menu is `kind`'s (tests).
    pub fn call_popover(&self) -> Option<&'static str> {
        self.m.read().call.ui.popover.as_ref().map(CallPopover::kind)
    }
}
