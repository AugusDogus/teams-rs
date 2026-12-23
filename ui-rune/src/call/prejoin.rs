//! The pre-join screen, as the GPUI app's `render_prejoin`: a card over
//! the dimmed window with the meeting's name, a preview (our face, or the
//! camera's picture while it is on, ringed while the microphone hears
//! speech, the meter under it), the microphone's and the camera's
//! switches, a row each for the microphone, speaker, camera and the
//! camera's background and recording, each opening its list, and Cancel and Join now.
//! Escape closes the picker first. Enter selects while it is open and joins otherwise.

use std::sync::Arc;

use rune::{Color, Cx, El, Live, TextStyle, col, el, icon, row, text};
use anomaly_rune_ui::{Button, ButtonTone, Picker, PickerStyle, StatusPill, Tone as StatusTone};
use rune_kit::shell::{SplitView, TOOLBAR_HEIGHT, Toolbar};
use rune_kit::{Badge, ControlSize, IconButton, IconButtonVariant, ListRow, Switch};
use teams_model::call::Background;

use crate::call::link::{BackgroundStatus, Device, Devices, JoinTarget, MicLook, Preview, Warmed};
use crate::call::video;
#[cfg(not(target_arch = "wasm32"))]
use crate::call::video::LOCAL_PREVIEW;
use crate::icons;
use crate::RecordTo;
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
    Recording,
}

impl DevicePicker {
    pub(super) const ALL: [Self; 5] = [Self::Mic, Self::Speaker, Self::Camera, Self::Background, Self::Recording];

    fn label(self) -> &'static str {
        match self {
            DevicePicker::Mic => "Microphone",
            DevicePicker::Speaker => "Speaker",
            DevicePicker::Camera => "Camera",
            DevicePicker::Background => "Background",
            DevicePicker::Recording => "Recording",
        }
    }

    fn glyph(self) -> &'static rune::Icon {
        match self {
            DevicePicker::Mic => &icons::MIC,
            DevicePicker::Speaker => &icons::VOLUME_2,
            DevicePicker::Camera => &icons::VIDEO,
            DevicePicker::Background => &icons::IMAGE,
            DevicePicker::Recording => &icons::RECORDINGS,
        }
    }
}

#[derive(Default)]
enum RecordingChoice {
    #[default]
    Default,
    Off,
    Use(RecordTo),
}

/// The pre-join screen's choices and what it shows.
pub struct PreJoin {
    pub target: JoinTarget,
    recording: RecordingChoice,
    pub title: String,
    pub mic_on: bool,
    pub camera_on: bool,
    pub devices: Devices,
    /// `None`: the system's default.
    pub mic_device: Option<String>,
    pub speaker_device: Option<String>,
    pub camera_device: Option<String>,
    pub background: Background,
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
    pub(super) fn recording(&self, prefs: &crate::Prefs) -> Option<RecordTo> {
        let choice = match self.recording {
            RecordingChoice::Default => prefs.recording(),
            RecordingChoice::Off => None,
            RecordingChoice::Use(mode) => Some(mode),
        };
        if matches!(self.target, JoinTarget::Person(_)) {
            choice.and_then(RecordTo::for_direct_call)
        } else {
            choice
        }
    }

