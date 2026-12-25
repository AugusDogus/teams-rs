//! Calls, as the GPUI app's (`src/ui/app/calls.rs`, `call_chat.rs`,
//! `call_notes.rs`, the call parts of `app.rs` and `sync.rs`): a meeting's
//! link or a person's Call opens the pre-join screen (devices, the
//! microphone's meter, the camera's preview and its background), Join now
//! joins, and the call's surface covers the window it is drawn in (the
//! meeting's own, or the main window: `window.rs`):
//! a header with its title and clock, the stage (a grid of tiles, or a
//! shared screen with the tiles in a strip under it), the control bar
//! (mute, camera, share, react, leave, each with its menu) and the side
//! panel beside the stage (the meeting's chat, its people, its notes),
//! whose edge drags (`SidePanel::CallSide`). A call placed to us rings in
//! a card at the top of the main window until answered, declined or given
//! up.
//!
//! Everything that joins, rings back, accepts or starts media goes only
//! in the live copy, through teams-call (`live.rs`, the `calls` feature):
//! an observer, an offline window and a live copy built without the
//! feature show a meeting's Join and a person's Call, and the notice says
//! why nothing was joined. Tests and scenes stand a [`link::FakeDialer`]
//! in, which connects to nothing.
//!
//! While a call, pre-join screen or ring is up, check for changes every
//! 50 ms, sharing a nearby video frame when possible. Changes to the
//! state or roster redraw the surface. Speaker rings and the pre-join
//! meter use Rune `Live` values without running the view again.
//! Video goes to one surface per source
//! (`video.rs`). The clock is a `LiveText` set each second.

#[cfg(feature = "calls")]
pub(crate) mod attendance;
pub mod backgrounds;
pub mod controls;
pub mod devices;
pub mod faces;
pub mod incoming;
#[cfg(feature = "calls")]
pub(crate) mod keep;
pub mod link;
#[cfg(feature = "calls")]
pub mod live;
pub mod meeting;
pub mod notes;
pub mod people;
pub mod popovers;
pub mod prejoin;
#[cfg(test)]
mod recording_tests;
pub mod scenes;
pub mod side;
pub mod stage;
pub mod video;
pub mod view;
pub mod window;

use std::collections::HashMap;
use std::sync::Arc;

use rune::{Live, LiveText};
use teams_core::api::Change;
use teams_model::call::{Background, RING_TONE, Talk, next_ring};
use teams_model::resize::SidePanel;

use crate::media::{Pic, Region};
use crate::notice::Held;
use crate::services::Backend;
use crate::state::Teams;
use crate::timers::{Timer, VIDEO_WAKE};
use window::Tick;

pub use link::{CallLink, CallStatus, Device, Devices, Dialer, JoinChoice, JoinTarget, MicLook, Participant, PeekAt, Peeked, Preview};
pub use prejoin::{DevicePicker, PreJoin};

/// How often a call's state is read while one is up.
pub const TICK: f64 = 0.05;
/// Coalesce a state check with a nearby video frame, within one 60 Hz
/// refresh either side. A stalled feed must still observe hang-up.
const VIDEO_SLACK: f64 = 1.0 / 60.0;
/// How long a reaction we sent floats over the stage.
pub const REACTION_SHOWN: f64 = 3.0;
/// How long a share asked for has to start before the button gives up on
/// it (the desktop's picker cancelled, the source gone).
pub const SHARE_GRACE: f64 = 2.0;
/// The call's side panel's width when prefs.json names none (the GPUI
/// app's `CALL_CHAT_W`).
pub const CALL_PANEL_W: f32 = 380.0;

