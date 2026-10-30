//! The pre-join screen, as the GPUI app's `render_prejoin`: a card over
//! the dimmed window with the meeting's name, a preview (our face, or the
//! camera's picture while it is on, ringed while the microphone hears
//! speech, the meter under it), the microphone's and the camera's
//! switches, a row each for the microphone, speaker, camera and the
//! camera's background, each opening its list, and Cancel and Join now.
//! Escape closes an open list, else the screen; Enter joins.

use std::sync::Arc;

use rune::{Color, Cursor, El, Live, SurfaceFit, TextStyle, col, el, icon, row, text};
use teams_model::call::Background;

use crate::call::link::{BackgroundStatus, Device, Devices, JoinTarget, MicLook, Preview, Warmed};
use crate::call::video::{self, LOCAL_PREVIEW};
use crate::icons;
use crate::look::{self, Look};
use crate::media::Pic;
use crate::state::Teams;

/// How many cells the meter has.
pub const METER_CELLS: usize = 24;

const TITLE: TextStyle = TextStyle::new(17.0, 600.0).lh(24.0);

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
            meter: (0..METER_CELLS).map(|_| Live::new(Color::TRANSPARENT)).collect(),
            ring: Live::new(0.0),
            warmed: None,
        }
    }

    /// The meter and the ring for what the microphone hears now: cells lit
    /// by the level, in the accent while it hears speech.
    pub fn tick(&mut self) {
        let t = Look::current();
        let (level, speaking) = self.mic_preview.as_ref().map(|p| (p.level(), p.speaking())).unwrap_or((0.0, false));
        let lit = ((level * METER_CELLS as f32).round() as usize).min(METER_CELLS);
        for (i, cell) in self.meter.iter().enumerate() {
            let on = self.mic_on && i < lit;
            cell.set(if !on { t.overlay_strong } else if speaking { t.accent } else { t.tertiary });
        }
        self.ring.set(if speaking && self.mic_on { 1.0 } else { 0.0 });
        if let Some(feed) = self.video.as_mut() {
            feed.step();
        }
    }

    /// What a device row says is chosen: the default's label, or the
    /// device's name (one no longer listed, as unknown).
    fn chosen(list: &[Device], id: Option<&str>, default: &str) -> String {
        match id {
            Some(id) => list.iter().find(|d| d.id == id).map(|d| d.name.clone()).unwrap_or_else(|| "Unknown device".to_owned()),
            None => default.to_owned(),
        }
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

/// The screen over the window.
pub fn view(s: &Teams, pre: &PreJoin, t: &Look) -> El {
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
        .mx(20.0)
        .h(200.0)
        .radius(12.0)
        .fill(t.canvas)
        .border(1.0, t.border)
        .center()
        .gap(10.0)
        .child(picture)
        .child(t.name(&me.name).font(look::LABEL).color(t.text))
        .child(meter);
    let switch = |key: &str, on: bool, on_glyph: &'static rune::Icon, off_glyph: &'static rune::Icon, on_label: &str, off_label: &str, enabled: bool| {
        // Off draws in the danger colour, on stays plain (what Meet and
        // Zoom do: the state to notice is the one that shows).
        let (bg, fg) = if on { (t.overlay_strong, t.text) } else { (t.danger, Color::WHITE) };
        let disc = col().size(44.0, 44.0).radius(22.0).fill(bg).center().child(icon(if on { on_glyph } else { off_glyph }, 20.0).color(fg));
        // Under the pointer it fades to 0.85, over the card.
        let disc = if enabled { disc.hover(look::faded(t.raised, 0.85)) } else { disc };
        let b = col().key(key).items_center().gap(6.0).child(disc).child(text(if on { on_label } else { off_label }).font(look::META).color(t.secondary));
        if enabled { b.cursor(Cursor::Pointer) } else { b.opacity(0.4) }
    };
    let has_camera = !pre.devices.cameras.is_empty();
    let switches = row()
        .w_full()
        .justify_center()
        .gap(16.0)
        .pb(8.0)
        .child(switch("prejoin-mic", pre.mic_on, &icons::MIC, &icons::MIC_OFF, "Mic on", "Mic off", true).on_press(|s: &mut Teams| s.prejoin_toggle_mic()))
        .child(switch("prejoin-camera", pre.camera_on, &icons::VIDEO, &icons::VIDEO_OFF, "Camera on", "Camera off", has_camera).on_press(|s: &mut Teams| s.prejoin_toggle_camera()));
    let bg_entries = background_entries(&s.camera_background());
    let rows = col()
        .px(20.0)
        .pt(14.0)
        .pb(6.0)
        .gap(6.0)
        .child(switches)
        .child(device_row(pre, DevicePicker::Mic, PreJoin::chosen(&pre.devices.inputs, pre.mic_device.as_deref(), "System default"), t))
        .child(device_row(pre, DevicePicker::Speaker, PreJoin::chosen(&pre.devices.outputs, pre.speaker_device.as_deref(), "System default"), t))
        .child(device_row(pre, DevicePicker::Camera, PreJoin::chosen(&pre.devices.cameras, pre.camera_device.as_deref(), &pre.camera_default()), t))
        .child(device_row(pre, DevicePicker::Background, pre.background.label(), t));
    let footer = row()
        .w_full()
        .px(20.0)
        .py(14.0)
        .gap(10.0)
        .justify_end()
        .child(
            row().key("prejoin-cancel").px(14.0).h(34.0).items_center().radius(8.0).hover(t.overlay).cursor(Cursor::Pointer).child(text("Cancel").font(look::LABEL).color(t.secondary)).on_press(|s: &mut Teams| s.cancel_prejoin()),
        )
        .child(
            row()
                .key("prejoin-join")
                .px(18.0)
                .h(34.0)
                .items_center()
                .radius(8.0)
                .fill(t.accent)
                .hover(look::faded(t.raised, 0.9))
                .cursor(Cursor::Pointer)
                .child(text("Join now").font(look::LABEL_STRONG).color(Color::WHITE))
                .on_press(|s: &mut Teams| s.join_from_prejoin()),
        );
    let header = col()
        .px(20.0)
        .pt(18.0)
        .pb(12.0)
        .gap(2.0)
        .child(t.name(&pre.title).key("prejoin-title").font(TITLE).color(t.text).truncate())
        .child(text("Choose your audio and video settings before joining").font(look::SMALL).color(t.tertiary));
    let card = col()
        .key("prejoin-card")
        .w(520.0)
        .fill(t.raised)
        .radius(14.0)
        .border(1.0, t.border_strong)
        .clip_rounded(14.0)
        .child(header)
        .child(preview)
        .child(rows)
        .child(el().w_full().h(1.0).fill(t.border))
        .child(footer)
        // A press on the card closes an open list (that's for presses
        // elsewhere in it), and goes no further.
        .on_press(|s: &mut Teams| {
            if let Some(p) = s.m.write().call.prejoin.as_mut() {
                p.picker = None;
            }
        });
    let list = pre.picker.map(|which| picker_list(pre, which, &bg_entries, t));
    // Over the main window, a dim scrim; in the meeting's own window, the
    // app's canvas (the GPUI app's). A press on it closes a list, else the
    // screen. Escape is the modal's.
    let ground = if s.m.win() == crate::host::Win::Meeting { t.canvas } else { Color::BLACK.alpha(0.55) };
    col()
        .key("prejoin-backdrop")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .fill(ground)
        .center()
        .modal(false, |s: &mut Teams| s.prejoin_escape())
        .on_press(|s: &mut Teams| s.prejoin_escape())
        .child(card)
        .children(list)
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
        BackgroundStatus::Loading => ("Setting up the background…", t.text),
        BackgroundStatus::Failed => ("Background unavailable", t.danger),
        BackgroundStatus::Off | BackgroundStatus::Ready => return None,
    };
    let at = if top { row().pin(Some(8.0), Some(8.0), None, None) } else { row().pin(Some(8.0), None, None, Some(8.0)) };
    Some(at.px(8.0).py(3.0).radius(6.0).fill(t.overlay_strong).child(text(words).key("background-status").font(look::META).color(color)))
}

