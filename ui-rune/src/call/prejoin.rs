//! The pre-join screen, as the GPUI app's `render_prejoin`: a card over
//! the dimmed window with the meeting's name, a preview (our face, or the
//! camera's picture while it is on, ringed while the microphone hears
//! speech, the meter under it), the microphone's and the camera's
//! switches, a row each for the microphone, speaker, camera and the
//! camera's background, each opening its list, and Cancel and Join now.
//! Escape closes an open list, else the screen; Enter joins.

use std::sync::Arc;

use rune::{Color, El, Live, SurfaceFit, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Select, SelectAppearance, Switch};
use teams_model::call::Background;

use crate::call::link::{BackgroundStatus, Device, Devices, JoinTarget, MicLook, Preview, Warmed};
use crate::call::video::{self, LOCAL_PREVIEW};
use crate::icons;
use crate::look::{self, Look};
use crate::media::Pic;
use crate::state::Teams;

/// How many cells the meter has.
pub const METER_CELLS: usize = 24;

/// Which of the screen's lists is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DevicePicker {
    Mic,
    Speaker,
    Camera,
    Background,
}

impl DevicePicker {
    fn label(self) -> &'static str {
        match self {
            DevicePicker::Mic => "Microphone",
            DevicePicker::Speaker => "Speaker",
            DevicePicker::Camera => "Camera",
            DevicePicker::Background => "Background",
        }
    }

    fn glyph(self) -> &'static rune::Icon {
        match self {
            DevicePicker::Mic => &icons::MIC,
            DevicePicker::Speaker => &icons::VOLUME_2,
            DevicePicker::Camera => &icons::VIDEO,
            DevicePicker::Background => &icons::IMAGE,
        }
    }
}

/// The pre-join screen's choices and what it shows.
pub struct PreJoin {
    pub target: JoinTarget,
    pub title: String,
    pub mic_on: bool,
    pub camera_on: bool,
    pub devices: Devices,
    /// `None`: the system's default.
    pub mic_device: Option<String>,
    pub speaker_device: Option<String>,
    pub camera_device: Option<String>,
    pub background: Background,
    pub picker: Option<DevicePicker>,
    /// The microphone's and the camera's looks before joining, each
    /// started apart.
    pub mic_preview: Option<Arc<dyn MicLook>>,
    pub preview: Option<Arc<dyn Preview>>,
    /// The camera's picture, pumped into its surface.
    pub video: Option<video::Feed>,
    /// The meter's cells' colours, and whether the face's ring is lit.
    pub meter: Vec<Live<Color>>,
    pub ring: Live<f32>,
    /// The background's model, started as the screen opened with a
    /// background chosen and kept while it is up (the GPUI app's
    /// `pre.matting`).
    pub warmed: Option<Warmed>,
}

impl PreJoin {
    pub fn new(target: JoinTarget, title: String, devices: Devices, background: Background) -> PreJoin {
        PreJoin {
            target,
            title,
            mic_on: false,
            camera_on: false,
            devices,
            mic_device: None,
            speaker_device: None,
            camera_device: None,
            background,
            picker: None,
            mic_preview: None,
            preview: None,
            video: None,
            // (Dim cells from the first frame, before the first tick.)
            meter: (0..METER_CELLS).map(|_| Live::new(Look::current().overlay_strong)).collect(),
            ring: Live::new(0.0),
            warmed: None,
        }
    }

    /// The meter and the ring for what the microphone hears now: cells lit
    /// by the level, in the accent while it hears speech. Whether the
    /// view runs again: the camera's first picture came, or its size
    /// changed.
    pub fn tick(&mut self) -> bool {
        let t = Look::current();
        let (level, speaking) = self.mic_preview.as_ref().map(|p| (p.level(), p.speaking())).unwrap_or((0.0, false));
        let lit = ((level * METER_CELLS as f32).round() as usize).min(METER_CELLS);
        for (i, cell) in self.meter.iter().enumerate() {
            let on = self.mic_on && i < lit;
            cell.set(if !on { t.overlay_strong } else if speaking { t.accent } else { t.tertiary });
        }
        self.ring.set(if speaking && self.mic_on { 1.0 } else { 0.0 });
        self.video.as_mut().is_some_and(|feed| feed.step())
    }

    /// The camera's default entry: the first camera's name, or that there
    /// is none.
    fn camera_default(&self) -> String {
        match self.devices.cameras.first() {
            Some(c) => format!("Default ({})", c.name),
            None => "No camera found".to_owned(),
        }
    }
}