/// A window's calls.
pub struct CallModel {
    #[cfg(feature = "calls")]
    pub(crate) history: Option<attendance::History>,
    /// The pre-join screen, while it shows.
    pub prejoin: Option<PreJoin>,
    /// The call the surface shows.
    pub call: Option<ActiveCall>,
    /// A call placed to us, ringing.
    pub incoming: Option<IncomingRing>,
    /// How calls are made from this window; none in an observer, offline
    /// or a build without calls.
    pub dialer: Option<Box<dyn Dialer>>,
    /// Teams' call sounds and what was played.
    pub sounds: Sounds,
    /// The wake of the window the call is drawn in, for the video pumps'
    /// threads and surfaces (none headless), and where it points.
    pub wake: Option<rune::Waker>,
    pub wake_to: window::CallWake,
    /// The window the call (or its pre-join screen) is drawn in.
    pub home: crate::host::Win,
    /// The call surface's menus, side panel and video, in whichever
    /// window draws it.
    pub ui: controls::CallUi,
    /// Sounds the tick found due, played once it lets the call go.
    sounds_due: Vec<CallSound>,
    /// Call events seen this session, including chats without an open pane.
    chat_calls: HashMap<String, meeting::ChatCalls>,
    /// The main pane's running meeting, as of its rev, and the clock
    /// beside its chat's title.
    pub live_meeting: Option<teams_model::call::LiveMeeting>,
    live_meeting_rev: Option<u64>,
    pub meeting_clock: LiveText,
    meeting_ticking: bool,
    /// The running meeting's call the dialer peeks at, and who is in it
    /// (the GPUI app's `meeting_peek` and `meeting_roster`).
    pub peeking: Option<String>,
    pub meeting_roster: Vec<Participant>,
    /// The Calls settings page's open list (the microphone's when true),
    /// and the devices it listed as it opened.
    pub device_select: Option<bool>,
    /// The Calls settings page's camera list, open.
    pub camera_select: bool,
    pub listed: Devices,
    #[cfg(feature = "calls")]
    device_request: u64,
    /// The microphone, speaker and camera the last call used (its
    /// pre-join choice, then any pick during it; `None`: the system's
    /// default, the first camera): a call placed to us is answered on
    /// them, as the GPUI app's `call_mic_device`, `call_speaker_device`
    /// and `call_camera_source` keep them.
    pub mic_device: Option<String>,
    pub speaker_device: Option<String>,
    pub camera_device: Option<String>,
    /// How many calls have rung here, numbering each ring's timer.
    rings: u64,
    /// Where the camera background's model stands, as the call's tick
    /// last read it.
    pub background_status: link::BackgroundStatus,
}

impl Default for CallModel {
    fn default() -> Self {
        CallModel {
            #[cfg(feature = "calls")]
            history: None,
            prejoin: None,
            call: None,
            incoming: None,
            dialer: None,
            sounds: Sounds::default(),
            wake: None,
            wake_to: Default::default(),
            home: crate::host::Win::Main,
            ui: Default::default(),
            sounds_due: Vec::new(),
            chat_calls: HashMap::new(),
            live_meeting: None,
            live_meeting_rev: None,
            meeting_clock: LiveText::new(""),
            meeting_ticking: false,
            peeking: None,
            meeting_roster: Vec::new(),
            device_select: None,
            camera_select: false,
            listed: Devices::default(),
            #[cfg(feature = "calls")]
            device_request: 0,
            mic_device: None,
            speaker_device: None,
            camera_device: None,
            rings: 0,
            background_status: link::BackgroundStatus::Off,
        }
    }
}

/// The call the surface shows.
pub struct ActiveCall {
    #[cfg(feature = "calls")]
    observation: attendance::Observation,
    pub link: Arc<dyn CallLink>,
    pub title: String,
    /// Our participant id, as the roster names us once joined.
    pub me_id: String,
    /// A meeting rather than a direct call: it has notes, and its join and
    /// leave sound as a meeting's.
    pub is_meeting: bool,
    /// A direct call's 1:1 conversation or the group it created by adding
    /// people. Meetings and incoming groups use the link's thread instead
    /// and cannot change that chat's membership from the call.
    pub chat_direct: Option<String>,
    pub muted: bool,
    pub camera: bool,
    /// Our screen share, as the button shows it, and when it was asked for.
    pub sharing: bool,
    pub share_asked: Option<f64>,
    /// When media came up, on the poll clock.
    pub connected_at: Option<f64>,
    /// The state and roster as of the last tick.
    pub status: CallStatus,
    pub recording: link::Recording,
    pub roster: Vec<Participant>,
    /// Messages to the call's chat from others while its panel was closed.
    pub chat_unseen: usize,
    /// The reaction we sent, and until when it floats over the stage.
    pub reaction: Option<(String, f64)>,
    /// The header's clock ("Connecting…", "4:05").
    pub clock: LiveText,
    /// Each tile's ring, lit while they talk: by participant id, ours
    /// under [`ME`].
    pub rings: HashMap<String, Live<f32>>,
    pub mic: Option<String>,
    pub speaker: Option<String>,
    pub camera_device: Option<String>,
    /// The video's surfaces.
    pub video: Option<video::Feed>,
}

/// The key our own tile's ring is kept under.
pub const ME: &str = "me";

/// A call placed to us: who, and the call attached to it (rung, awaiting
/// an answer), and when its tone last played.
pub struct IncomingRing {
    pub call_id: String,
    pub caller_mri: String,
    pub is_multi_party: bool,
    pub caller_name: String,
    pub link: Arc<dyn CallLink>,
    pub rang_at: f64,
    /// Which ring this is in the window, for its timer.
    pub number: u64,
    /// The tone sounding, which stops as the ring goes (answered,
    /// declined, given up): it is seconds long.
    pub tone: Option<Tone>,
}

