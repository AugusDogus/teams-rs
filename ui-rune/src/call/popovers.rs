//! The bar's menus, as the GPUI app's (`render_call_devices`,
//! `render_camera_menu`, `render_video_panel`, `render_call_reactions`):
//! each over its pill, one at a time, a press on the surface off it
//! closing it. The microphone's lists the microphones and speakers (the
//! one in use ticked); the camera's the backgrounds and "Preview camera";
//! the preview shows what the call sends, or with the camera off a
//! private look nobody else sees, and turns the camera on or off; the
//! reactions are the call's five faces.
//! Each hangs 8 points over its pill from where the GPUI app offsets it
//! along the pill (calls.rs's `popover` offsets): the devices from the
//! microphone's pill's left edge, the camera's menu 76 points in, the
//! picture 40 in (over the camera's button), the reactions 40 before the
//! share pill; the panels carry Tailwind's shadow-lg.

use rune::{Align, Color, Cursor, El, Shadow, Side, SurfaceFit, TextStyle, col, el, icon, row, text};
use teams_model::call::CALL_REACTIONS;

use crate::call::controls::CallPopover;
use crate::call::link::{Device, Devices};
use crate::call::video::LOCAL_PREVIEW;
use crate::call::{ActiveCall, DevicePicker};
use crate::icons;
use crate::look::{self, Look};
use crate::state::Teams;

const HEAD: TextStyle = TextStyle::new(11.0, 400.0).lh(16.0);

/// The points along the pills (their keys, and how far along) the
/// camera's menu, its picture and the reactions hang from.
pub const CAMERA_AT: (&str, f32) = ("call-pop-camera", 76.0);
pub const VIDEO_AT: (&str, f32) = ("call-pop-video", 40.0);
pub const REACTIONS_AT: (&str, f32) = ("call-pop-reactions", -40.0);

/// The open menu over its pill, if one is open.
pub fn view(s: &Teams, call: &ActiveCall, t: &Look) -> Option<El> {
    let model = s.m.read();
    let popover = model.call.ui.popover.as_ref()?;
    let (panel, anchor) = match popover {
        CallPopover::Devices(devices) => (devices_menu(call, devices, t), "call-mic-pill"),
        CallPopover::Camera => (camera_menu(s, t), CAMERA_AT.0),
        CallPopover::Video(preview) => (video_panel(s, call, preview.as_ref().map(|(_, feed)| feed), t), VIDEO_AT.0),
        CallPopover::Reactions => (reactions(s, t), REACTIONS_AT.0),
    };
    // Up from its pill, 4 points (the GPUI app's `pop_in(.., 0, 4)`).
    Some(panel.on_press(|_: &mut Teams| {}).transition(crate::motion::pop_in(0.0, crate::motion::POP_TRAVEL)).anchored_fit(anchor, Side::Top, Align::Start, 8.0))
}

/// Tailwind's shadow-lg, which the GPUI app's call panels and the
/// pre-join lists carry.
pub(crate) fn shadow_lg(e: El) -> El {
    e.box_shadow(Shadow { x: 0.0, y: 10.0, blur: 15.0, spread: -3.0, color: Color::BLACK.alpha(0.1), inset: false })
        .box_shadow(Shadow { x: 0.0, y: 4.0, blur: 6.0, spread: -4.0, color: Color::BLACK.alpha(0.1), inset: false })
}

fn panel(key: &str, w: f32, t: &Look) -> El {
    shadow_lg(col().key(key).w(w).padding(6.0).gap(1.0).radius(10.0).fill(t.raised).border(1.0, t.border_strong))
}

fn heading(label: &str, t: &Look) -> El {
    col().px(10.0).pt(8.0).pb(4.0).child(text(label).font(HEAD).color(t.tertiary))
}

/// A row of a list: a tick when chosen, its name.
fn choice(key: String, name: String, chosen: bool, t: &Look) -> El {
    row()
        .key(key)
        .h(30.0)
        .px(10.0)
        .gap(8.0)
        .items_center()
        .radius(6.0)
        .hover(t.overlay)
        .cursor(Cursor::Pointer)
        .child(col().w(14.0).children(chosen.then(|| icon(&icons::CHECK, 14.0).color(t.accent))))
        .child(text(name).font(look::LABEL).color(t.text).truncate().grow(1.0).min_w(0.0))
}

/// The microphone's menu: the microphones and the speakers.
fn devices_menu(call: &ActiveCall, devices: &Devices, t: &Look) -> El {
    let section = |which: DevicePicker, title: &'static str, list: &[Device], selected: Option<&str>| {
        let mut entries: Vec<(Option<String>, String)> = vec![(None, "System default".to_owned())];
        entries.extend(list.iter().map(|d| (Some(d.id.clone()), d.name.clone())));
        col().gap(1.0).child(heading(title, t)).children(entries.into_iter().map(move |(id, name)| {
            let chosen = id.as_deref() == selected;
            let key = format!("call-dev-{title}-{}", id.clone().unwrap_or_default());
            choice(key, name, chosen, t).on_press(move |s: &mut Teams| s.pick_call_device(which, id.clone()))
        }))
    };
    panel("call-devices", 360.0, t)
        .max_h(360.0)
        .scroll(rune::ScrollSpec { stick_bottom: false })
        .child(section(DevicePicker::Mic, "Microphone", &devices.inputs, call.mic.as_deref()))
        .child(section(DevicePicker::Speaker, "Speaker", &devices.outputs, call.speaker.as_deref()))
}

