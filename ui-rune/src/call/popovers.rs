//! The bar's menus, as the GPUI app's (`render_call_devices`,
//! `render_camera_menu`, `render_video_panel`, `render_call_reactions`):
//! each over its pill, one at a time, a press on the surface off it
//! closing it. The microphone's lists the microphones and speakers (the
//! one in use ticked); the camera's the backgrounds and "Preview camera",
//! staying open as a background is picked; the preview, at the camera
//! menu's top while shown, shows what the call sends, or with the camera
//! off a private look nobody else sees, and turns the camera on or off;
//! the reactions are the call's five faces.
//! Each hangs 8 points over its pill from where the GPUI app offsets it
//! along the pill (calls.rs's `popover` offsets): the devices from the
//! microphone's pill's left edge, the camera's menu 76 points in, or 40
//! (over the camera's button) with its preview, the reactions 40 before
//! the share pill; the reactions carry Tailwind's shadow-lg.

use rune::{Align, Color, El, Side, col, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Placement};
use teams_model::call::CALL_REACTIONS;

use crate::call::controls::{CallPopover, VideoPanel};
use crate::call::link::{Device, Devices};
#[cfg(not(target_arch = "wasm32"))]
use crate::call::video::LOCAL_PREVIEW;
use crate::call::{ActiveCall, DevicePicker};
use crate::chrome;
use crate::icons;
use crate::look::{self, Look};
use crate::state::Teams;

/// The points along the pills (their keys, and how far along) the
/// camera's menu, the menu with its preview and the reactions hang from.
pub const CAMERA_AT: (&str, f32) = ("call-pop-camera", 76.0);
pub const VIDEO_AT: (&str, f32) = ("call-pop-video", 40.0);
pub const REACTIONS_AT: (&str, f32) = ("call-pop-reactions", -40.0);

/// The open menu over its pill, if one is open, for the window's
/// floating layer. Not a modal: the bar under it still takes presses (a
/// press on Mute mutes), a press elsewhere on the surface closes it, and
/// Escape does (`Teams::call_key`), each through
/// [`Teams::close_call_popover`]. Its rows are a `menu` focus group, as
/// our other menus' (`chrome::menu`): once the keyboard is on one (Tab
/// reaches it; the bar's buttons are out of the Tab order), Up and Down
/// walk them and Enter or Space chooses.
pub fn view(s: &Teams, call: &ActiveCall, t: &Look) -> Option<El> {
    let model = s.m.read();
    let popover = model.call.ui.popover.as_ref()?;
    let k = &t.kit;
    let anchored = match popover {
        // The menus placed as a kit Menu is (`popover::anchored`; the menus
        // themselves stand-ins: G1 to G5): no entrance, a fade out.
        CallPopover::Devices => rune_kit::popover::anchored(k, devices_menu(call, &model.call.listed, t), "call-mic-pill", Placement::TopStart, 8.0),
        CallPopover::Camera(panel) => {
            let at = if panel.is_some() { VIDEO_AT.0 } else { CAMERA_AT.0 };
            rune_kit::popover::anchored(k, camera_menu(s, call, panel.as_ref(), t), at, Placement::TopStart, 8.0)
        }
        // The panel on the kit's raised surface, with its entrance.
        CallPopover::Reactions => chrome::raised_in(k, reactions(s, t), REACTIONS_AT.0, Side::Top, Align::Start, 8.0),
    };
    // A press on it is its own, not the surface's under it.
    Some(anchored.on_press(|_: &mut Teams| {}).cursor(rune::Cursor::Default))
}

/// A row of a list: its name, ticked at its end when chosen, as a kit
/// MenuItem; a row of a menu that isn't modal (`chrome::bar_menu_item`:
/// lit under the pointer, focusable with a ring), so the call's chat box
/// keeps the keyboard while the pointer is over it.
fn choice(key: String, name: String, chosen: bool, t: &Look) -> El {
    chrome::menu_choice(t, chrome::bar_menu_item(t, key, None, name), chosen)
}

/// The microphone's menu: the microphones and the speakers.
fn devices_menu(call: &ActiveCall, devices: &Devices, t: &Look) -> El {
    let section = |which: DevicePicker, title: &'static str, list: &[Device], selected: Option<&str>| {
        let mut entries: Vec<(Option<String>, String)> = vec![(None, "System default".to_owned())];
        entries.extend(list.iter().map(|d| (Some(d.id.clone()), d.name.clone())));
        col().items_stretch().child(chrome::menu_heading(t, title)).children(entries.into_iter().map(move |(id, name)| {
            let chosen = id.as_deref() == selected;
            let key = format!("call-dev-{title}-{}", id.clone().unwrap_or_default());
            choice(key, name, chosen, t).on_press(move |s: &mut Teams| s.pick_call_device(which, id.clone()))
        }))
    };
    chrome::menu(t)
        .key("call-devices")
        .w(360.0)
        .max_h(360.0)
        .scroll(rune::ScrollSpec { stick_bottom: false })
        .child(section(DevicePicker::Mic, "Microphone", &devices.inputs, call.mic.as_deref()))
        .child(chrome::menu_separator(t))
        .child(section(DevicePicker::Speaker, "Speaker", &devices.outputs, call.speaker.as_deref()))
}