/// What keeps a ring's tone sounding: dropped, the tone stops
/// (teams-desktop's `sound::Held`).
pub type Tone = Box<dyn std::any::Any>;

/// One of Teams' call sounds (the GPUI app's `notify::CALL_SOUNDS`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CallSound {
    Ring,
    MeetingJoin,
    MeetingLeave,
    CallEnded,
}

impl CallSound {
    /// Its name among Teams' sounds.
    pub fn name(self) -> &'static str {
        match self {
            CallSound::Ring => "ring",
            CallSound::MeetingJoin => "meeting-join",
            CallSound::MeetingLeave => "meeting-leave",
            CallSound::CallEnded => "call-ended",
        }
    }
}

/// Teams' call sounds: what plays them (teams-desktop's player, which the
/// integrator connects; none until then) and what sounds a ring's tone
/// for as long as the ring keeps it, each one's length once loaded, and
/// what was played, for the ring's repeat and for tests.
#[derive(Default)]
pub struct Sounds {
    pub player: Option<Box<dyn Fn(CallSound)>>,
    pub ringer: Option<Box<dyn Fn() -> Tone>>,
    pub lengths: HashMap<CallSound, f64>,
    pub played: Vec<CallSound>,
}

impl Teams {
    /// The pre-join screen, the call or a ring is up.
    pub fn call_up(&self) -> bool {
        self.m.read().call.prejoin.is_some() || self.m.read().call.call.is_some() || self.m.read().call.incoming.is_some()
    }

    /// The call's surface (or the pre-join screen) covers the window.
    pub fn call_shown(&self) -> bool {
        self.m.read().call.prejoin.is_some() || self.m.read().call.call.is_some()
    }

    /// Why this window doesn't join calls, if it doesn't: an observer's
    /// and an offline window's reason, or a live copy with no calls in it
    /// (built without them). Offline, a stand-in dialer joins when the
    /// window judges as the live copy (tests and scenes).
    pub fn call_held(&self) -> Option<Held> {
        match (&self.svc.backend, &self.m.read().call.dialer) {
            (Backend::Online(_), _) if !self.svc.live() => Some(Held::Observer),
            (Backend::Online(_), Some(_)) => None,
            (Backend::Online(_), None) => Some(Held::NotYet),
            (Backend::Offline, Some(_)) if self.svc.permits(Change::Other) => None,
            (Backend::Offline, _) => Some(Held::Offline),
        }
    }

    /// A meeting's link was activated (a Join, a link in a message, a
    /// reminder): the pre-join screen, unless this window doesn't join
    /// calls, when the notice says why (the GPUI app's `start_call`).
    /// `name` is the meeting's, when the caller has its event.
    pub fn start_call(&mut self, url: &str, name: Option<String>) {
        if let Some(why) = self.call_held() {
            self.hold("Joining a meeting", why);
            return;
        }
        let joinable = match self.m.read().call.dialer.as_ref() {
            Some(dialer) => dialer.joinable(url),
            None => return,
        };
        if let Err(e) = joinable {
            log::warn!("not a joinable meeting link ({e})");
            self.notify("Can't join: this meeting link isn't in a form the app understands yet.");
            return;
        }
        let title = name.filter(|n| !n.trim().is_empty()).or_else(|| self.call_name(url));
        self.open_prejoin(JoinTarget::Link(url.to_owned()), title);
    }

    /// Call `person` (an object id) from their chat's Call.
    pub fn start_direct_call(&mut self, person: &str, name: Option<String>) {
        if let Some(why) = self.call_held() {
            self.hold("Calling someone", why);
            return;
        }
        let name = name.or_else(|| self.m.read().sidebar.names.get(person).cloned());
        self.open_prejoin(JoinTarget::Person(format!("8:orgid:{person}")), name);
    }

    /// What a call is called, as the official client names it: the
    /// calendar event the link is from, else the chat or channel the call
    /// is in, found by the thread in a meetup-join link (the GPUI app's
    /// `call_name`) or, for a short link, by the chat it joins.
    fn call_name(&self, url: &str) -> Option<String> {
        let sidebar = &self.m.read().sidebar;
        let event = self.m.read().calendar.events.iter().find(|e| e.join_url.as_deref() == Some(url)).map(|e| e.subject.clone());
        let thread = teams_model::vm::thread_from_meetup_link(url).and_then(|id| sidebar.find(&id)).map(|c| c.title.clone());
        let joined = sidebar.recent.iter().chain(sidebar.folders.iter().flat_map(|f| &f.chats)).find(|c| c.meeting_join_url.as_deref() == Some(url)).map(|c| c.title.clone());
        [event, thread, joined].into_iter().flatten().find(|n| !n.trim().is_empty())
    }