impl Teams {
    /// Start the microphone's preview again for the screen's choices (its
    /// switch or its device changed), while it is on: the camera's is left
    /// as it is (the GPUI app's `restart_preview`).
    pub fn restart_preview(&mut self) {
        let mut g = self.m.write();
        let m = &mut *g;
        let Some(pre) = m.call.prejoin.as_mut() else { return };
        // The old one stops before the device is opened again.
        pre.mic_preview = None;
        let Some(dialer) = m.call.dialer.as_ref() else { return };
        pre.mic_preview = pre.mic_on.then(|| dialer.mic_preview(pre.mic_device.clone())).flatten();
    }

    /// Start the camera's preview again (its switch or its device
    /// changed), while it is on, its picture pumped into its surface: the
    /// microphone's is left as it is (the GPUI app's
    /// `restart_camera_preview`).
    pub fn restart_camera_preview(&mut self) {
        let mut g = self.m.write();
        let m = &mut *g;
        let Some(pre) = m.call.prejoin.as_mut() else { return };
        // The pump holds the preview too: both go before the device is
        // opened again.
        pre.video = None;
        pre.preview = None;
        let Some(dialer) = m.call.dialer.as_ref() else { return };
        if !pre.camera_on {
            return;
        }
        pre.preview = dialer.camera_preview(pre.camera_device.clone(), pre.background.clone());
        if let Some(preview) = &pre.preview {
            let feed: Arc<dyn video::FrameFeed> = preview.clone();
            pre.video = Some(video::Feed::start(feed, m.call.wake.clone()));
        }
    }

    /// The microphone's switch.
    pub fn prejoin_toggle_mic(&mut self) {
        if let Some(p) = self.m.write().call.prejoin.as_mut() {
            p.mic_on = !p.mic_on;
        }
        self.restart_preview();
    }

    /// The camera's switch (when there is a camera).
    pub fn prejoin_toggle_camera(&mut self) {
        {
            let mut m = self.m.write();
            let Some(p) = m.call.prejoin.as_mut() else { return };
            if p.devices.cameras.is_empty() {
                return;
            }
            p.camera_on = !p.camera_on;
        }
        self.restart_camera_preview();
    }

    /// A row's list opened, or closed when it was open.
    pub fn prejoin_toggle_picker(&mut self, which: DevicePicker) {
        if let Some(p) = self.m.write().call.prejoin.as_mut() {
            p.picker = if p.picker == Some(which) { None } else { Some(which) };
        }
    }

    /// An entry picked in a row's list (`None`: the default, or no
    /// background).
    pub fn prejoin_pick(&mut self, which: DevicePicker, id: Option<String>) {
        {
            let mut m = self.m.write();
            let Some(p) = m.call.prejoin.as_mut() else { return };
            p.picker = None;
            match which {
                DevicePicker::Mic => p.mic_device = id,
                DevicePicker::Speaker => {
                    p.speaker_device = id;
                    return;
                }
                DevicePicker::Camera => p.camera_device = id,
                DevicePicker::Background => {
                    drop(m);
                    self.set_background_entry(id);
                    return;
                }
            }
        }
        // Each preview starts again for its own device alone.
        match which {
            DevicePicker::Mic => self.restart_preview(),
            DevicePicker::Camera => self.restart_camera_preview(),
            DevicePicker::Speaker | DevicePicker::Background => {}
        }
    }

    /// Escape on the screen: an open list closes, else the screen.
    pub fn prejoin_escape(&mut self) {
        let picker_open = {
            let mut m = self.m.write();
            match m.call.prejoin.as_mut() {
                Some(p) if p.picker.is_some() => {
                    p.picker = None;
                    true
                }
                _ => false,
            }
        };
        if !picker_open && self.m.read().call.prejoin.is_some() {
            self.cancel_prejoin();
        }
    }
}

