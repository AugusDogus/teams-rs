//! The call's controls, as the GPUI app's bar has them: mute, the camera,
//! the screen share, a reaction, leave; each pill's menu (the microphone's
//! devices, the camera's backgrounds and its preview, the reactions), one
//! open at a time; the side panel's switches (the people, a meeting's
//! notes, the chat), one panel at a time; and the shortcuts while a call
//! runs: Ctrl+Shift+M mutes, Ctrl+Shift+O turns the camera, Ctrl+Shift+H
//! hangs up.

use std::sync::Arc;

use rune::{FileDialogOptions, FileDialogResult, Key, KeyEvent, Tx};
use teams_model::call::Background;
use teams_model::zoom::ZoomPan;

use crate::call::link::Preview;
use crate::call::video::{self, Board};
use crate::call::{CallLink, DevicePicker, REACTION_SHOWN};
use crate::state::Teams;

/// How far the shared screen zooms past its fit (the GPUI app's 8x).
pub const SHARE_MAX_ZOOM: f32 = 8.0;

/// The call surface's own state.
pub struct CallUi {
    /// The panel beside the stage.
    pub side: Option<CallSide>,
    /// The bar's menu open.
    pub popover: Option<CallPopover>,
    /// The side panel's width: prefs.json's, then as dragged.
    pub panel_w: f32,
    /// The viewer's look at a shared screen.
    pub share_view: ZoomPan,
    /// Where a press on the shared screen landed, for its double click.
    pub share_pressed_at: (f32, f32),
    /// The video's sources as the window last copied them.
    pub video: Board,
    /// The meeting's notes, once asked for.
    pub notes: Option<crate::call::notes::CallNotes>,
}

impl Default for CallUi {
    fn default() -> Self {
        CallUi { side: None, popover: None, panel_w: crate::call::CALL_PANEL_W, share_view: ZoomPan::new(SHARE_MAX_ZOOM), share_pressed_at: (0., 0.), video: Board::default(), notes: None }
    }
}

/// Which panel is beside the stage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallSide {
    Chat,
    People,
    Notes,
}

/// Which of the bar's menus is open.
pub enum CallPopover {
    /// The microphone's chevron: the microphones and speakers, as listed
    /// when it opened.
    Devices,
    /// The camera's chevron: the camera's preview at its top while it is
    /// shown, the backgrounds, and the preview's switch. It stays open as
    /// a background is picked, so the change can be watched.
    Camera(Option<VideoPanel>),
    /// The reactions.
    Reactions,
}

impl CallPopover {
    pub fn kind(&self) -> &'static str {
        match self {
            CallPopover::Devices => "devices",
            CallPopover::Camera(_) => "camera",
            CallPopover::Reactions => "reactions",
        }
    }
}

/// What the preview in the camera's menu shows.
pub enum VideoPanel {
    /// What the call sends: the camera is on.
    Sending,
    /// With the camera off, a private look through it nobody else sees
    /// (none when the dialer opened none).
    Private(Option<(Arc<dyn Preview>, video::Feed)>),
}

impl Teams {
    fn link(&self) -> Option<Arc<dyn CallLink>> {
        self.m.read().call.call.as_ref().map(|c| c.link.clone())
    }

    /// Mute or unmute.
    pub fn toggle_mute(&mut self) {
        let mut m = self.m.write();
        let Some(call) = m.call.call.as_mut() else { return };
        call.muted = !call.muted;
        call.link.set_muted(call.muted);
    }

    /// Turn the camera on or off. The camera menu's preview, when shown,
    /// follows it: the private look gives the camera up before the call
    /// opens it, and takes it back when the camera goes off.
    pub fn toggle_camera(&mut self) {
        let background = self.camera_background();
        let on = {
            let mut m = self.m.write();
            let Some(call) = m.call.call.as_mut() else { return };
            call.camera = !call.camera;
            call.camera
        };
        // The call takes the camera from Settings' preview.
        self.stop_settings_camera();
        let shown = self.camera_preview_shown();
        if shown {
            self.m.write().call.ui.popover = Some(CallPopover::Camera(Some(VideoPanel::Sending)));
        }
        if let Some(link) = self.link() {
            link.set_camera(on.then_some(background));
        }
        if shown && !on {
            let private = self.panel_preview();
            self.m.write().call.ui.popover = Some(CallPopover::Camera(Some(VideoPanel::Private(private))));
        }
    }