    fn open_prejoin(&mut self, target: JoinTarget, title: Option<String>) {
        if self.m.read().call.call.is_some() {
            return; // already in a call
        }
        // The pre-join screen may open the camera: Settings' preview
        // gives it up first.
        self.stop_settings_camera();
        let background = self.camera_background();
        let mut g = self.m.write();
        let m = &mut *g;
        let Some(dialer) = m.call.dialer.as_ref() else { return };
        let title = title.unwrap_or_else(|| default_title(&target));
        let mut pre = PreJoin::new(target, title, dialer.devices(), background);
        // The model takes seconds to load: started now, not when the
        // camera comes on.
        if pre.background != Background::Off {
            pre.warmed = dialer.warm_background();
        }
        // The preferred devices, when they are here; the picker still
        // offers the others for this one call.
        pre.mic_device = m.prefs.mic_device.as_ref().filter(|d| pre.devices.inputs.iter().any(|i| i.id == d.id)).map(|d| d.id.clone());
        pre.speaker_device = m.prefs.speaker_device.as_ref().filter(|d| pre.devices.outputs.iter().any(|o| o.id == d.id)).map(|d| d.id.clone());
        pre.camera_device = crate::call::devices::preferred_camera(&m.prefs, &pre.devices.cameras);
        m.call.prejoin = Some(pre);
        drop(g);
        self.restart_preview();
        self.restart_camera_preview();
        self.place_call();
        if self.call_drawn_here() {
            self.call_took_keyboard();
            self.start_call_tick();
        }
    }

    /// The surface covers the window: the boxes under it let the keyboard
    /// go, so nothing typed lands in a chat nobody sees.
    pub(crate) fn call_took_keyboard(&mut self) {
        for pane in crate::state::Pane::ALL {
            self.composer_mut(pane).edit.focused = false;
        }
        self.ui.shell.filter.focused = false;
    }

    /// Leave the pre-join screen without joining.
    pub fn cancel_prejoin(&mut self) {
        self.m.write().call.prejoin = None;
        self.call_left_window();
        self.return_keyboard();
    }

    /// The camera's background, as the GPUI app's settings keep it.
    pub fn camera_background(&self) -> Background {
        self.m.read().prefs.camera_background.clone()
    }

    /// Join with the choices made on the pre-join screen. Only where calls
    /// are joined (the gate is asked again: nothing reaches a dialer
    /// otherwise).
    pub fn join_from_prejoin(&mut self) {
        if let Some(why) = self.call_held() {
            self.hold("Joining a meeting", why);
            return;
        }
        let Some(mut pre) = self.m.write().call.prejoin.take() else { return };
        let choice = JoinChoice {
            title: pre.title.clone(),
            muted: !pre.mic_on,
            camera: pre.camera_on.then(|| pre.background.clone()),
            mic: pre.mic_device.clone(),
            speaker: pre.speaker_device.clone(),
            camera_device: pre.camera_device.clone(),
            thread: None,
            record: pre.recording(&self.m.read().prefs),
        };
        self.m.write().call.mic_device = choice.mic.clone();
        self.m.write().call.speaker_device = choice.speaker.clone();
        self.m.write().call.camera_device = choice.camera_device.clone();
        // The previews give the devices up before the call opens them: the
        // camera's picture pump first (it holds the preview too), then the
        // previews, whose drops wait for their capture threads.
        drop(pre.video.take());
        drop(pre.preview.take());
        drop(pre.mic_preview.take());
        let joined = match self.m.read().call.dialer.as_ref() {
            Some(dialer) => dialer.join(&pre.target, &choice),
            None => return,
        };
        match joined {
            Ok(link) => {
                let chat_direct = match &pre.target {
                    JoinTarget::Person(mri) => Some(teams_model::vm::one_on_one_thread_id(&self.m.read().me.id, mri.trim_start_matches("8:orgid:"))),
                    JoinTarget::Link(_) | JoinTarget::Running { .. } => None,
                };
                let is_meeting = !matches!(pre.target, JoinTarget::Person(_));
                self.install_call(link, pre.title, is_meeting, chat_direct, &choice);
            }
            Err(e) => {
                log::warn!("joining failed: {e}");
                // The pre-join screen went: its window with it.
                self.call_left_window();
                self.notify_main(format!("Couldn't join: {e}. Nothing was joined; try again."), "Could not join the meeting. Try again.");
            }
        }
    }

