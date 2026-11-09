//! Settings > Calls' camera card, as the GPUI app's (00acaad's
//! `render_camera_settings`): the camera's background, the choice the
//! pre-join screen and the call's camera menu change too, and a preview
//! through the camera with it applied. The preview starts only when asked
//! (it turns the camera's light on), only where this window opens the
//! camera and no call or pre-join screen has it, and stops when the page
//! goes (another page, Back, a view over it), when a pre-join screen or a
//! call wants the camera, or when asked.

use std::sync::Arc;

use rune::{El, SurfaceFit, Tx, col, el, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Select, SelectAppearance};

use super::SettingsPage;
use super::view::{section, setting_row};
use crate::call::link::Preview;
use crate::call::video::{self, LOCAL_PREVIEW};
use crate::look::{self, Look};
use crate::notice::Held;
use crate::state::Teams;

/// The preview while it runs: the camera's look and its picture's pump.
pub struct SettingsCamera {
    preview: Arc<dyn Preview>,
    feed: video::Feed,
}

impl SettingsCamera {
    /// Go on on a thread with `wake` (the window's, once it has one).
    pub(crate) fn go_threaded(&mut self, wake: rune::Waker) {
        self.feed.go_threaded(wake);
    }

    /// Its picture's pump.
    pub(crate) fn feed(&self) -> &video::Feed {
        &self.feed
    }

    /// Its pump, the camera let go (the app quitting, `quit.rs`).
    pub(crate) fn into_feed(self) -> video::Feed {
        self.feed
    }
}

/// Why the preview can't start now, if it can't.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CameraHeld {
    /// This window opens no camera (an observer, offline, a copy without
    /// calls).
    Window(Held),
    /// A call or the pre-join screen has the camera.
    InUse,
}

impl Teams {
    /// Whether Settings may open the camera now, and why not: where this
    /// window opens it, with no call or pre-join screen holding it (the
    /// GPUI app's `settings_camera_allowed`).
    pub fn settings_camera_held(&self) -> Option<CameraHeld> {
        if let Some(why) = self.call_held() {
            return Some(CameraHeld::Window(why));
        }
        let m = self.m.read();
        (m.call.call.is_some() || m.call.prejoin.is_some()).then_some(CameraHeld::InUse)
    }

    /// Whether the preview runs.
    pub fn settings_camera_on(&self) -> bool {
        self.ui.settings.camera.is_some()
    }

    /// Start or stop the preview, under the chosen background; started
    /// only where [`Teams::settings_camera_held`] holds nothing.
    pub fn toggle_settings_camera(&mut self) {
        if self.ui.settings.camera.take().is_some() || self.settings_camera_held().is_some() {
            return;
        }
        let background = self.camera_background();
        let Some(preview) = self.m.read().call.dialer.as_ref().and_then(|d| d.camera_preview(None, background)) else { return };
        let source: Arc<dyn video::FrameFeed> = preview.clone();
        let feed = video::Feed::start(source, self.ui.wake.clone());
        self.ui.settings.camera = Some(SettingsCamera { preview, feed });
    }

    /// The preview stops, giving the camera up (its capture thread's stop
    /// is waited for as the look drops).
    pub fn stop_settings_camera(&mut self) {
        self.ui.settings.camera = None;
    }

    /// The preview takes `background` as it runs.
    pub(crate) fn settings_camera_background(&self, background: &teams_model::call::Background) {
        if let Some(camera) = &self.ui.settings.camera {
            camera.preview.set_background(background.clone());
        }
    }

    /// The preview's part of the poll: it stops once its page isn't
    /// showing or a call or pre-join screen wants the camera (the GPUI
    /// app's tick); headless its picture is pumped here. Whether the view
    /// changed: the preview went, its first picture came, the
    /// background's model moved on.
    pub fn settings_camera_poll(&mut self) -> bool {
        if self.ui.settings.camera.is_none() {
            return false;
        }
        if self.ui.settings.page != Some(SettingsPage::Calls) || self.settings_camera_held().is_some() {
            self.stop_settings_camera();
            return true;
        }
        let mut changed = false;
        let status = self.m.read().call.dialer.as_ref().map(|d| d.background_status()).unwrap_or_default();
        if status != self.m.read().call.background_status {
            self.m.write().call.background_status = status;
            changed = true;
        }
        if let Some(camera) = self.ui.settings.camera.as_mut() {
            changed |= camera.feed.step();
        }
        changed
    }