/// A device row: its icon, label and choice, and a chevron; it opens its
/// list.
fn device_row(pre: &PreJoin, which: DevicePicker, current: String, t: &Look) -> El {
    let open = pre.picker == Some(which);
    row()
        .key(format!("prejoin-dev-{}", which.label()))
        .h(36.0)
        .px(12.0)
        .gap(10.0)
        .items_center()
        .radius(8.0)
        .hover(t.overlay)
        .fill(if open { t.overlay } else { Color::TRANSPARENT })
        .cursor(Cursor::Pointer)
        .child(icon(which.glyph(), 15.0).color(t.secondary))
        .child(text(which.label()).font(look::SMALL).color(t.tertiary).w(78.0))
        .child(text(current).font(look::LABEL).color(t.text).truncate().grow(1.0).min_w(0.0))
        .child(icon(&icons::CHEVRON_DOWN, 14.0).color(t.tertiary))
        .on_press(move |s: &mut Teams| s.prejoin_toggle_picker(which))
}

/// The background picker's entries (the GPUI app's
/// `background_entries`): blur, the picture in use, and a way to choose
/// another.
pub fn background_entries(current: &Background) -> Vec<Device> {
    let mut entries = vec![Device { id: "blur".into(), name: "Blur".into() }];
    if let Background::Image(path) = current {
        entries.push(Device { id: format!("image:{}", path.display()), name: current.label() });
    }
    entries.push(Device { id: "pick".into(), name: "Choose a picture…".into() });
    entries
}

