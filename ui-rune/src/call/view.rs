//! The call's surface over the window, as the GPUI app's
//! `render_call_overlay`: a header with the call's title and its clock,
//! the stage and, beside it, the side panel; the control bar along the
//! bottom: the microphone and camera in one pill, each with a chevron for
//! its menu, the screen share and a reaction in a second, the red Leave
//! apart, and the side panels' switches at the right end (the people with
//! their count, a meeting's notes, the chat with what arrived while it
//! was closed). Icons with their tooltips, no labels. The pre-join screen
//! and the ringing card are drawn here too, over the window.

use rune::{Cx, El, Icon, TextStyle, col, el, icon, row, text};
use rune_kit::shell::{SplitView, TOOLBAR_HEIGHT, Toolbar};
use rune_kit::{Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit};

use crate::call::controls::{CallPopover, CallSide};
use crate::call::{ActiveCall, incoming, popovers, prejoin, side, stage};
use crate::chrome::{self, Tone};
use crate::icons;
use crate::look::{self, Look};
use crate::state::Teams;

pub use teams_model::call::CALL_BAR_H as BAR_H;

/// Tabular figures, for counts that change in place.
const TNUM: &str = "'tnum' 1";

/// What of a call covers the window `size` big: the pre-join screen, or
/// the call's surface, where the call is drawn in this window. Kit
/// overlays it builds go into `floating`, which its window mounts last.
pub fn view(s: &Teams, size: [f32; 2], cx: &Cx<Teams>, floating: &mut Vec<El>) -> Option<El> {
    if !s.call_drawn_here() {
        return None;
    }
    let t = Look::current();
    let m = s.m.read();
    if let Some(call) = &m.call.call {
        Some(surface(s, call, size, &t, cx, floating))
    } else {
        m.call.prejoin.as_ref().map(|pre| {
            let controls = crate::window_frame::buttons(cx, &t);
            prejoin::view(s, pre, size[1], &t, floating)
                .children(controls.map(|controls| controls.pin(None, Some(11.0), Some(12.0), None)))
        })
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

/// The in-call surface, in rune-kit's shell (`SplitView`), in either
/// window: a flat stage below the window bar, the controls, and the
/// side panel as its inspector, opened, closed and resized on this
/// window's own pane state, which follows the model's (`sync_call_pane`).
/// The bar's menus go into `floating`, over the window, each closing
/// through its own close ([`Teams::close_call_popover`]).
fn surface(s: &Teams, call: &ActiveCall, size: [f32; 2], t: &Look, cx: &Cx<Teams>, floating: &mut Vec<El>) -> El {
    let k = &t.kit;
    let title = t.name(&call.title).key("call-title").font(TextStyle::new(14.0, 600.0)).color(t.text).truncate().shrink();
    // A box for the clock as it reads now, room for it to grow (the view
    // runs again when the state changes the words).
    let clock = text(call.clock.get().to_string()).key("call-clock").font(look::META).color(t.tertiary).min_w(72.0).live_text(&call.clock);
    let pane = s.ui.call_here.pane;
    let side = s.m.read().call.ui.side.map(|which| side::view(s, call, which, t, floating));
    // `share_stage` already subtracts the GPUI header and bar. Account
    // for the kit toolbar's height and its hairline.
    let room = [size[0], size[1] - (TOOLBAR_HEIGHT + 1.0 - teams_model::call::CALL_HEADER_H)];
    let middle = row()
        .key("call-middle")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(stage::view(s, call, room, pane.shown_width(), t))
        .children(popovers::float(s, call));
    // The bar's menu floats over the window, over a layer opened from it
    // too (the background's setup dialog over the camera's menu), and
    // still takes presses there: the GPUI app's is `deferred` at priority
    // 10, painted and hit over its modal overlays, which are ordinary
    // children; rune lets what follows the topmost modal take input.
    floating.extend(popovers::view(s, call, t));
    let main = col().key("call-main").w_full().h_full().child(middle);
    let mut toolbar = Toolbar::new().leading(title).leading(clock);
    if let Some(controls) = crate::window_frame::buttons(cx, t) {
        toolbar = toolbar.trailing(controls);
    }
    let shell = SplitView::new(main)
        .inspector(&pane, |s: &mut Teams| &mut s.ui.call_here.pane, side.unwrap_or_else(|| col().key("call-side-none")))
        .toolbar(toolbar)
        .titlebar_inset(cx.chrome_insets().leading)
        .flat_main(true)
        .reduced_motion(cx.is_reduced_motion())
        .build(k);
    el().key("call-surface")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        // A press off the menus closes the one open; nothing under the
        // surface sees it.
        .on_press(|s: &mut Teams| s.close_call_popover())
        .cursor(rune::Cursor::Default)
        // The bar runs the window's width under the stage and the side
        // panel, as the GPUI app's: under the stage alone, a panel dragged
        // wide left it less room than its buttons take, and they ran out
        // over the panel and the window's edge (Augie, 2026-12-09).
        .child(col().key("call-rows").w_full().h_full().child(el().key("call-shell").w_full().grow(1.0).min_h(0.0).child(shell)).child(bar(s, call, t)))
        .children(side::edge(s))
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

/// A bar button: a kit ghost icon button, 36 points, with its tooltip
/// (and its shortcut's keys), its pressed fill while `on`. Out of the Tab
/// order, and a press leaves the keyboard where it was
/// ([`chrome::keeps_focus`]): Space after a click on it reaches the
/// window's keys, never the button again (the keyboard has Ctrl+Shift+M,
/// O and H).
fn button(k: &Kit, key: &str, glyph: &'static Icon, tip: &str, shortcut: Option<String>, on: bool, press: fn(&mut Teams)) -> El {
    let mut b = IconButton::new(glyph).variant(IconButtonVariant::Ghost).control_size(ControlSize::ExtraLarge).label(tip).help(tip).expanded(on);
    if let Some(shortcut) = shortcut {
        b = b.shortcut(shortcut);
    }
    chrome::keeps_focus(b.on_press(press).build(k).key(key))
}

/// The muted microphone, unmistakably red (a stand-in: rune-kit's
/// IconButton has no danger tone, gap G13): the danger tint under a red
/// edge and glyph, the kit's hover and press over it, the size, tooltip
/// and keyboard of the other bar buttons.
fn muted_button(k: &Kit, key: &str, glyph: &'static Icon, tip: &str, shortcut: Option<String>, press: fn(&mut Teams)) -> El {
    let tooltip = shortcut.map_or_else(|| tip.to_owned(), |key| format!("{tip}  {key}"));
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

/// The chevron beside a bar button, opening its menu: a kit ghost button
/// as tall as the bar's, narrower. Beside the muted microphone (`danger`)
/// its glyph is red too, as the GPUI app's is: ours then on the Kit's
/// tokens, as the muted button is (the kit's IconButton has no tone for
/// its glyph, G13), with the kit's hover and press, the pressed fill
/// while its menu is open, and the same label, tooltip and keyboard.
fn chevron(k: &Kit, key: &str, tip: &str, open: bool, danger: bool, press: fn(&mut Teams)) -> El {
    let glyph = if open { k.glyph.chevron_up } else { k.glyph.chevron_down };
    if danger {
        let face = row().key(key).role("button").label(tip).help(tip).expanded(open).size(22.0, 36.0).center().radius(k.radius.lg).fill(if open { k.c.layer_03 } else { rune::Color::TRANSPARENT });
        return chrome::keeps_focus(k.interactive(face).child(icon(glyph, 16.0).key("icon").color(k.c.danger.icon)).on_press(press));
    }
    let b = IconButton::new(glyph).variant(IconButtonVariant::GhostMuted).control_size(ControlSize::ExtraLarge).label(tip).help(tip).expanded(open).on_press(press);
    chrome::keeps_focus(b.build(k).key(key).w(22.0))
}

/// The control bar: the controls centred between two equal halves, the
/// side panels' switches riding the right one.
fn bar(s: &Teams, call: &ActiveCall, t: &Look) -> El {
    use teams_model::keymap::Command;
    let k = &t.kit;
    let open = |kind: &str| s.m.read().call.ui.popover.as_ref().is_some_and(|p| p.kind() == kind);
    let muted = call.muted;
    let cam = call.camera;
    let mute_key = s.shortcut_label(Command::CallMute);
    let mic = if muted {
        muted_button(k, "call-mic", &icons::MIC_OFF, "Unmute", mute_key, |s: &mut Teams| s.toggle_mute())
    } else {
        button(k, "call-mic", &icons::MIC, "Mute", mute_key, false, |s: &mut Teams| s.toggle_mute())
    };
    let av = pill("call-mic-pill", t)
        .child(mic)
        .child(chevron(k, "call-mic-more", "Audio devices", open("devices"), muted, |s: &mut Teams| s.toggle_call_popover("devices")))
        .child(el().w(6.0))
        .child(button(k, "call-video", if cam { &icons::VIDEO } else { &icons::VIDEO_OFF }, if cam { "Turn camera off" } else { "Turn camera on" }, s.shortcut_label(Command::CallCamera), false, |s: &mut Teams| s.toggle_camera()))
        .child(chevron(k, "call-video-more", "Camera options", open("camera"), false, |s: &mut Teams| s.toggle_call_popover("camera")))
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
        .help(s.shortcut_label(Command::CallHangUp).map_or_else(|| "Leave".to_owned(), |key| format!("Leave  {key}")))
        .on_press(|s: &mut Teams| s.end_call());
    let controls = row().gap(12.0).items_center().child(av).child(share).child(leave);
    row()
        .key("call-bar")
        .role("toolbar")
        .label("Call controls")
        .w_full()
        .h(BAR_H)
        .px(20.0)
        .items_center()
        // On the shell's own ground, as its toolbar is, under a hairline:
        // it is outside the shell, over whatever the surface covers.
        .fill(t.sidebar)
        .child(el().key("call-bar-edge").pin(Some(0.0), Some(0.0), Some(0.0), None).h(1.0).fill(t.kit.c.border_muted).inert())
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
    // variant, G13), in whichever of white and black reads on it.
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
            .child(text(format!("{}", call.chat_unseen)).key("call-chat-unseen-count").font(k.ty.small_medium.features(TNUM)).color(chrome::ink_on(k, k.c.danger.icon)))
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