    /// Make `link` the call the surface shows.
    fn install_call(&mut self, link: Arc<dyn CallLink>, title: String, is_meeting: bool, chat_direct: Option<String>, choice: &JoinChoice) {
        let status = link.status();
        self.m.write().call.ui = Default::default();
        let width = self.m.read().prefs.call_panel_w.clamp(SidePanel::CallSide.bounds().0, SidePanel::CallSide.bounds().1);
        self.m.write().call.ui.panel_w = width;
        self.sync_call_pane();
        let me_id = self.m.read().me.mri();
        self.m.write().call.call = Some(ActiveCall {
            #[cfg(feature = "calls")]
            observation: Default::default(),
            link: link.clone(),
            title,
            me_id,
            is_meeting,
            chat_direct,
            muted: choice.muted,
            camera: choice.camera.is_some(),
            sharing: false,
            share_asked: None,
            connected_at: None,
            status: status.clone(),
            recording: link.recording(),
            // The first tick below must request portraits for people already here.
            roster: Vec::new(),
            chat_unseen: 0,
            reaction: None,
            clock: LiveText::new(status_line(&status, is_meeting, None)),
            rings: HashMap::new(),
            mic: choice.mic.clone(),
            speaker: choice.speaker.clone(),
            camera_device: choice.camera_device.clone(),
            video: None,
        });
        self.register_presence_endpoint();
        self.start_video();
        if self.call_drawn_here() {
            self.call_took_keyboard();
            self.start_call_tick();
        }
        self.tick_call();
    }

    /// The call's video, pumped into its surfaces.
    fn start_video(&mut self) {
        let wake = self.m.read().call.wake.clone();
        if let Some(call) = self.m.write().call.call.as_mut() {
            let feed: Arc<dyn video::FrameFeed> = call.link.clone();
            call.video = Some(video::Feed::start(feed, wake));
        }
    }

    /// Leave the call and take the surface down (the GPUI app's
    /// `end_call`): the leaving sound, a meeting's or a call's end.
    pub fn end_call(&mut self) {
        let Some(call) = self.m.write().call.call.take() else { return };
        #[cfg(feature = "calls")]
        self.remember_attendance(&call);
        call.link.leave();
        self.play_call_sound(if call.is_meeting { CallSound::MeetingLeave } else { CallSound::CallEnded });
        self.call_closed();
    }

    /// The call went (left here, or ended there): what lived with it goes.
    /// The meeting chat's box is the window's the call is drawn in: a call
    /// left from the other window (its hang-up keys) leaves the chat to
    /// that one, which closes it as it lets the call go, its unsent text
    /// and staged files kept with the chat (`sync_call_home`).
    fn call_closed(&mut self) {
        self.register_presence_endpoint();
        self.m.write().call.ui = Default::default();
        self.sync_call_pane();
        self.m.write().media.show(Region::CallParticipants, Vec::new());
        self.m.write().media.show_animations(Region::CallReactions, Vec::new());
        if self.m.read().call.home == self.m.win() {
            self.close_call_chat();
        }
        self.call_left_window();
        self.return_keyboard();
    }

    /// A call placed to us (live: teams-call's incoming watch, which has
    /// attached to it): ring, unless a call is up or ringing already (the
    /// service rings our other clients).
    pub fn on_incoming_call(&mut self, call_id: String, caller_mri: String, caller_name: String, is_multi_party: bool, link: Arc<dyn CallLink>) {
        // Only where calls are taken: teams-call's watch runs in the live
        // copy alone, so this is never reached elsewhere.
        if let Some(why) = self.call_held() {
            log::warn!("a call rang in a window that doesn't take calls ({why:?}); not ringing");
            return;
        }
        // Busy: the service rings our other clients; this one stays out
        // of it (nothing declined).
        if self.m.read().call.call.is_some() || self.m.read().call.incoming.is_some() {
            log::info!("incoming call while busy; not ringing here");
            return;
        }
        let now = self.ui.clock.now();
        self.want_picture(&Pic::Avatar(caller_mri.trim_start_matches("8:orgid:").to_owned()));
        self.m.write().call.rings += 1;
        let number = self.m.read().call.rings;
        let tone = self.ring_tone();
        self.m.write().call.incoming = Some(IncomingRing { call_id, caller_mri, caller_name, is_multi_party, link, rang_at: now, number, tone });
        self.arm_ring();
        self.start_call_tick();
    }