    /// `name` chosen from the page's background list: its entry by name
    /// ("Choose a picture…" asks the desktop's file picker).
    pub fn choose_settings_background(&mut self, name: &str, tx: &mut Tx) {
        self.ui.settings.background_open = false;
        let Some((id, _)) = background_choices(&self.camera_background()).into_iter().find(|(_, n)| n == name) else { return };
        self.choose_background_entry(id, tx);
    }
}

/// The background list's choices, (entry id, name): none, then the
/// pre-join screen's entries, told apart as its list's are (a picture
/// named "Blur" listed as "Blur (2)").
fn background_choices(current: &teams_model::call::Background) -> Vec<(Option<String>, String)> {
    crate::call::prejoin::told_apart("None".to_owned(), &crate::call::prejoin::background_entries(current))
}

/// The Camera section: the background, chosen from a kit Select as on
/// the pre-join screen (the GPUI app's pills, by label, G19), the
/// preview's kit Button, and while it runs the picture under them. Its
/// list goes into `floating`.
pub(super) fn view(s: &Teams, t: &Look, floating: &mut Vec<El>) -> El {
    let k = &t.kit;
    let background = s.camera_background();
    let choices = background_choices(&background);
    let names: Vec<&str> = choices.iter().map(|(_, n)| n.as_str()).collect();
    let selected = background.entry_id();
    let current = choices.iter().find(|(id, _)| *id == selected).map_or("None", |(_, n)| n.as_str());
    let select = Select::new("settings-bg-select", &names)
        .current(Some(current))
        .appearance(SelectAppearance::Field)
        .width(260.0)
        .open(s.ui.settings.background_open)
        .on_toggle(|s: &mut Teams| s.ui.settings.background_open = !s.ui.settings.background_open)
        .on_close(|s: &mut Teams| s.ui.settings.background_open = false)
        .on_choose(|s: &mut Teams, name: &str, tx: &mut Tx| s.choose_settings_background(name, tx))
        .build(k, floating);
    let held = s.settings_camera_held();
    let on = s.settings_camera_on();
    let switch = Button::new(if on { "Stop preview" } else { "Preview camera" })
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Large)
        .disabled(held.is_some())
        .on_press(|s: &mut Teams| s.toggle_settings_camera())
        .build(k)
        .key("settings-camera-preview");
    let note = match held {
        None => "A look through the camera with the background applied, seen only here.",
        Some(CameraHeld::InUse) => "A call has the camera now: its camera menu has a preview.",
        Some(CameraHeld::Window(Held::NotYet)) => "Calls aren't in this copy, so it doesn't open the camera. Preview it in teams-client.",
        Some(CameraHeld::Window(_)) => "This copy joins no calls beside teams-client, so it doesn't open the camera. Preview it in teams-client.",
    };
    let mut rows = vec![
        setting_row(
            t,
            "row-background",
            "Background",
            "What is behind you on camera in a meeting or call: blurred, or a picture in its place. The pre-join screen and the call's camera menu change the same choice.",
            select,
        ),
        setting_row(t, "row-camera-preview", "Preview", note, switch),
    ];
    rows.extend(s.ui.settings.camera.as_ref().map(|camera| picture(s, camera, &background, t)));
    section(t, "Camera", rows)
}

/// The preview's picture, 480 by 270 at most: the camera's, or a word
/// while it starts, the background's state over it.
fn picture(s: &Teams, camera: &SettingsCamera, background: &teams_model::call::Background, t: &Look) -> El {
    let k = &t.kit;
    let surface = camera.feed.snapshot().slots.get(&LOCAL_PREVIEW).map(|v| v.surface.clone());
    let mut frame = col().key("settings-camera-picture").w_full().max_w(480.0).h(270.0).radius(10.0).fill(k.c.bg_deep).clip_rounded(10.0).center();
    frame = match surface {
        Some(surface) => frame.child(el().key("settings-camera-video").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).native_surface(&surface, SurfaceFit::Fill)),
        None => frame.child(text("Starting the camera…").key("settings-camera-starting").font(look::SMALL).color(t.tertiary)),
    };
    frame = frame.children(crate::call::prejoin::background_pill(s, background, false, t));
    col().w_full().px(12.0).pt(4.0).pb(12.0).child(frame)
}