/// A row's list, under its row.
fn picker_list(pre: &PreJoin, which: DevicePicker, bg_entries: &[Device], t: &Look) -> El {
    let (default, list, selected): (String, &[Device], Option<String>) = match which {
        DevicePicker::Mic => ("System default".into(), &pre.devices.inputs, pre.mic_device.clone()),
        DevicePicker::Speaker => ("System default".into(), &pre.devices.outputs, pre.speaker_device.clone()),
        DevicePicker::Camera => (pre.camera_default(), &pre.devices.cameras, pre.camera_device.clone()),
        DevicePicker::Background => ("None".into(), bg_entries, pre.background.entry_id()),
    };
    let mut entries: Vec<(Option<String>, String)> = vec![(None, default)];
    entries.extend(list.iter().map(|d| (Some(d.id.clone()), d.name.clone())));
    let rows = entries.into_iter().map(|(id, name)| {
        let chosen = id == selected;
        let key = format!("prejoin-opt-{}-{}", which.label(), id.clone().unwrap_or_default());
        row()
            .key(key)
            .h(32.0)
            .px(10.0)
            .gap(8.0)
            .items_center()
            .radius(6.0)
            .hover(t.overlay)
            .cursor(Cursor::Pointer)
            .child(col().w(14.0).children(chosen.then(|| icon(&icons::CHECK, 14.0).color(t.accent))))
            .child(text(name).font(look::LABEL).color(t.text).truncate().grow(1.0).min_w(0.0))
            .on_press_tx(move |s: &mut Teams, tx: &mut rune::Tx| match which {
                // "Choose a picture…" asks the desktop's file picker.
                DevicePicker::Background => {
                    if let Some(p) = s.m.write().call.prejoin.as_mut() {
                        p.picker = None;
                    }
                    s.choose_background_entry(id.clone(), tx);
                }
                _ => s.prejoin_pick(which, id.clone()),
            })
    });
    let anchor = format!("prejoin-dev-{}", which.label());
    t.kit.elevate(col(), &t.kit.elevation.floating)
        .key(format!("prejoin-list-{}", which.label()))
        .w(480.0)
        .max_h(240.0)
        .padding(6.0)
        .gap(1.0)
        .radius(10.0)
        .fill(t.raised)
        .border(1.0, t.border_strong)
        .scroll(rune::ScrollSpec { stick_bottom: false })
        .children(rows)
        .on_press(|_: &mut Teams| {})
        .anchored_fit(anchor, rune::Side::Bottom, rune::Align::Start, 4.0)
}