    /// The ring's next tone, once this one and the gap have played out.
    fn arm_ring(&mut self) {
        let Some(ring) = &self.m.read().call.incoming else { return };
        let tone = self.m.read().call.sounds.lengths.get(&CallSound::Ring).copied();
        let at = next_ring(ring.rang_at, tone.or(Some(RING_TONE)));
        self.ui.timers.arm(at, Timer::Ring(ring.number));
    }

    /// Ring `number`'s timer: it rings again while it still rings. Timers
    /// aren't withdrawn, so one armed for a ring that has since stopped
    /// (declined, answered, given up) may come due while another call
    /// rings: it rings nothing.
    pub fn ring_again(&mut self, number: u64) -> bool {
        let now = self.ui.clock.now();
        if !self.m.read().call.incoming.as_ref().is_some_and(|r| r.number == number) {
            return false;
        }
        let tone = self.ring_tone();
        if let Some(ring) = self.m.write().call.incoming.as_mut() {
            ring.rang_at = now;
            ring.tone = tone;
        }
        self.arm_ring();
        false
    }

    /// Answer the ringing call: it becomes the call the surface shows.
    /// Only where calls are joined.
    pub fn accept_incoming(&mut self) {
        if let Some(why) = self.call_held() {
            self.hold("Answering a call", why);
            return;
        }
        let Some(ring) = self.m.write().call.incoming.take() else { return };
        // A meeting about to be joined isn't: its screen, hidden under the
        // call, would still take Enter and the devices.
        self.m.write().call.prejoin = None;
        ring.link.accept();
        // The call title also names the attachment target while its chat
        // is absent from the sidebar. Never name a group as just its caller.
        let thread = ring.link.thread_id();
        let (title, chat_direct) = if ring.is_multi_party || thread.is_some() {
            let m = self.m.read();
            let title = thread.as_deref().and_then(|id| m.sidebar.title_of(id)).filter(|name| !name.trim().is_empty());
            (title.unwrap_or("Group chat").to_owned(), None)
        } else {
            let chat = teams_model::vm::one_on_one_thread_id(&self.m.read().me.id, ring.caller_mri.trim_start_matches("8:orgid:"));
            (ring.caller_name, Some(chat))
        };
        // On the devices the last call used, which the live copy attached
        // it with (`live::on_live_incoming`), its camera when turned on.
        let (mic, speaker, camera_device) = {
            let m = self.m.read();
            (m.call.mic_device.clone(), m.call.speaker_device.clone(), m.call.camera_device.clone())
        };
        let choice = JoinChoice { title: title.clone(), muted: false, camera: None, mic, speaker, camera_device, thread: None, record: self.m.read().prefs.direct_recording() };
        // Answered, it opens where a joined call does.
        self.place_call();
        self.install_call(ring.link, title, false, chat_direct, &choice);
    }

    /// Decline the ringing call.
    pub fn decline_incoming(&mut self) {
        if let Some(ring) = self.m.write().call.incoming.take() {
            ring.link.reject();
        }
    }

    /// The ring's tone begun, when sounds are on: it sounds while the ring
    /// keeps what this gives.
    fn ring_tone(&mut self) -> Option<Tone> {
        if !self.call_sound_due(CallSound::Ring) {
            return None;
        }
        let m = self.m.read();
        let Some(ring) = &m.call.sounds.ringer else {
            log::debug!("call sound ring: no player in this copy yet");
            return None;
        };
        Some(ring())
    }

    /// Sounds are on, so `sound` is to play: noted as played.
    fn call_sound_due(&mut self, sound: CallSound) -> bool {
        if !self.m.read().prefs.notification_sound {
            return false;
        }
        let mut m = self.m.write();
        m.call.sounds.played.push(sound);
        if m.call.sounds.played.len() > 64 {
            m.call.sounds.played.remove(0);
        }
        true
    }

    /// Play `sound` when sounds are on (the GPUI app's `play_call_sound`).
    /// The ring is [`Self::ring_tone`]'s, which can be cut off.
    pub fn play_call_sound(&mut self, sound: CallSound) {
        if !self.call_sound_due(sound) {
            return;
        }
        match &self.m.read().call.sounds.player {
            Some(play) => play(sound),
            None => log::debug!("call sound {}: no player in this copy yet", sound.name()),
        }
    }

    /// Read the call's state every [`TICK`] while anything of a call is up.
    pub(crate) fn start_call_tick(&mut self) {
        if self.ui.call_here.tick != Tick::Idle {
            return;
        }
        self.ui.call_here.tick = Tick::Timer;
        let at = self.ui.clock.now() + TICK;
        self.ui.timers.arm(at, Timer::CallTick);
    }