/// The screen: a dialog on the Kit's overlay surface (as `chrome::Dialog`
/// draws one: its title, the line under it and a Close button in its
/// header) with the preview, the microphone's and the camera's kit
/// Switches, a kit Select for each device and the background, and Cancel
/// and Join now as kit Buttons. Over the main window it sits under the
/// Kit's scrim; in the meeting's own window, which shows nothing else, on
/// the window's canvas (the GPUI app's), which `chrome::Dialog` can't
/// give it. Escape closes an open list (the Select's own), else the
/// screen; a press beside the card does too. The Selects' lists go into
/// `floating`.
pub fn view(s: &Teams, pre: &PreJoin, height: f32, t: &Look, floating: &mut Vec<El>) -> El {
    let k = &t.kit;
    let m = s.m.read();
    let me = &m.me;
    let face = {
        let picture = s.m.read().media.picture(&Pic::Avatar(me.id.clone()));
        let ring = el().pin(Some(-5.0), Some(-5.0), Some(-5.0), Some(-5.0)).radius(41.0).border(2.0, t.accent).live_opacity(&pre.ring);
        el().size(72.0, 72.0).child(crate::avatar::person(&me.name, &me.id, picture.as_ref(), 72.0)).child(ring)
    };
    let camera = s_camera(s, pre, t);
    let picture = match camera {
        Some(video) => video,
        None => col().py(3.0).child(face),
    };
    let meter = row().key("prejoin-meter").gap(3.0).h(10.0).children(pre.meter.iter().map(|cell| el().size(6.0, 10.0).radius(2.0).fill(t.overlay_strong).live_fill(cell)));
    let preview = col()
        .key("prejoin-preview")
        .mx(16.0)
        .h(200.0)
        .radius(k.radius.lg)
        .fill(k.c.bg_deep)
        .border(1.0, k.c.border_muted)
        .center()
        .gap(10.0)
        .child(picture)
        .child(t.name(&me.name).font(look::LABEL).color(t.text))
        .child(meter);
    // A switch's row: its glyph (the off one in the danger colour, the
    // state to notice being the one that shows), its label, the kit Switch.
    let switch = |key: &str, label: &str, on: bool, glyphs: (&'static rune::Icon, &'static rune::Icon), enabled: bool, toggle: fn(&mut Teams)| {
        let (glyph, ink) = if on { (glyphs.0, k.c.icon_muted) } else { (glyphs.1, k.c.danger.icon) };
        let control = Switch::new(on).label(label).hide_label().disabled(!enabled).on_toggle(toggle).build(k).key(key);
        row().h(36.0).gap(10.0).items_center().child(icon(glyph, 16.0).color(ink)).child(text(label.to_owned()).font(look::LABEL).color(t.text).grow(1.0)).child(control)
    };
    let has_camera = !pre.devices.cameras.is_empty();
    let switches = col()
        .w_full()
        .child(switch("prejoin-mic", if pre.mic_on { "Microphone on" } else { "Microphone off" }, pre.mic_on, (&icons::MIC, &icons::MIC_OFF), true, |s: &mut Teams| s.prejoin_toggle_mic()))
        .child(switch("prejoin-camera", if pre.camera_on { "Camera on" } else { "Camera off" }, pre.camera_on, (&icons::VIDEO, &icons::VIDEO_OFF), has_camera, |s: &mut Teams| s.prejoin_toggle_camera()));
    let bg_entries = s.background_entries();
    let selects = [DevicePicker::Mic, DevicePicker::Speaker, DevicePicker::Camera, DevicePicker::Background].map(|which| device_row(pre, which, &bg_entries, t, floating));
    let rows = col().px(16.0).pt(12.0).pb(4.0).gap(4.0).child(switches).child(el().w_full().h(1.0).my(6.0).fill(k.c.border_muted)).children(selects);
    // Its buttons are kept from the keyboard, so Tab walks only the
    // switches and selects: Enter joins from anywhere on the screen
    // (`call_key`) and Escape cancels, and a Cancel or Close that took the
    // keyboard would turn Enter on it into a join.
    let cancel = Button::new("Cancel").variant(ButtonVariant::Ghost).control_size(ControlSize::Large).on_press(|s: &mut Teams| s.cancel_prejoin()).build(k).key("prejoin-cancel");
    let join = Button::new("Join now").variant(ButtonVariant::Submit).control_size(ControlSize::Large).on_press(|s: &mut Teams| s.join_from_prejoin()).build(k).key("prejoin-join");
    let (cancel, join) = (crate::chrome::keeps_focus(cancel), crate::chrome::keeps_focus(join));
    let footer = row().w_full().px(16.0).pt(12.0).pb(16.0).gap(8.0).justify_end().child(cancel).child(join);
    // The header as `chrome::Dialog` draws its: the title (a direct
    // call's is a name, scrambled in streamer mode as kit text is), the
    // line under it, Close.
    let title_font = rune::TextStyle { size: 15.0, tracking: -0.13, ..k.ty.ui_medium }.lh(20.0);
    let close = IconButton::new(k.glyph.close).variant(IconButtonVariant::Ghost).control_size(ControlSize::Regular).label("Close").help("Close").on_press(|s: &mut Teams| s.cancel_prejoin()).build(k);
    let header = row()
        .key("header")
        .w_full()
        .padding(16.0)
        .items_start()
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(4.0)
                .child(text(t.shown(&pre.title).into_owned()).key("prejoin-title").font(title_font).color(k.c.text_base).truncate())
                .child(text("Choose your audio and video settings before joining").font(k.ty.ui.lh(20.0)).color(k.c.text_muted).wrap().w_full()),
        )
        .child(crate::chrome::keeps_focus(close.key("close").size(20.0, 20.0).mt(-2.0).mr(-2.0)));
    // In a window too short for it all (the smallest is 480 points
    // tall) the card stops 16 points short of its edges and what is
    // between its head and its buttons scrolls: the title, Close, Cancel
    // and Join now are always there to press.
    let body = col().key("prejoin-body").w_full().shrink().min_h(0.0).scroll(rune::ScrollSpec { stick_bottom: false }).child(preview).child(rows);
    let card = crate::chrome::overlay(t, col().key("prejoin-card").role("dialog").label(t.shown(&pre.title).into_owned()).w(520.0).max_w(520.0).max_h((height - 32.0).max(240.0)).radius(6.0))
        .child(header)
        .child(body)
        .child(footer)
        // A press on the card is its own, not the backdrop's.
        .on_press(|_: &mut Teams| {}).cursor(rune::Cursor::Default)
        .modal(false, |s: &mut Teams| s.prejoin_escape())
        .modal_scope("interaction-scope");
    // Over the main window, the Kit's scrim; in the meeting's own window,
    // the app's canvas (the GPUI app's). A press on it closes the screen.
    let ground = if s.m.win() == crate::host::Win::Meeting { t.canvas } else { t.scrim };
    col()
        .key("prejoin-backdrop")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .fill(ground)
        .padding(16.0)
        .center()
        .transition(rune::Transition::opacity())
        .motion(k.motion.overlay)
        .on_press(|s: &mut Teams| s.prejoin_escape())
        .cursor(rune::Cursor::Default)
        .child(card)
}