    pub fn new(target: JoinTarget, title: String, devices: Devices, background: Background) -> PreJoin {
        PreJoin {
            target,
            recording: RecordingChoice::Default,
            title,
            mic_on: false,
            camera_on: false,
            devices,
            mic_device: None,
            speaker_device: None,
            camera_device: None,
            background,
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

    /// An entry picked in a row's list (`None`: the default, or no
    /// background).
    pub fn prejoin_pick(&mut self, which: DevicePicker, id: Option<String>) {
        {
            let mut m = self.m.write();
            let Some(p) = m.call.prejoin.as_mut() else { return };
            match which {
                DevicePicker::Recording => {
                    p.recording = match id {
                        None => RecordingChoice::Off,
                        Some(id) => match RecordTo::ALL.into_iter().find(|mode| mode.label() == id) {
                            Some(mode) => RecordingChoice::Use(mode),
                            None => return,
                        },
                    };
                }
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
            DevicePicker::Speaker | DevicePicker::Background | DevicePicker::Recording => {}
        }
    }

    /// Escape on the screen: an open list closes, else the screen.
    pub fn prejoin_escape(&mut self) {
        if let Some(open) = self.ui.call_here.pickers.iter_mut().find(|p| p.is_open()) {
            open.close();
        } else if self.m.read().call.prejoin.is_some() {
            self.cancel_prejoin();
        }
    }
}

/// The pre-join screen: in the meeting's own window (`Win::Meeting`), a flat
/// layout on the window's canvas under the shared call `Toolbar` (draggable
/// titlebar, recording badge and working window controls, with no nested modal
/// card or duplicate close button). Over the main window (`Win::Main`), a modal
/// dialog card under the Kit's scrim so chat underneath stays dimmed and
/// blocked. Pickers mount their popups in `floating` so scrolling never clips
/// them.
pub fn view(s: &Teams, pre: &PreJoin, [width, height]: [f32; 2], t: &Look, cx: &Cx<Teams>, floating: &mut Vec<El>) -> El {
    let k = &t.kit;
    let m = s.m.read();
    let me = &m.me;
    let in_meeting_window = s.m.win() == crate::host::Win::Meeting;
    // Keep the fifth picker above the footer at 640 pt with a two-line note.
    // On shorter screens the preview and choices scroll together.
    let preview_height = (height - 532.0).clamp(108.0, 172.0);
    let size = (preview_height - 64.0).min(72.0);
    let face = {
        let picture = s.m.read().media.picture(&Pic::Avatar(me.id.clone()));
        let ring = el().key("prejoin-ring").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).radius(size / 2.0 + 5.0).border(2.0, t.accent).opacity(pre.ring.get()).live_opacity(&pre.ring);
        col().size(size + 10.0, size + 10.0).center().child(crate::avatar::person(&me.name, &me.id, picture.as_ref(), size)).child(ring)
    };
    let camera = s_camera(s, pre, t, preview_height - 64.0);
    let picture = match camera {
        Some(video) => video,
        None => face,
    };
    let meter = row().key("prejoin-meter").role("meter").label("Microphone level").gap(3.0).h(10.0).children(pre.meter.iter().map(|cell| el().size(6.0, 10.0).radius(2.0).fill(t.overlay_strong).live_fill(cell)));
    let preview = col()
        .key("prejoin-preview")
        .mx(16.0)
        .h(preview_height)
        .radius(k.radius.lg)
        .fill(k.c.bg_deep)
        .border(1.0, k.c.border_muted)
        .center()
        .gap(6.0)
        .child(picture)
        .child(t.name(&me.name).font(look::LABEL).color(t.text))
        .child(meter);
    // A switch's row: its glyph (the off one in the danger colour, the
    // state to notice being the one that shows), its label, the kit Switch.
    let switch = |key: &str, label: &str, on: bool, glyphs: (&'static rune::Icon, &'static rune::Icon), enabled: bool, toggle: fn(&mut Teams)| {
        let (glyph, ink) = if on { (glyphs.0, k.c.icon_muted) } else { (glyphs.1, k.c.danger.icon) };
        let control = Switch::new(on).label(label).hide_label().disabled(!enabled).on_toggle(toggle).build(k).key(key);
        ListRow::new(label).leading(icon(glyph, 16.0).color(ink)).trailing(control).build(k)
    };
    let has_camera = !pre.devices.cameras.is_empty();
    let switches = col()
        .w_full()
        .child(switch("prejoin-mic", if pre.mic_on { "Microphone on" } else { "Microphone off" }, pre.mic_on, (&icons::MIC, &icons::MIC_OFF), true, |s: &mut Teams| s.prejoin_toggle_mic()))
        .child(switch("prejoin-camera", if pre.camera_on { "Camera on" } else { "Camera off" }, pre.camera_on, (&icons::VIDEO, &icons::VIDEO_OFF), has_camera, |s: &mut Teams| s.prejoin_toggle_camera()));
    let bg_entries = s.background_entries(t);
    let selects = DevicePicker::ALL.map(|which| device_row(s, pre, which, &bg_entries, [width, height], t, floating));
    let rows = col().px(16.0).pt(8.0).pb(4.0).gap(3.0).child(switches).child(rune_kit::Divider::horizontal().build(k).my(6.0)).children(selects);
    // With no picker or other layer open, Enter joins and Escape cancels.
    // Keep Tab on the switches and pickers so Enter on Cancel can't join.
    let cancel = Button::new("Cancel").tone(ButtonTone::Ghost).on_press(|s: &mut Teams| s.cancel_prejoin()).build(t.paint()).key("prejoin-cancel");
    let join = Button::new("Join now").tone(ButtonTone::Primary).on_press(|s: &mut Teams| s.join_from_prejoin()).build(t.paint()).key("prejoin-join");
    let (cancel, join) = (crate::chrome::keeps_focus(cancel), crate::chrome::keeps_focus(join));
    let rec = pre.recording(&m.prefs);
    let subtitle = match rec {
        None => "Automatic recording is off for this call.",
        Some(RecordTo::Local) => "This call will record locally. Let everyone know.",
        Some(RecordTo::Teams) => "Teams will notify everyone if recording starts. It may continue after you leave.",
        Some(RecordTo::PreferTeams) => "Teams notifies everyone. Tell them in advance about local fallback.",
    };
    let body = col().key("prejoin-body").w_full().shrink().min_h(0.0).scroll(rune::ScrollSpec { stick_bottom: false }).child(preview).child(rows);
    if in_meeting_window {
        let title = t.name(&pre.title).key("prejoin-title").font(TextStyle::new(14.0, 600.0)).color(t.text).truncate().shrink();
        let rec_label = match rec {
            None => "Recording off",
            Some(RecordTo::Local) => "Local recording",
            Some(RecordTo::Teams) => "Teams recording",
            Some(RecordTo::PreferTeams) => "Teams, then local",
        };
        let status = StatusPill::new(rec_label).key("prejoin-recording").tone(StatusTone::Muted).compact(width < 640.0).build(t.paint());
        let mut toolbar = Toolbar::new().leading(title).leading(status.role("status").label(rec_label));
        if let Some(controls) = crate::window_frame::buttons(s, cx, t) {
            toolbar = toolbar.trailing(controls);
        }
        let footer = col()
            .w_full()
            .px(16.0)
            .pt(12.0)
            .pb(4.0)
            .gap(10.0)
            .child(text(subtitle).key("prejoin-subtitle").font(k.ty.ui.lh(18.0)).color(k.c.text_muted).wrap().w_full())
            .child(row().w_full().gap(8.0).justify_end().child(cancel).child(join));
        let content = col()
            .key("prejoin-card")
            .w_full()
            .max_w(520.0)
            .max_h((height - TOOLBAR_HEIGHT - 32.0).max(200.0))
            .child(body)
            .child(footer);
        let backdrop = col()
            .key("prejoin-backdrop")
            .w_full()
            .h_full()
            .fill(t.canvas)
            .padding(16.0)
            .center()
            .child(content);
        return col()
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .child(super::view::shell_box("prejoin-shell", s, cx, t, SplitView::new(backdrop), toolbar));
    }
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
                .child(t.name(&pre.title).key("prejoin-title").font(title_font).color(k.c.text_base).truncate())
                .child(text(subtitle).key("prejoin-subtitle").font(k.ty.ui.lh(20.0)).color(k.c.text_muted).wrap().w_full()),
        )
        .child(crate::chrome::keeps_focus(close.key("close").size(20.0, 20.0).mt(-2.0).mr(-2.0)));
    // In a window too short for it all (the smallest is 480 points
    // tall) the card stops 16 points short of its edges and what is
    // between its head and its buttons scrolls: the title, Close, Cancel
    // and Join now are always there to press.
    let card = crate::chrome::overlay(t, col().key("prejoin-card").role("dialog").label(t.shown(&pre.title).into_owned()).w_full().max_w(520.0).max_h((height - 32.0).max(240.0)).radius(6.0))
        .child(header)
        .child(body)
        .child(footer)
        // A press on the card is its own, not the backdrop's.
        .on_press(|_: &mut Teams| {}).cursor(rune::Cursor::Default)
        .modal(false, |s: &mut Teams| s.prejoin_escape())
        .modal_scope("interaction-scope");
    col()
        .key("prejoin-backdrop")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .fill(t.scrim)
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
fn s_camera(s: &Teams, pre: &PreJoin, t: &Look, height: f32) -> Option<El> {
    #[cfg(target_arch = "wasm32")]
    let surface = s.camera_frame().filter(|_| pre.camera_on)?;
    #[cfg(not(target_arch = "wasm32"))]
    let surface = {
        let board = pre.video.as_ref()?.snapshot();
        let slot = board.slots.get(&LOCAL_PREVIEW)?;
        el().w_full().h_full().native_surface(&slot.surface, rune::SurfaceFit::Fill)
    };
    let ring = el().key("prejoin-ring").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).radius(10.0).border(2.0, t.accent).opacity(pre.ring.get()).live_opacity(&pre.ring);
    let picture = el().key("prejoin-camera-picture").size((height * 16.0 / 9.0).ceil(), height).radius(10.0).clip_rounded(10.0).child(surface);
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
    let badge = Badge::new(words).role(Some("status")).a11y_children(false)
        .colors(Color::BLACK.alpha(0.6), color, None).build(&t.kit).key("background-status");
    Some(at.child(badge))
}

/// Keep backend IDs, including private picture paths, out of the element tree.
fn device_row(s: &Teams, pre: &PreJoin, which: DevicePicker, bg_entries: &[Device], [window_width, height]: [f32; 2], t: &Look, floating: &mut Vec<El>) -> El {
    let k = &t.kit;
    let destinations;
    let (default, list, selected): (String, &[Device], _) = match which {
        DevicePicker::Mic => (super::devices::DEVICE_DEFAULT.into(), &pre.devices.inputs, pre.mic_device.clone()),
        DevicePicker::Speaker => (super::devices::DEVICE_DEFAULT.into(), &pre.devices.outputs, pre.speaker_device.clone()),
        DevicePicker::Camera => (pre.camera_default(), &pre.devices.cameras, pre.camera_device.clone()),
        DevicePicker::Background => ("None".into(), bg_entries, pre.background.entry_id()),
        DevicePicker::Recording => {
            destinations = RecordTo::ALL.into_iter()
                .filter(|mode| *mode == RecordTo::Local || !matches!(pre.target, JoinTarget::Person(_)))
                .map(|mode| Device { id: mode.label().into(), name: mode.label().into() })
                .collect::<Vec<_>>();
            ("Off".into(), destinations.as_slice(), pre.recording(&s.m.read().prefs).map(|mode| mode.label().into()))
        },
    };
    let options = super::devices::device_options(&default, list);
    let ids: Vec<_> = list.iter().map(|device| device.id.clone()).collect();
    let current = match selected {
        None => Some("default"),
        Some(id) => ids.iter().position(|i| *i == id).map(|i| options[i + 1].id.as_str()),
    };
    let mut popups = Vec::new();
    let width = (window_width - 212.0).clamp(112.0, 340.0);
    let key = format!("prejoin-dev-{}", which.label());
    let select = Picker::new(&key, &options, current,
        &s.ui.call_here.pickers[which as usize], move |s: &mut Teams| &mut s.ui.call_here.pickers[which as usize])
        .style(PickerStyle::Field)
        .placeholder("Unknown device")
        .label(which.label())
        .min_width(width).width(width)
        .on_choose(move |s, key, tx| {
            if key == "default" {
                s.prejoin_choose(which, None, tx);
            } else if let Some(id) = key.parse::<usize>().ok().and_then(|i| ids.get(i)) {
                s.prejoin_choose(which, Some(id.clone()), tx);
            }
        })
        .build(t.paint(), &mut popups);
    // Anomaly's floating surface has its own fixed tint and blur. Use the
    // window's glass preference and keep incoming calls outside the modal.
    floating.extend(popups.into_iter().map(|popup| {
        let highlighted = s.ui.call_here.pickers[which as usize].highlighted();
        let target = anomaly_rune_ui::picker::option_key(&key, highlighted);
        let popup = popup.on_mount(move |_: &mut Teams, tx| tx.scroll_into_view(target.clone()))
            .modal_scope("interaction-scope").max_h((height / 2.0 - 24.0).max(80.0));
        if t.glass {
            let glass = t.theme.glass_surface();
            popup.fill(look::color(glass.surface)).backdrop_blur(crate::chrome::glass_blur(&glass))
        } else {
            popup.fill(k.c.layer_01).backdrop_blur(0.0)
        }
    }));
    ListRow::new(which.label())
        .leading(icon(which.glyph(), 15.0).color(k.c.icon_muted))
        .trailing(select)
        .build(k)
}

impl Teams {
    fn prejoin_choose(&mut self, which: DevicePicker, id: Option<String>, tx: &mut rune::Tx) {
        if self.m.read().call.prejoin.is_none() {
            return;
        }
        match which {
            DevicePicker::Background => self.choose_background_entry(id, tx),
            _ => self.prejoin_pick(which, id),
        }
    }
    /// The pre-join select's choices include each picture kept in the gallery.
    fn background_entries(&self, t: &Look) -> Vec<Device> {
        let mut entries = vec![Device { id: "blur".into(), name: "Blur".into() }];
        for (index, path) in self.background_pictures().into_iter().enumerate() {
            let picture = Background::Image(path);
            if let Some(id) = picture.entry_id() {
                entries.push(Device { id, name: super::backgrounds::picture_label(&picture, index, t) });
            }
        }
        entries.push(Device { id: "pick".into(), name: "Choose a picture…".into() });
        entries
    }
}
