//! The call's surface over the window, as the GPUI app's
//! `render_call_overlay`: a header with the call's title and its clock,
//! the stage and, beside it, the side panel; the control bar along the
//! bottom: the microphone and camera in one pill, each with a chevron for
//! its menu, the screen share and a reaction in a second, the red Leave
//! apart, and the side panels' switches at the right end (the people with
//! their count, a meeting's notes, the chat with what arrived while it
//! was closed). Icons with their tooltips, no labels. The pre-join screen
//! and the ringing card are drawn here too, over the window.

use rune::{El, Icon, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit};

use crate::call::controls::{CallPopover, CallSide};
use crate::call::{ActiveCall, incoming, popovers, prejoin, side, stage};
use crate::chrome::{self, Tone};
use crate::icons;
use crate::look::{self, Look};
use crate::state::Teams;

/// The header's height (its hairline under it).
pub const HEADER_H: f32 = 44.0;
/// The control bar's height.
pub const BAR_H: f32 = 72.0;

/// Tabular figures, for counts that change in place.
const TNUM: &str = "'tnum' 1";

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

/// The in-call surface. The bar's menus go into `floating`, over the
/// window, each closing through its own close
/// ([`Teams::close_call_popover`]).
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
        .child(t.name(&call.title).key("call-title").font(look::TITLE).color(t.text).truncate().shrink())
        // A box for the clock as it reads now, room for it to grow (the
        // view runs again when the state changes the words).
        .child(text(call.clock.get().to_string()).key("call-clock").font(look::META).color(t.tertiary).min_w(72.0).live_text(&call.clock))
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
    floating.extend(popovers::view(s, call, t));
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
}

/// A group of bar buttons on one rounded surface.
fn pill(key: &str, t: &Look) -> El {
    row().key(key).padding(4.0).gap(2.0).items_center().radius(t.kit.radius.xl).fill(t.overlay)
}

/// A point `x` along a pill's top that one of its menus hangs over, as
/// the GPUI app offsets each from its pill (`popovers::view`).
fn menu_point(key: &str, x: f32) -> El {
    el().key(key).pin(Some(x), Some(0.0), None, None).size(0.0, 0.0).inert()
}

/// A call shortcut's accelerator for a button's tooltip: the command key
/// (Ctrl here, Cmd on macOS) with Shift and `c`, as `call_key` reads it.
fn shortcut(c: char) -> String {
    let command = if cfg!(target_os = "macos") { "cmd" } else { "ctrl" };
    format!("{command}+shift+{c}")
}

/// A bar button: a kit ghost icon button, 36 points, with its tooltip
/// (and its shortcut's keys), its pressed fill while `on`. Out of the Tab
/// order, and a press leaves the keyboard where it was
/// ([`chrome::keeps_focus`]): Space after a click on it reaches the
/// window's keys, never the button again (the keyboard has Ctrl+Shift+M,
/// O and H).
fn button(k: &Kit, key: &str, glyph: &'static Icon, tip: &str, keys: Option<char>, on: bool, press: fn(&mut Teams)) -> El {
    let mut b = IconButton::new(glyph).variant(IconButtonVariant::Ghost).control_size(ControlSize::ExtraLarge).label(tip).help(tip).expanded(on);
    if let Some(c) = keys {
        b = b.shortcut(shortcut(c));
    }
    chrome::keeps_focus(b.on_press(press).build(k).key(key))
}

/// The muted microphone, unmistakably red (a stand-in: rune-kit's
/// IconButton has no danger tone, gap G13): the danger tint under a red
/// edge and glyph, the kit's hover and press over it, the size, tooltip
/// and keyboard of the other bar buttons.
fn muted_button(k: &Kit, key: &str, glyph: &'static Icon, tip: &str, keys: char, press: fn(&mut Teams)) -> El {
    let tooltip = format!("{tip}  {}", shortcut_keys(keys));
    let face = row()
        .key(key)
        .role("button")
        .label(tip)
        .help(tooltip)
        .size(36.0, 36.0)
        .center()
        .radius(k.radius.lg)
        .fill(k.c.danger.bg)
        .border(1.0, k.c.danger.border);
    chrome::keeps_focus(k.interactive(face).child(icon(glyph, 18.0).key("icon").color(k.c.danger.icon)).on_press(press))
}

/// A shortcut's keys as the kit's tooltips write them ("Ctrl+Shift+M").
fn shortcut_keys(c: char) -> String {
    let caps = shortcut(c).parse::<rune::Shortcut>().map(|s| s.menu_keycaps()).unwrap_or_default();
    caps.join(if cfg!(target_os = "macos") { "" } else { "+" })
}

/// The chevron beside a bar button, opening its menu: a kit ghost button
/// as tall as the bar's, narrower.
fn chevron(k: &Kit, key: &str, tip: &str, open: bool, press: fn(&mut Teams)) -> El {
    let glyph = if open { k.glyph.chevron_up } else { k.glyph.chevron_down };
    let b = IconButton::new(glyph).variant(IconButtonVariant::GhostMuted).control_size(ControlSize::ExtraLarge).label(tip).help(tip).expanded(open).on_press(press);
    chrome::keeps_focus(b.build(k).key(key).w(22.0))
}