/// The camera's menu: the preview while it is shown, the backgrounds,
/// and the preview's switch. Picking a background keeps it open, so the
/// change can be watched and another tried.
fn camera_menu(s: &Teams, call: &ActiveCall, panel: Option<&VideoPanel>, t: &Look) -> El {
    let (glyph, words) = if panel.is_some() { (&icons::VIDEO_OFF, "Hide preview") } else { (&icons::VIDEO, "Preview camera") };
    let switch = chrome::bar_menu_item(t, "call-video-preview", Some(glyph), words).on_press(|s: &mut Teams| s.toggle_camera_preview());
    #[cfg(feature = "calls")]
    let keep = super::keep::controls(s, super::keep::Preview::Call, t);
    #[cfg(not(feature = "calls"))]
    let keep: Option<El> = None;
    chrome::menu(t)
        .key("call-camera-menu")
        .w(if panel.is_some() { 360.0 } else { 260.0 })
        .children(panel.map(|p| video_panel(s, call, p, t)))
        .child(chrome::menu_heading(t, "Background"))
        .child(super::backgrounds::gallery(s, "call-video-bg", 68.0, t).px(4.0).pb(4.0))
        .children(keep)
        .child(chrome::menu_separator(t))
        .child(switch)
}

/// The camera's picture at the top of its menu: what the call sends, or
/// the private look; the camera's switch under it.
fn video_panel(s: &Teams, call: &ActiveCall, _panel: &VideoPanel, t: &Look) -> El {
    let k = &t.kit;
    let sending = call.camera;
    #[cfg(target_arch = "wasm32")]
    let surface = s.camera_frame();
    #[cfg(not(target_arch = "wasm32"))]
    let surface = match _panel {
        VideoPanel::Sending => s.m.read().call.ui.video.slots.get(&LOCAL_PREVIEW).map(|v| v.surface.clone()),
        VideoPanel::Private(look) => look.as_ref().and_then(|(_, feed)| feed.snapshot().slots.get(&LOCAL_PREVIEW).map(|v| v.surface.clone())),
    };
    let mut picture = col().key("call-video-picture").w_full().h(195.0).radius(k.radius.md).fill(k.c.bg_deep).clip_rounded(k.radius.md).center();
    picture = match surface {
        #[cfg(target_arch = "wasm32")]
        Some(frame) => picture.child(frame.key("call-video-surface")),
        #[cfg(not(target_arch = "wasm32"))]
        Some(surface) => picture.child(rune::el().key("call-video-surface").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).native_surface(&surface, rune::SurfaceFit::Fill)),
        None => picture.child(text("Starting the camera…").key("call-video-starting").font(look::SMALL).color(t.tertiary)),
    };
    picture = picture.children(crate::call::prejoin::background_pill(s, &s.camera_background(), false, t));
    if !sending {
        // Over the picture, whatever the theme: white on a dark wash.
        picture = picture.child(row().pin(Some(8.0), Some(8.0), None, None).px(8.0).py(3.0).radius(k.radius.sm).fill(Color::BLACK.alpha(0.6)).child(text("Preview: only you can see this").font(look::META).color(k.c.white)));
    }
    #[cfg(feature = "calls")]
    let picture = picture.children(super::keep::overlay(s, super::keep::Preview::Call, t));
    let switch = Button::new(if sending { "Turn camera off" } else { "Turn camera on" })
        .variant(if sending { ButtonVariant::Neutral } else { ButtonVariant::Submit })
        .control_size(ControlSize::Large)
        .on_press(|s: &mut Teams| s.toggle_camera())
        .build(k);
    col().key("call-video-panel").padding(4.0).gap(6.0).child(picture).child(chrome::keeps_focus(switch.key("call-video-switch").w_full()))
}

/// The reactions: the faces in a row over the button, each lit under the
/// pointer and pressed as the kit's rows are.
fn reactions(s: &Teams, t: &Look) -> El {
    let k = &t.kit;
    let faces = CALL_REACTIONS.iter().map(|&name| {
        let button = IconButton::from_el(crate::call::faces::face(s, name, crate::call::faces::PICKER_FACE))
            .variant(IconButtonVariant::Ghost).side(40.0).label(name)
            .on_press(move |s: &mut Teams| s.react_on_call(name))
            .build(k);
        chrome::keeps_focus(button.key(format!("call-react-{name}")))
    });
    crate::reactions::popup::surface(t, row().key("call-reactions").padding(6.0).gap(4.0), k.radius.xl).children(faces)
}

/// The reaction we sent, large over the stage's corner while it floats.
pub fn float(s: &Teams, call: &ActiveCall) -> Option<El> {
    let (name, _) = call.reaction.as_ref()?;
    // It rises 12 points as it comes, with a fade (`chrome::rise`).
    Some(
        col()
            .key("call-reaction-float")
            .pin(Some(24.0), None, None, Some(24.0))
            .transition(chrome::rise())
            .child(crate::call::faces::face(s, name, crate::call::faces::FLOAT_FACE)),
    )
}