    /// Whether the camera menu is open with its preview shown.
    pub(super) fn camera_preview_shown(&self) -> bool {
        matches!(self.m.read().call.ui.popover, Some(CallPopover::Camera(Some(_))))
    }

    /// Show or hide the preview at the top of the open camera menu (its
    /// "Preview camera"), the menu staying open either way: what the call
    /// sends, or with the camera off a private look through it, to see how
    /// you look and what is behind you before anyone else does.
    pub fn toggle_camera_preview(&mut self) {
        if !matches!(self.m.read().call.ui.popover, Some(CallPopover::Camera(_))) {
            return;
        }
        let Some(sending) = self.m.read().call.call.as_ref().map(|c| c.camera) else { return };
        let next = if self.camera_preview_shown() {
            None
        } else if sending {
            Some(VideoPanel::Sending)
        } else {
            Some(VideoPanel::Private(self.panel_preview()))
        };
        self.m.write().call.ui.popover = Some(CallPopover::Camera(next));
    }

    /// A private look through the camera, under the chosen background.
    fn panel_preview(&self) -> Option<(Arc<dyn Preview>, video::Feed)> {
        let background = self.camera_background();
        let m = self.m.read();
        let call = m.call.call.as_ref()?;
        let preview = m.call.dialer.as_ref()?.camera_preview(call.camera_device.clone(), background)?;
        let feed: Arc<dyn video::FrameFeed> = preview.clone();
        Some((preview, video::Feed::start(feed, m.call.wake.clone())))
    }

