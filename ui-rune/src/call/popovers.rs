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

use rune::{Align, Color, Effect, El, Side, Spring, SpringPair, SurfaceFit, Transition, col, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize};
use teams_model::call::CALL_REACTIONS;

use crate::call::controls::{CallPopover, VideoPanel};
use crate::call::link::{Device, Devices};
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
/// [`Teams::close_call_popover`].
pub fn view(s: &Teams, call: &ActiveCall, t: &Look) -> Option<El> {
    let model = s.m.read();
    let popover = model.call.ui.popover.as_ref()?;
    let k = &t.kit;
    let anchored = match popover {
        // The menus as a kit Menu shows (a stand-in: G1 to G5): no
        // entrance, a fade out.
        CallPopover::Devices(devices) => devices_menu(call, devices, t).anchored_fit("call-mic-pill", Side::Top, Align::Start, 8.0).transition(menu_fade()).motion(k.motion.overlay),
        CallPopover::Camera(panel) => {
            let at = if panel.is_some() { VIDEO_AT.0 } else { CAMERA_AT.0 };
            camera_menu(s, call, panel.as_ref(), t).anchored_fit(at, Side::Top, Align::Start, 8.0).transition(menu_fade()).motion(k.motion.overlay)
        }
        // The panel on the kit's raised surface, with its entrance.
        CallPopover::Reactions => chrome::raised_in(k, reactions(s, t), REACTIONS_AT.0, Side::Top, Align::Start, 8.0),
    };
    // A press on it is its own, not the surface's under it.
    Some(anchored.on_press(|_: &mut Teams| {}))
}

/// A kit Menu's motion (its `menu_anchor`): there the frame it opens,
/// fading out over a quarter second.
fn menu_fade() -> Transition {
    Transition { insertion: Effect::IDENTITY, removal: Effect::opacity(0.0), springs: SpringPair::new(Spring::new(0.1, 0.0), Spring::new(0.25, 0.0)), ..Transition::identity() }
}

/// A row of a list: its name, ticked at its end when chosen, as a kit
/// MenuItem.
fn choice(key: String, name: String, chosen: bool, t: &Look) -> El {
    chrome::menu_item(t, key, None, name).child(chrome::menu_check(t, chosen))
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
    let current = s.camera_background();
    let selected = current.entry_id();
    let mut list: Vec<(Option<String>, String)> = vec![(None, "None".to_owned())];
    list.extend(crate::call::prejoin::background_entries(&current).into_iter().map(|d| (Some(d.id), d.name)));
    let rows = list.into_iter().map(|(id, name)| {
        let chosen = id == selected;
        let key = format!("call-video-bg-{}", id.clone().unwrap_or_default());
        choice(key, name, chosen, t).on_press_tx(move |s: &mut Teams, tx: &mut rune::Tx| s.choose_background_entry(id.clone(), tx))
    });
    let (glyph, words) = if panel.is_some() { (&icons::VIDEO_OFF, "Hide preview") } else { (&icons::VIDEO, "Preview camera") };
    let switch = chrome::menu_item(t, "call-video-preview", Some(glyph), words).on_press(|s: &mut Teams| s.toggle_camera_preview());
    chrome::menu(t)
        .key("call-camera-menu")
        .w(if panel.is_some() { 360.0 } else { 260.0 })
        .children(panel.map(|p| video_panel(s, call, p, t)))
        .child(chrome::menu_heading(t, "Background"))
        .children(rows)
        .child(chrome::menu_separator(t))
        .child(switch)
}

/// The camera's picture at the top of its menu: what the call sends, or
/// the private look; the camera's switch under it.
fn video_panel(s: &Teams, call: &ActiveCall, panel: &VideoPanel, t: &Look) -> El {
    let k = &t.kit;
    let sending = call.camera;
    let surface = match panel {
        VideoPanel::Sending => s.m.read().call.ui.video.slots.get(&LOCAL_PREVIEW).map(|v| v.surface.clone()),
        VideoPanel::Private(look) => look.as_ref().and_then(|(_, feed)| feed.snapshot().slots.get(&LOCAL_PREVIEW).map(|v| v.surface.clone())),
    };
    let mut picture = col().key("call-video-picture").w_full().h(195.0).radius(k.radius.md).fill(k.c.bg_deep).clip_rounded(k.radius.md).center();
    picture = match surface {
        Some(surface) => picture.child(rune::el().key("call-video-surface").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).native_surface(&surface, SurfaceFit::Fill)),
        None => picture.child(text("Starting the camera…").key("call-video-starting").font(look::SMALL).color(t.tertiary)),
    };
    picture = picture.children(crate::call::prejoin::background_pill(s, &s.camera_background(), false, t));
    if !sending {
        // Over the picture, whatever the theme: white on a dark wash.
        picture = picture.child(row().pin(Some(8.0), Some(8.0), None, None).px(8.0).py(3.0).radius(k.radius.sm).fill(Color::BLACK.alpha(0.6)).child(text("Preview: only you can see this").font(look::META).color(k.c.white)));
    }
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
        k.interactive(col().key(format!("call-react-{name}")).role("button").label(name).size(40.0, 40.0).radius(k.radius.md).center())
            .child(crate::call::faces::face(s, name, crate::call::faces::PICKER_FACE, t))
            .on_press(move |s: &mut Teams| s.react_on_call(name))
    });
    crate::reactions::popup::surface(t, row().key("call-reactions").padding(6.0).gap(4.0), k.radius.xl).children(faces)
}

/// The reaction we sent, large over the stage's corner while it floats.
pub fn float(s: &Teams, call: &ActiveCall, t: &Look) -> Option<El> {
    let (name, _) = call.reaction.as_ref()?;
    // It rises 12 points as it comes, with a fade (`chrome::rise`).
    Some(
        col()
            .key("call-reaction-float")
            .pin(Some(24.0), None, None, Some(24.0))
            .transition(chrome::rise())
            .child(crate::call::faces::face(s, name, crate::call::faces::FLOAT_FACE, t)),
    )
}