    /// The call's tick: its state and roster (whether the view changes),
    /// who is talking, the meter, a share that never started, the video's
    /// sources. What it reads into the call is the surface's, which only
    /// the window the call is drawn in (whose tick this is) draws.
    pub fn tick_call(&mut self) -> bool {
        let now = self.ui.clock.now();
        let mut changed = false;
        let mut portraits: Option<Vec<Pic>> = None;
        let mut faces_changed = false;
        if let Some(pre) = self.m.write_here().call.prejoin.as_mut() {
            changed |= pre.tick();
        }
        let background = self.m.read().call.dialer.as_ref().map(|d| d.background_status()).unwrap_or_default();
        if background != self.m.read().call.background_status {
            self.m.write().call.background_status = background;
            changed = true;
        }
        changed |= self.tick_ring();
        let mut g = self.m.write_here();
        let m = &mut *g;
        if let Some(call) = m.call.call.as_mut() {
            let status = call.link.status();
            if status != call.status {
                if status == CallStatus::Connected && call.connected_at.is_none() {
                    call.connected_at = Some(now);
                    if call.is_meeting {
                        m.call.sounds_due.push(CallSound::MeetingJoin);
                    }
                }
                call.status = status;
                changed = true;
            }
            let recording = call.link.recording();
            if recording != call.recording {
                call.recording = recording;
                changed = true;
            }
            let roster = call.link.roster();
            if roster != call.roster {
                call.roster = roster;
                let active = call.roster.iter().filter(|p| p.active).filter_map(Participant::user_id);
                portraits = Some(active.map(|id| Pic::Avatar(id.to_owned())).collect());
                changed = true;
            }
            #[cfg(feature = "calls")]
            if changed {
                call.observe_attendance();
            }
            // Sync sharing state with the call link: flip on once a source is
            // chosen in the OS picker, and flip off when capture ends or a
            // synchronous start gives up after `SHARE_GRACE`.
            let link_sharing = call.link.is_sharing();
            if link_sharing && !call.sharing {
                call.sharing = true;
                call.share_asked = None;
                changed = true;
            } else if call.sharing && !link_sharing && call.share_asked.is_none_or(|t| now - t > SHARE_GRACE) {
                call.sharing = false;
                changed = true;
            }
            if call.reaction.as_ref().is_some_and(|(_, until)| now >= *until) {
                call.reaction = None;
                changed = true;
                faces_changed = true;
            }
            call.clock.set(status_line(&call.status, call.is_meeting, call.connected_at.map(|t| (now - t).max(0.0) as u64)));
            changed |= call.light_rings();
            if let Some(feed) = call.video.as_mut() {
                feed.step();
            }
        }
        // The camera menu's private look: pumped here headless, on its own
        // thread in a window; the menu draws its first picture either way.
        if let Some(controls::CallPopover::Camera(Some(controls::VideoPanel::Private(Some((_, feed)))))) = m.call.ui.popover.as_mut() {
            changed |= feed.step();
        }
        let due = std::mem::take(&mut m.call.sounds_due);
        drop(g);
        for sound in due {
            self.play_call_sound(sound);
        }
        if let Some(pics) = portraits {
            for pic in &pics {
                self.want_picture(pic);
            }
            // The main window can trim the shared cache while the meeting is visible.
            self.m.write().media.show(Region::CallParticipants, pics);
        }
        // The float's face stops playing as it goes.
        if faces_changed {
            self.sync_call_reaction_faces();
        }
        // A meeting's chat comes once the call knows its thread.
        if self.call_chat_shown() && self.open_id(crate::state::Pane::Meeting).is_none() && self.call_chat_conv().is_some() {
            self.open_call_chat();
            changed = true;
        }
        if self.m.read().call.call.as_ref().is_some_and(|c| c.status.is_over()) {
            changed |= self.call_ended_there();
        }
        changed |= self.sync_call_video();
        changed
    }

    /// The tick's timer: the tick, then the next while anything of a call
    /// is up.
    pub fn call_tick_due(&mut self) -> bool {
        // A call drawn in the other window ticks there; a ring alone, in
        // the window it rings in.
        let ours = self.call_up() && (!self.call_shown() || self.m.read().call.home == self.m.win());
        if !ours {
            self.ui.call_here.tick = Tick::Idle;
            return false;
        }
        let changed = self.tick_call();
        self.ui.call_here.tick = if !self.call_up() {
            Tick::Idle
        } else if self.ui.wake.is_some() && !self.m.read().call.ui.video.slots.is_empty() {
            Tick::Video { due: self.ui.clock.now() + TICK }
        } else {
            self.ui.timers.arm(self.ui.clock.now() + TICK, Timer::CallTick);
            Tick::Timer
        };
        changed
    }