/// The camera's menu: the backgrounds, and the preview.
fn camera_menu(s: &Teams, t: &Look) -> El {
    let current = s.camera_background();
    let selected = current.entry_id();
    let mut list: Vec<(Option<String>, String)> = vec![(None, "None".to_owned())];
    list.extend(crate::call::prejoin::background_entries(&current).into_iter().map(|d| (Some(d.id), d.name)));
    let rows = list.into_iter().map(|(id, name)| {
        let chosen = id == selected;
        let key = format!("call-video-bg-{}", id.clone().unwrap_or_default());
        choice(key, name, chosen, t).on_press_tx(move |s: &mut Teams, tx: &mut rune::Tx| s.choose_background_entry(id.clone(), tx))
    });
    let preview = row()
        .key("call-video-preview")
        .h(30.0)
        .px(10.0)
        .gap(8.0)
        .items_center()
        .radius(6.0)
        .hover(t.overlay)
        .cursor(Cursor::Pointer)
        .child(col().w(14.0).child(icon(&icons::VIDEO, 14.0).color(t.secondary)))
        .child(text("Preview camera").font(look::LABEL).color(t.text))
        .on_press(|s: &mut Teams| s.toggle_call_popover("video"));
    panel("call-camera-menu", 260.0, t).child(heading("Background", t)).children(rows).child(el().w_full().h(1.0).my(4.0).fill(t.border)).child(preview)
}

/// The camera's picture: what the call sends, or the private look; the
/// camera's switch under it.
fn video_panel(s: &Teams, call: &ActiveCall, preview: Option<&crate::call::video::Feed>, t: &Look) -> El {
    let sending = call.camera;
    let surface = if sending {
        s.m.read().call.ui.video.slots.get(&LOCAL_PREVIEW).map(|v| v.surface.clone())
    } else {
        preview.and_then(|feed| feed.snapshot().slots.get(&LOCAL_PREVIEW).map(|v| v.surface.clone()))
    };
    let mut picture = col().key("call-video-picture").w_full().h(195.0).radius(8.0).fill(t.canvas).clip_rounded(8.0).center();
    picture = match surface {
        Some(surface) => picture.child(el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).native_surface(&surface, SurfaceFit::Fill)),
        None => picture.child(text("Starting the camera…").font(look::SMALL).color(t.tertiary)),
    };
    picture = picture.children(crate::call::prejoin::background_pill(s, &s.camera_background(), false, t));
    if !sending {
        picture = picture.child(row().pin(Some(8.0), Some(8.0), None, None).px(8.0).py(3.0).radius(6.0).fill(Color::BLACK.alpha(0.6)).child(text("Preview: only you can see this").font(look::META).color(Color::WHITE)));
    }
    let switch = row()
        .key("call-video-switch")
        .mt(2.0)
        .h(34.0)
        .w_full()
        .radius(8.0)
        .fill(if sending { t.overlay_strong } else { t.accent })
        .hover(look::faded(t.raised, 0.85))
        .center()
        .cursor(Cursor::Pointer)
        .child(text(if sending { "Turn camera off" } else { "Turn camera on" }).font(look::LABEL_STRONG).color(if sending { t.text } else { Color::WHITE }))
        .on_press(|s: &mut Teams| s.toggle_camera());
    panel("call-video-panel", 360.0, t).gap(6.0).child(picture).child(switch)
}

/// The reactions: the faces in a row over the button.
fn reactions(s: &Teams, t: &Look) -> El {
    let faces = CALL_REACTIONS.iter().map(|&name| {
        col()
            .key(format!("call-react-{name}"))
            .size(40.0, 40.0)
            .radius(8.0)
            .center()
            .hover(t.overlay)
            .press(look::faded(t.raised, 0.65))
            .cursor(Cursor::Pointer)
            .child(crate::call::faces::face(s, name, crate::call::faces::PICKER_FACE, t))
            .on_press(move |s: &mut Teams| s.react_on_call(name))
    });
    crate::menu::glass(t, row().key("call-reactions").padding(6.0).gap(4.0).radius(12.0)).children(faces)
}

/// The reaction we sent, large over the stage's corner while it floats.
pub fn float(s: &Teams, call: &ActiveCall, t: &Look) -> Option<El> {
    let (name, _) = call.reaction.as_ref()?;
    // It rises 12 points as it comes (`call-reaction-float`).
    Some(
        col()
            .key("call-reaction-float")
            .pin(Some(24.0), None, None, Some(24.0))
            .transition(crate::motion::pop_in(0.0, 12.0))
            .child(crate::call::faces::face(s, name, crate::call::faces::FLOAT_FACE, t)),
    )
}