/// The control bar: the controls centred between two equal halves, the
/// side panels' switches riding the right one.
fn bar(s: &Teams, call: &ActiveCall, t: &Look) -> El {
    let k = &t.kit;
    let open = |kind: &str| s.m.read().call.ui.popover.as_ref().is_some_and(|p| p.kind() == kind);
    let muted = call.muted;
    let cam = call.camera;
    let mic = if muted {
        muted_button(k, "call-mic", &icons::MIC_OFF, "Unmute", 'm', |s: &mut Teams| s.toggle_mute())
    } else {
        button(k, "call-mic", &icons::MIC, "Mute", Some('m'), false, |s: &mut Teams| s.toggle_mute())
    };
    let av = pill("call-mic-pill", t)
        .child(mic)
        .child(chevron(k, "call-mic-more", "Audio devices", open("devices"), |s: &mut Teams| s.toggle_call_popover("devices")))
        .child(el().w(6.0))
        .child(button(k, "call-video", if cam { &icons::VIDEO } else { &icons::VIDEO_OFF }, if cam { "Turn camera off" } else { "Turn camera on" }, Some('o'), false, |s: &mut Teams| s.toggle_camera()))
        .child(chevron(k, "call-video-more", "Camera options", open("camera") || open("video"), |s: &mut Teams| s.toggle_call_popover("camera")))
        .child(menu_point(popovers::CAMERA_AT.0, popovers::CAMERA_AT.1))
        .child(menu_point(popovers::VIDEO_AT.0, popovers::VIDEO_AT.1));
    let sharing = call.sharing;
    let share = pill("call-share-pill", t)
        .child(button(k, "call-share", &icons::SCREEN_SHARE, if sharing { "Stop sharing" } else { "Share your screen" }, None, sharing, |s: &mut Teams| s.toggle_share()))
        .child(button(k, "call-react", &icons::SMILE_PLUS, "React", None, open("reactions"), |s: &mut Teams| s.toggle_call_popover("reactions")))
        .child(menu_point(popovers::REACTIONS_AT.0, popovers::REACTIONS_AT.1));
    // Filled red, ours on the Kit's tokens (rune-kit has no filled danger
    // button, G13), as tall as the bar's buttons.
    let leave = chrome::filled(k, "Leave", Some(&icons::PHONE_OFF), Tone::Danger)
        .key("call-leave")
        .h(36.0)
        .help(format!("Leave  {}", shortcut_keys('h')))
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
/// panel's in the pressed fill, and the chat's and notes' disabled while
/// the call has no chat yet.
fn switches(s: &Teams, call: &ActiveCall, t: &Look) -> El {
    let k = &t.kit;
    let side = s.m.read().call.ui.side;
    let has_chat = s.call_chat_conv().is_some();
    let count = stage::tiles(s, call, &s.m.read().call.ui.video).len();
    let people_open = side == Some(CallSide::People);
    // The count is what it draws; "People" is what it is called.
    let people = Button::new("People")
        .icon(&icons::USERS)
        .variant(ButtonVariant::Ghost)
        .control_size(ControlSize::ExtraLarge)
        .expanded(people_open)
        .help("People")
        .label_with(move |font, ink| text(format!("{count}")).key("label").font(font.features(TNUM)).color(ink))
        .on_press(|s: &mut Teams| s.toggle_call_side(CallSide::People))
        .build(k)
        .key("call-people-count")
        .px(10.0);
    let switch = |key: &str, glyph: &'static Icon, tip: &str, which: CallSide| {
        let b = IconButton::new(glyph)
            .variant(IconButtonVariant::Ghost)
            .control_size(ControlSize::ExtraLarge)
            .label(tip)
            .help(tip)
            .expanded(side == Some(which))
            .disabled(!has_chat)
            .on_press(move |s: &mut Teams| s.toggle_call_side(which));
        chrome::keeps_focus(b.build(k).key(key))
    };
    let notes = call.is_meeting.then(|| switch("call-notes", &icons::NOTEBOOK_PEN, "Notes", CallSide::Notes));
    let chat_open = side == Some(CallSide::Chat);
    // A count in the danger colour (rune-kit's Badge has no danger
    // variant, G13).
    let unseen = (!chat_open && call.chat_unseen > 0).then(|| {
        row()
            .key("call-chat-unseen")
            .pin(None, Some(-3.0), Some(-4.0), None)
            .min_w(16.0)
            .h(16.0)
            .px(4.0)
            .radius(8.0)
            .fill(k.c.danger.icon)
            .center()
            .inert()
            .child(text(format!("{}", call.chat_unseen)).key("call-chat-unseen-count").font(k.ty.small_medium.features(TNUM)).color(k.c.white))
    });
    let chat = el().child(switch("call-chat", &icons::MESSAGE_SQUARE, "Chat", CallSide::Chat)).children(unseen);
    pill("call-switches", t).child(chrome::keeps_focus(people)).children(notes).child(chat)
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