/// The camera's picture while it is on, ringed while the microphone hears
/// speech; `None` with the camera off or no frame yet.
fn s_camera(s: &Teams, pre: &PreJoin, t: &Look) -> Option<El> {
    let board = pre.video.as_ref()?.snapshot();
    let slot = board.slots.get(&LOCAL_PREVIEW)?;
    let ring = el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).radius(10.0).border(2.0, t.accent).live_opacity(&pre.ring);
    let picture = el().key("prejoin-camera-picture").size(232.0, 130.0).radius(10.0).clip_rounded(10.0).child(el().w_full().h_full().native_surface(&slot.surface, SurfaceFit::Fill));
    Some(picture.children(background_pill(s, &pre.background, false, t)).child(ring))
}

/// A word over the camera's picture while the background's model loads
/// (the room alone goes out until it is ready), or once it has failed
/// (the GPUI app's `background_status_pill`), at its foot's left, or its
/// top's (`top`: over a tile, whose name is at the foot).
pub fn background_pill(s: &Teams, background: &Background, top: bool, t: &Look) -> Option<El> {
    if *background == Background::Off {
        return None;
    }
    let (words, color) = match s.m.read().call.background_status {
        BackgroundStatus::Loading => ("Setting up the background…", t.kit.c.white),
        BackgroundStatus::Failed => ("Background unavailable", t.kit.c.danger.icon),
        BackgroundStatus::Off | BackgroundStatus::Ready => return None,
    };
    let at = if top { row().pin(Some(8.0), Some(8.0), None, None) } else { row().pin(Some(8.0), None, None, Some(8.0)) };
    // Over a picture, whatever the theme: on a dark wash.
    Some(at.px(8.0).py(3.0).radius(t.kit.radius.sm).fill(Color::BLACK.alpha(0.6)).child(text(words).key("background-status").font(look::META).color(color)))
}