    /// Start sharing the screen (the desktop's picker chooses the source),
    /// or stop. While the OS picker is still open, `call.sharing` stays false
    /// so any remote presenter remains visible until a source is actually chosen.
    pub fn toggle_share(&mut self) {
        let now = self.ui.clock.now();
        let mut m = self.m.write();
        let Some(call) = m.call.call.as_mut() else { return };
        if call.sharing {
            call.sharing = false;
            call.share_asked = None;
            call.link.set_screen_share(false);
        } else {
            call.link.set_screen_share(true);
            if call.link.is_sharing() {
                call.sharing = true;
                call.share_asked = Some(now);
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            m.call.ui.share_view.reset();
            drop(m);
            self.sync_sample_slide();
        }
    }

    /// Send a reaction, and float it over the stage for a moment.
    pub fn react_on_call(&mut self, name: &str) {
        let until = self.ui.clock.now() + REACTION_SHOWN;
        let mut m = self.m.write();
        let Some(call) = m.call.call.as_mut() else { return };
        call.link.react(name);
        call.reaction = Some((name.to_owned(), until));
        drop(m);
        self.m.write().call.ui.popover = None;
        self.sync_call_reaction_faces();
    }

    /// Open the bar's menu `which`, or close it when it is the one open.
    pub fn toggle_call_popover(&mut self, which: &'static str) {
        if self.m.read().call.ui.popover.as_ref().is_some_and(|p| p.kind() == which) {
            self.m.write().call.ui.popover = None;
            return;
        }
        self.m.write().call.ui.popover = match which {
            "devices" => {
                self.list_call_devices();
                Some(CallPopover::Devices)
            }
            "camera" => Some(CallPopover::Camera(None)),
            "reactions" => Some(CallPopover::Reactions),
            _ => None,
        };
        // The reactions' faces, animated (their strips wanted as it opens).
        if which == "reactions" {
            self.want_call_reaction_faces();
        }
    }

    /// The bar's menu closes: a press on the surface off it, Escape, a
    /// choice made. Its own close, as each overlay that isn't a layer has
    /// (`chrome`'s rule): the layers' `dismiss_top_layer` is never it.
    pub fn close_call_popover(&mut self) {
        let reactions = self.m.read().call.ui.popover.as_ref().is_some_and(|p| p.kind() == "reactions");
        self.m.write().call.ui.popover = None;
        if reactions {
            self.sync_call_reaction_faces();
        }
    }

    /// A device picked from the microphone's menu.
    pub fn pick_call_device(&mut self, which: DevicePicker, id: Option<String>) {
        self.m.write().call.ui.popover = None;
        if self.m.read().call.call.is_none() {
            return;
        }
        if which == DevicePicker::Background {
            self.set_background_entry(id);
            return;
        }
        let mut m = self.m.write();
        let m = &mut *m;
        let Some(call) = m.call.call.as_mut() else { return };
        match which {
            DevicePicker::Mic => call.mic = id.clone(),
            DevicePicker::Speaker => call.speaker = id.clone(),
            DevicePicker::Camera | DevicePicker::Background | DevicePicker::Recording => return,
        }
        call.link.set_devices(call.mic.clone(), call.speaker.clone());
        // The next call placed to us is answered on them too.
        (m.call.mic_device, m.call.speaker_device) = (call.mic.clone(), call.speaker.clone());
    }

    /// A background entry picked, on the pre-join screen or in a call:
    /// none, blur, the picture in use, or "Choose a picture…", which opens
    /// the desktop's file picker for one file and takes the picture picked
    /// (the GPUI app's `pick_background_image`). It is kept as a setting
    /// and put on the camera wherever it runs. The camera's menu stays
    /// open. The camera's matting weights, when missing, are fetched
    /// first under their terms (the matting setup dialog,
    /// `backgrounds.rs`).
    pub fn choose_background_entry(&mut self, id: Option<String>, tx: &mut Tx) {
        if id.as_deref() != Some("pick") {
            return self.set_background_entry(id);
        }
        #[cfg(target_arch = "wasm32")]
        if !self.svc.online() {
            return crate::web::Pick::Background.open(self);
        }
        let mut options = FileDialogOptions::new().filter("PNG or JPEG pictures", &["png", "jpg", "jpeg"]);
        options.title = "Choose a background picture".into();
        tx.open_file(options, |s: &mut Teams, result, _| s.on_background_picked(result));
    }

    /// A background entry other than "Choose a picture…" picked.
    pub fn set_background_entry(&mut self, id: Option<String>) {
        if let Some(background) = Background::from_entry(id.as_deref()) {
            self.set_camera_background(background);
        }
    }

    /// The file picker's answer for a background picture: the picture
    /// picked becomes the background (the list names it by its file).
    pub fn on_background_picked(&mut self, result: FileDialogResult) {
        match result {
            Ok(Some(path)) => {
                let kept = if self.svc.live() && teams_core::store::persists() {
                    match super::backgrounds::keep_picture(&path, &super::backgrounds::pictures_dir()) {
                        Ok(kept) => kept,
                        Err(error) => {
                            self.notify_private(format!("The camera background could not be added ({error:#}). Choose a readable PNG or JPEG."),
                                "Could not add the background. Choose a readable PNG or JPEG.");
                            return;
                        }
                    }
                } else {
                    path
                };
                self.set_camera_background(Background::Image(kept));
            }
            Ok(None) => {}
            Err(e) => {
                log::warn!("background: the file picker didn't open: {e}");
                self.notify_private(format!("The file picker didn't open ({e}); the camera's background is as it was."),
                    "The file picker did not open. The camera background is unchanged.");
            }
        }
    }

    /// Keep `background` and put it on the camera wherever it runs: the
    /// pre-join preview, the camera menu's, Settings', the call. A blur or
    /// a picture whose model's packs are missing offers them first (the
    /// matting setup dialog), and goes on once they are in.
    pub fn set_camera_background(&mut self, background: Background) {
        if background != Background::Off
            && let Some(plan) = self.matting_plan()
        {
            self.offer_matting_setup(plan, background);
            return;
        }
        {
            let prefs = &mut self.m.write().prefs;
            if let Background::Image(path) = &prefs.camera_background
                && !prefs.camera_pictures.contains(path)
            {
                prefs.camera_pictures.push(path.clone());
            }
            if let Background::Image(path) = &background
                && !prefs.camera_pictures.contains(path)
            {
                prefs.camera_pictures.push(path.clone());
            }
            prefs.camera_background = background.clone();
        }
        self.prefs_changed();
        if let Some(p) = self.m.write().call.prejoin.as_mut() {
            p.background = background.clone();
            if let Some(preview) = &p.preview {
                preview.set_background(background.clone());
            }
        }
        if let Some(CallPopover::Camera(Some(VideoPanel::Private(Some((preview, _)))))) = &self.m.read().call.ui.popover {
            preview.set_background(background.clone());
        }
        self.settings_camera_background(&background);
        if let Some(link) = self.link() {
            link.set_background(background);
        }
    }

    /// Open the panel `side` beside the stage, or close it when it is the
    /// one open; the chat's count of what arrived clears as it opens.
    pub fn toggle_call_side(&mut self, side: CallSide) {
        if self.m.read().call.ui.side == Some(side) {
            self.m.write().call.ui.side = None;
            if side == CallSide::Chat {
                self.call_chat_closed();
            }
            self.sync_call_pane();
            return;
        }
        if self.m.read().call.ui.side == Some(CallSide::Chat) {
            self.call_chat_closed();
        }
        self.m.write().call.ui.side = Some(side);
        match side {
            CallSide::Chat => {
                if let Some(call) = self.m.write().call.call.as_mut() {
                    call.chat_unseen = 0;
                }
                self.open_call_chat();
            }
            CallSide::Notes => self.load_call_notes(),
            CallSide::People => {}
        }
        self.sync_call_pane();
    }

    /// The conversation a call's chat is: a direct call's 1:1 chat, or the
    /// meeting's thread once the call knows it.
    pub fn call_chat_conv(&self) -> Option<String> {
        let m = self.m.read();
        let call = m.call.call.as_ref()?;
        call.chat_direct.clone().or_else(|| call.link.thread_id())
    }

    /// The side panel's width, dragged or reset at its edge, kept as a
    /// setting is.
    pub fn call_side_drag_ended(&mut self) {
        let width = self.m.read().call.ui.panel_w;
        self.m.write().prefs.call_panel_w = width;
        self.prefs_changed();
    }

    /// The shortcuts while a call runs (Ctrl on Linux, Cmd on macOS, with
    /// Shift): M mutes, O turns the camera, H hangs up; Escape closes the
    /// bar's menu open in this window (no layer or palette over it); and on the
    /// pre-join screen Enter joins. Whether `ev` was one.
    pub fn call_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        #[cfg(feature = "calls")]
        if ev.key == Key::Escape && self.keep_open() && self.ui.layers.top().is_none() && !self.search_open() {
            self.close_keep();
            tx.instant();
            return true;
        }
        if ev.key == Key::Escape && self.m.read().call.ui.popover.is_some() && self.call_drawn_here() && self.ui.layers.top().is_none() && !self.search_open() {
            self.close_call_popover();
            tx.instant();
            return true;
        }
        if self.m.read().call.prejoin.is_some() && self.call_drawn_here() && ev.mods == rune::Mods::default() {
            if ev.key == Key::Escape && self.m.win() == crate::host::Win::Meeting && self.ui.layers.top().is_none() && !self.search_open() {
                self.prejoin_escape();
                tx.instant();
                return true;
            }
            if ev.key == Key::Enter {
                if self.ui.layers.top().is_some() || self.search_open() || self.ui.call_here.pickers.iter().any(|p| p.is_open()) {
                    return false;
                }
                // Holding Enter to select a device must never join the meeting.
                if tx.key_repeat() {
                    return true;
                }
                self.join_from_prejoin();
                tx.instant();
                return true;
            }
        }
        self.shortcut_command(ev).filter(|command| command.in_call_only()).is_some_and(|command| self.run_shortcut(command, None, tx))
    }

    /// The wheel over the shared screen, the pointer at `at` in the stage
    /// at `origin` `size` big (the stage's own points): zoom about it.
    pub fn share_wheel(&mut self, dy: f32, at: (f32, f32), origin: (f32, f32), size: (f32, f32)) {
        self.m.write_here().call.ui.share_view.wheel(dy, at, origin, size);
    }

    pub fn share_pinch(&mut self, delta: f32, at: (f32, f32), origin: (f32, f32), size: (f32, f32)) {
        let zoom = self.m.read().call.ui.share_view.zoom * (1.0 + delta);
        self.m.write_here().call.ui.share_view.set_zoom(zoom, Some(at), origin, size);
    }
}