    /// In a video call the pump already wakes us for every frame. Replace
    /// the fallback wake each time a frame handles the tick so we don't
    /// submit a second, unchanged swapchain image between pictures on X11.
    pub(crate) fn poll_video_tick(&mut self, now: f64, tx: &mut rune::Tx) -> bool {
        let Tick::Video { due } = self.ui.call_here.tick else { return false };
        let changed = now + VIDEO_SLACK >= due && self.call_tick_due();
        if let Tick::Video { due } = self.ui.call_here.tick {
            tx.wake_at_key(VIDEO_WAKE, tx.clock() + (due - now) + VIDEO_SLACK);
        } else {
            tx.cancel_wake(VIDEO_WAKE);
        }
        changed
    }

    /// The ringing call was given up by its caller, or failed: the ring
    /// stops.
    fn tick_ring(&mut self) -> bool {
        let over = self.m.read().call.incoming.as_ref().is_some_and(|r| r.link.status().is_over());
        if over {
            self.m.write().call.incoming = None;
        }
        over
    }

    /// The call ended from the other side, or failed: the call's end
    /// sounds (ours already did on Leave), a failure is said, and the
    /// surface goes.
    fn call_ended_there(&mut self) -> bool {
        let Some(call) = self.m.write().call.call.take() else { return false };
        #[cfg(feature = "calls")]
        self.remember_attendance(&call);
        if let CallStatus::Failed(e) = &call.status {
            self.notify_main(format!("Call failed: {e}"), "Call failed. Details hidden in streamer mode.");
        }
        self.play_call_sound(CallSound::CallEnded);
        self.call_closed();
        true
    }

    /// Copy the video pump's board when it changed: a tile turns from a
    /// face to video, or back.
    pub fn sync_call_video(&mut self) -> bool {
        let board = self.m.read().call.call.as_ref().and_then(|c| c.video.as_ref()).map(|f| f.snapshot());
        let board = board.unwrap_or_default();
        if board.rev == self.m.read().call.ui.video.rev && board.slots.len() == self.m.read().call.ui.video.slots.len() {
            return false;
        }
        // The next share starts fitted.
        if stage::stage_slot(&board).is_none() {
            self.m.write_here().call.ui.share_view.reset();
        }
        self.m.write_here().call.ui.video = board;
        true
    }
}

impl ActiveCall {
    /// Light the tiles' rings for who is talking now; a ring for someone
    /// new means the view runs again (whether it did).
    fn light_rings(&mut self) -> bool {
        let talk = Talk {
            me: !self.muted && self.link.speaking(),
            remote: self.link.remote_speaking(),
            any_dominant: self.roster.iter().any(|p| p.active && p.dominant),
            others: self.roster.iter().filter(|p| p.active && !self.is_me(p)).count(),
        };
        let mut lit: Vec<(String, bool)> = vec![(ME.to_owned(), talk.me)];
        lit.extend(self.roster.iter().filter(|p| p.active && !self.is_me(p)).map(|p| (p.id.clone(), talk.lit(false, p.dominant))));
        let mut added = false;
        for (key, on) in lit {
            let live = self.rings.entry(key).or_insert_with(|| {
                added = true;
                Live::new(0.0)
            });
            live.set(if on { 1.0 } else { 0.0 });
        }
        added
    }

    /// Whether `p` is us: our participant id is in the roster once joined.
    pub fn is_me(&self, p: &Participant) -> bool {
        p.id == self.me_id
    }
}

/// A short title for what is joined, when nothing names it (the GPUI app's
/// `meeting_title`).
fn default_title(target: &JoinTarget) -> String {
    match target {
        JoinTarget::Link(url) | JoinTarget::Running { url, .. } if url.contains("/meet/") => "Teams meeting".into(),
        JoinTarget::Link(_) | JoinTarget::Running { .. } => "Meeting".into(),
        JoinTarget::Person(_) => "Call".into(),
    }
}

/// What the header says beside the title: how far along the join is, or
/// the clock once connected.
pub fn status_line(status: &CallStatus, is_meeting: bool, connected_for: Option<u64>) -> String {
    match status {
        CallStatus::Connecting if is_meeting => "Connecting…".into(),
        CallStatus::Connecting => "Calling…".into(),
        CallStatus::Ringing => "Ringing…".into(),
        CallStatus::Connected => connected_for.map(teams_model::call::clock).unwrap_or_else(|| "Connected".into()),
        CallStatus::Ended => "Call ended".into(),
        CallStatus::Failed(e) => format!("Call failed: {e}"),
    }
}