/// A device's (or the background's) row: its icon and label, and a kit
/// Select of its choices keyed `prejoin-dev-LABEL` (its trigger
/// `prejoin-dev-LABEL-trigger`), open while it is the screen's picker.
/// rune-kit's Select chooses by label (G19): a name two devices share is
/// told apart by a " (2)" after the second.
fn device_row(pre: &PreJoin, which: DevicePicker, bg_entries: &[Device], t: &Look, floating: &mut Vec<El>) -> El {
    let k = &t.kit;
    let choices = picker_choices(pre, which, bg_entries);
    let names: Vec<&str> = choices.iter().map(|(_, n)| n.as_str()).collect();
    let selected = match which {
        DevicePicker::Mic => pre.mic_device.clone(),
        DevicePicker::Speaker => pre.speaker_device.clone(),
        DevicePicker::Camera => pre.camera_device.clone(),
        DevicePicker::Background => pre.background.entry_id(),
    };
    // A device chosen and no longer listed, as unknown.
    let current = choices.iter().find(|(id, _)| *id == selected).map(|(_, n)| n.clone()).unwrap_or_else(|| "Unknown device".to_owned());
    let select = Select::new(format!("prejoin-dev-{}", which.label()), &names)
        .current(Some(&current))
        .appearance(SelectAppearance::Field)
        .width(340.0)
        .open(pre.picker == Some(which))
        .on_toggle(move |s: &mut Teams| s.prejoin_toggle_picker(which))
        .on_close(|s: &mut Teams| {
            if let Some(p) = s.m.write().call.prejoin.as_mut() {
                p.picker = None;
            }
        })
        .on_choose(move |s: &mut Teams, name: &str, tx: &mut rune::Tx| s.prejoin_choose(which, name, tx))
        .build(k, floating);
    row()
        .h(36.0)
        .gap(10.0)
        .items_center()
        .child(icon(which.glyph(), 15.0).color(k.c.icon_muted))
        .child(text(which.label()).font(look::LABEL).color(t.secondary).grow(1.0))
        .child(select)
}

/// A picker's choices, (id, name), the default first (`None`), names a
/// second device shares told apart.
fn picker_choices(pre: &PreJoin, which: DevicePicker, bg_entries: &[Device]) -> Vec<(Option<String>, String)> {
    let (default, list): (String, &[Device]) = match which {
        DevicePicker::Mic => ("System default".into(), &pre.devices.inputs),
        DevicePicker::Speaker => ("System default".into(), &pre.devices.outputs),
        DevicePicker::Camera => (pre.camera_default(), &pre.devices.cameras),
        DevicePicker::Background => ("None".into(), bg_entries),
    };
    told_apart(default, list)
}

/// A kit Select's choices, (id, name): `default` first (`None`), then
/// `list`'s, a name already in the list told apart as "Name (2)", so each
/// label, which the Select chooses by (G19), names one entry.
pub fn told_apart(default: String, list: &[Device]) -> Vec<(Option<String>, String)> {
    let mut out: Vec<(Option<String>, String)> = vec![(None, default)];
    for d in list {
        let mut name = d.name.clone();
        let mut n = 2;
        while out.iter().any(|(_, o)| *o == name) {
            name = format!("{} ({n})", d.name);
            n += 1;
        }
        out.push((Some(d.id.clone()), name));
    }
    out
}

impl Teams {
    /// `name` chosen from the pre-join screen's `which` list: its id by
    /// the list's names (the default's none); "Choose a picture…" asks the
    /// desktop's file picker.
    pub fn prejoin_choose(&mut self, which: DevicePicker, name: &str, tx: &mut rune::Tx) {
        let id = {
            let m = self.m.read();
            let Some(pre) = m.call.prejoin.as_ref() else { return };
            let entries = self.background_entries();
            let found = picker_choices(pre, which, &entries).into_iter().find(|(_, n)| n == name);
            match found {
                Some((id, _)) => id,
                None => return,
            }
        };
        match which {
            DevicePicker::Background => {
                if let Some(p) = self.m.write().call.prejoin.as_mut() {
                    p.picker = None;
                }
                self.choose_background_entry(id, tx);
            }
            _ => self.prejoin_pick(which, id),
        }
    }
    /// The pre-join select's choices include each picture kept in the gallery.
    fn background_entries(&self) -> Vec<Device> {
        let mut entries = vec![Device { id: "blur".into(), name: "Blur".into() }];
        for path in self.background_pictures() {
            let picture = Background::Image(path);
            if let Some(id) = picture.entry_id() {
                entries.push(Device { id, name: picture.label() });
            }
        }
        entries.push(Device { id: "pick".into(), name: "Choose a picture…".into() });
        entries
    }
}
