//! Calls in the main window, as the GPUI app's (`src/ui/app/calls.rs`,
//! `call_chat.rs`, `call_notes.rs`, the call parts of `app.rs` and
//! `sync.rs`): a meeting's link or a person's Call opens the pre-join
//! screen (devices, the microphone's meter, the camera's preview and its
//! background), Join now joins, and the call's surface covers the window:
//! a header with its title and clock, the stage (a grid of tiles, or a
//! shared screen with the tiles in a strip under it), the control bar
//! (mute, camera, share, react, leave, each with its menu) and the side
//! panel beside the stage (the meeting's chat, its people, its notes),
//! whose edge drags (`SidePanel::CallSide`). A call placed to us rings in
//! a card at the top of the window until answered, declined or given up.
//!
//! Everything that joins, rings back, accepts or starts media goes only
//! in the live copy, through teams-call (`live.rs`, the `calls` feature):
//! an observer, an offline window and a live copy built without the
//! feature show a meeting's Join and a person's Call, and the notice says
//! why nothing was joined. Tests and scenes stand a [`link::FakeDialer`]
//! in, which connects to nothing.
//!
//! What a call reports is read on its tick (every 50 ms while a call, a
//! pre-join screen or a ring is up): its state and roster, which redraw
//! the surface when they change, and who is talking, which lights the
//! tiles' rings and the pre-join meter through rune `Live` values without
//! the view running again. Video goes to one surface per source
//! (`video.rs`). The clock is a `LiveText` set each second.

pub mod controls;
pub mod devices;
pub mod incoming;
pub mod link;
#[cfg(feature = "calls")]
pub mod live;
pub mod people;
pub mod popovers;
pub mod prejoin;
pub mod scenes;
pub mod side;
pub mod stage;
pub mod video;
pub mod view;

use std::collections::HashMap;
use std::sync::Arc;

use rune::{Live, LiveText};
use teams_core::api::Change;
use teams_model::call::{Background, RING_TONE, Talk, next_ring};
use teams_model::resize::SidePanel;

use crate::notice::Held;
use crate::services::Backend;
use crate::state::Teams;
use crate::timers::Timer;

pub use link::{CallLink, CallStatus, Device, Devices, Dialer, JoinChoice, JoinTarget, Participant, Preview};
pub use prejoin::{DevicePicker, PreJoin};

/// How often a call's state is read while one is up.
pub const TICK: f64 = 0.05;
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
    /// The window's wake, for the video pumps' threads (none headless).
    pub wake: Option<rune::Waker>,
    /// Whether the call's tick is armed.
    pub ticking: bool,
    /// Sounds the tick found due, played once it lets the call go.
    sounds_due: Vec<CallSound>,
    /// The main pane's running meeting, as of its rev, and the clock
    /// beside its chat's title.
    pub live_meeting: Option<teams_model::call::LiveMeeting>,
    live_meeting_rev: Option<u64>,
    pub meeting_clock: LiveText,
    meeting_ticking: bool,
    /// The Calls settings page's open list (the microphone's when true),
    /// and the devices it listed as it opened.
    pub device_select: Option<bool>,
    pub listed: Devices,
}

impl Default for CallModel {
    fn default() -> Self {
        CallModel {
            prejoin: None,
            call: None,
            incoming: None,
            dialer: None,
            sounds: Sounds::default(),
            wake: None,
            ticking: false,
            sounds_due: Vec::new(),
            live_meeting: None,
            live_meeting_rev: None,
            meeting_clock: LiveText::new(""),
            meeting_ticking: false,
            device_select: None,
            listed: Devices::default(),
        }
    }
}

/// The call the surface shows.
pub struct ActiveCall {
    pub link: Arc<dyn CallLink>,
    pub title: String,
    /// Our participant id, as the roster names us once joined.
    pub me_id: String,
    /// A meeting rather than a direct call: it has notes, and its join and
    /// leave sound as a meeting's.
    pub is_meeting: bool,
    /// A direct call's 1:1 conversation (or the group chat it moved onto
    /// when people were added); a meeting's chat is the call's thread.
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
    pub caller_name: String,
    pub link: Arc<dyn CallLink>,
    pub rang_at: f64,
}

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
/// integrator connects; none until then), each one's length once loaded,
/// and what was played, for the ring's repeat and for tests.
#[derive(Default)]
pub struct Sounds {
    pub player: Option<Box<dyn Fn(CallSound)>>,
    pub lengths: HashMap<CallSound, f64>,
    pub played: Vec<CallSound>,
}

impl Teams {
    /// The pre-join screen, the call or a ring is up.
    pub fn call_up(&self) -> bool {
        self.m.call.prejoin.is_some() || self.m.call.call.is_some() || self.m.call.incoming.is_some()
    }

    /// The call's surface (or the pre-join screen) covers the window.
    pub fn call_shown(&self) -> bool {
        self.m.call.prejoin.is_some() || self.m.call.call.is_some()
    }

    /// Why this window doesn't join calls, if it doesn't: an observer's
    /// and an offline window's reason, or a live copy with no calls in it
    /// (built without them). Offline, a stand-in dialer joins when the
    /// window judges as the live copy (tests and scenes).
    pub fn call_held(&self) -> Option<Held> {
        match (&self.svc.backend, &self.m.call.dialer) {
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
        let Some(dialer) = self.m.call.dialer.as_ref() else { return };
        if let Err(e) = dialer.joinable(url) {
            log::warn!("not a joinable meeting link ({e})");
            self.notify("Can't join: this meeting link isn't in a form the app understands yet.");
            return;
        }
        let title = name.filter(|n| !n.trim().is_empty()).or_else(|| self.call_name(url));
        self.open_prejoin(JoinTarget::Link(url.to_owned()), title);
    }

    /// The Join beside a meeting chat's title, its call running (the GPUI
    /// app's `start_live_call`): that call is joined at its own
    /// conversation, with the context a roster peek attached to it
    /// returns, as the official client does; resolving the link afresh
    /// would start a second call in the thread and leave us alone in it.
    /// This copy has no roster peek yet (teams-call's `start_roster_peek`,
    /// the live copy's), so where it joins calls the notice says so, and
    /// a meeting not running is joined by its link.
    pub fn start_live_call(&mut self, url: &str) {
        if let Some(why) = self.call_held() {
            self.hold("Joining a meeting", why);
            return;
        }
        if self.m.call.live_meeting.is_some() {
            self.hold("Joining a running meeting from its chat", Held::NotYet);
            return;
        }
        self.start_call(url, None);
    }

    /// The poll's part: the main pane's running meeting, found again when
    /// its messages changed, its clock ticking each second while there is
    /// one. Whether the top bar changes.
    pub fn sync_live_meeting(&mut self) -> bool {
        let pane = &self.m.panes[crate::state::Pane::Main.ix()];
        if self.m.call.live_meeting_rev == Some(pane.rev) {
            return false;
        }
        self.m.call.live_meeting_rev = Some(pane.rev);
        let messages = pane.conv.as_ref().map(|c| c.messages()).unwrap_or_default();
        let live = teams_model::call::live_call(messages.iter().filter_map(|m| m.call_event.as_ref().map(|e| (m.id.as_str(), e))));
        let changed = live != self.m.call.live_meeting;
        self.m.call.live_meeting = live;
        if self.m.call.live_meeting.is_some() && !self.m.call.meeting_ticking {
            self.m.call.meeting_ticking = true;
            self.tick_meeting_clock();
        }
        changed
    }

    /// The running meeting's clock, each second while there is one.
    pub fn tick_meeting_clock(&mut self) -> bool {
        let Some(live) = &self.m.call.live_meeting else {
            self.m.call.meeting_ticking = false;
            return false;
        };
        let elapsed = (chrono::Utc::now().timestamp_millis() - live.started_ms).max(0) / 1000;
        self.m.call.meeting_clock.set(teams_model::call::meeting_clock(elapsed));
        let at = self.ui.clock.now() + 1.0;
        self.ui.timers.arm(at, Timer::MeetingClock);
        false
    }

    /// Call `person` (an object id) from their chat's Call.
    pub fn start_direct_call(&mut self, person: &str, name: Option<String>) {
        if let Some(why) = self.call_held() {
            self.hold("Calling someone", why);
            return;
        }
        let name = name.or_else(|| self.m.sidebar.names.get(person).cloned());
        self.open_prejoin(JoinTarget::Person(format!("8:orgid:{person}")), name);
    }

    /// What a call is called, as the official client names it: the
    /// calendar event the link is from, else the chat the call is in.
    fn call_name(&self, url: &str) -> Option<String> {
        let event = self.m.calendar.events.iter().find(|e| e.join_url.as_deref() == Some(url)).map(|e| e.subject.clone());
        let chat = self.m.sidebar.recent.iter().chain(self.m.sidebar.folders.iter().flat_map(|f| &f.chats)).find(|c| c.meeting_join_url.as_deref() == Some(url)).map(|c| c.title.clone());
        [event, chat].into_iter().flatten().find(|n| !n.trim().is_empty())
    }

    fn open_prejoin(&mut self, target: JoinTarget, title: Option<String>) {
        if self.m.call.call.is_some() {
            return; // already in a call
        }
        let Some(dialer) = self.m.call.dialer.as_ref() else { return };
        let title = title.unwrap_or_else(|| default_title(&target));
        let mut pre = PreJoin::new(target, title, dialer.devices(), self.camera_background());
        // The preferred devices, when they are here; the picker still
        // offers the others for this one call.
        pre.mic_device = self.m.prefs.mic_device.as_ref().filter(|d| pre.devices.inputs.iter().any(|i| i.id == d.id)).map(|d| d.id.clone());
        pre.speaker_device = self.m.prefs.speaker_device.as_ref().filter(|d| pre.devices.outputs.iter().any(|o| o.id == d.id)).map(|d| d.id.clone());
        self.m.call.prejoin = Some(pre);
        self.restart_preview();
        self.call_took_keyboard();
        self.start_call_tick();
    }

    /// The surface covers the window: the boxes under it let the keyboard
    /// go, so nothing typed lands in a chat nobody sees.
    fn call_took_keyboard(&mut self) {
        for pane in crate::state::Pane::ALL {
            self.composer_mut(pane).edit.focused = false;
        }
        self.ui.shell.filter.focused = false;
    }

    /// Leave the pre-join screen without joining.
    pub fn cancel_prejoin(&mut self) {
        self.m.call.prejoin = None;
        self.return_keyboard();
    }

    /// The camera's background, as the GPUI app's settings keep it.
    pub fn camera_background(&self) -> Background {
        self.m.prefs.camera_background.clone()
    }

    /// Join with the choices made on the pre-join screen. Only where calls
    /// are joined (the gate is asked again: nothing reaches a dialer
    /// otherwise).
    pub fn join_from_prejoin(&mut self) {
        if let Some(why) = self.call_held() {
            self.hold("Joining a meeting", why);
            return;
        }
        let Some(mut pre) = self.m.call.prejoin.take() else { return };
        let choice = JoinChoice {
            title: pre.title.clone(),
            muted: !pre.mic_on,
            camera: pre.camera_on.then(|| pre.background.clone()),
            mic: pre.mic_device.clone(),
            speaker: pre.speaker_device.clone(),
            camera_device: pre.camera_device.clone(),
            thread: None,
        };
        // The previews give the devices up before the call opens them: the
        // camera's picture pump first (it holds the preview too), then the
        // preview, whose drop waits for its capture thread.
        drop(pre.video.take());
        drop(pre.preview.take());
        let Some(dialer) = self.m.call.dialer.as_ref() else { return };
        match dialer.join(&pre.target, &choice) {
            Ok(link) => {
                let chat_direct = match &pre.target {
                    JoinTarget::Person(mri) => Some(teams_model::vm::one_on_one_thread_id(&self.m.me.id, mri.trim_start_matches("8:orgid:"))),
                    JoinTarget::Link(_) => None,
                };
                let is_meeting = matches!(pre.target, JoinTarget::Link(_));
                self.install_call(link, pre.title, is_meeting, chat_direct, &choice);
            }
            Err(e) => {
                log::warn!("joining failed: {e}");
                self.notify(format!("Couldn't join: {e}. Nothing was joined; try again."));
            }
        }
    }

    /// Make `link` the call the surface shows.
    fn install_call(&mut self, link: Arc<dyn CallLink>, title: String, is_meeting: bool, chat_direct: Option<String>, choice: &JoinChoice) {
        let status = link.status();
        self.ui.call = Default::default();
        self.ui.call.panel_w = self.m.prefs.call_panel_w.clamp(SidePanel::CallSide.bounds().0, SidePanel::CallSide.bounds().1);
        self.m.call.call = Some(ActiveCall {
            link: link.clone(),
            title,
            me_id: self.m.me.mri(),
            is_meeting,
            chat_direct,
            muted: choice.muted,
            camera: choice.camera.is_some(),
            sharing: false,
            share_asked: None,
            connected_at: None,
            status: status.clone(),
            roster: link.roster(),
            chat_unseen: 0,
            reaction: None,
            clock: LiveText::new(status_line(&status, is_meeting, None)),
            rings: HashMap::new(),
            mic: choice.mic.clone(),
            speaker: choice.speaker.clone(),
            camera_device: choice.camera_device.clone(),
            video: None,
        });
        self.start_video();
        self.call_took_keyboard();
        self.start_call_tick();
        self.tick_call();
    }

    /// The call's video, pumped into its surfaces.
    fn start_video(&mut self) {
        let wake = self.m.call.wake.clone();
        if let Some(call) = self.m.call.call.as_mut() {
            let feed: Arc<dyn video::FrameFeed> = call.link.clone();
            call.video = Some(video::Feed::start(feed, wake));
        }
    }

    /// Leave the call and take the surface down (the GPUI app's
    /// `end_call`): the leaving sound, a meeting's or a call's end.
    pub fn end_call(&mut self) {
        let Some(call) = self.m.call.call.take() else { return };
        call.link.leave();
        self.play_call_sound(if call.is_meeting { CallSound::MeetingLeave } else { CallSound::CallEnded });
        self.call_closed();
    }

    /// The call went (left here, or ended there): what lived with it goes.
    fn call_closed(&mut self) {
        self.ui.call = Default::default();
        self.close_call_chat();
        self.return_keyboard();
    }

    /// A call placed to us (live: teams-call's incoming watch, which has
    /// attached to it): ring, unless a call is up or ringing already (the
    /// service rings our other clients).
    pub fn on_incoming_call(&mut self, call_id: String, caller_mri: String, caller_name: String, link: Arc<dyn CallLink>) {
        // Only where calls are taken: teams-call's watch runs in the live
        // copy alone, so this is never reached elsewhere.
        if let Some(why) = self.call_held() {
            log::warn!("a call rang in a window that doesn't take calls ({why:?}); not ringing");
            return;
        }
        // Busy: the service rings our other clients; this one stays out
        // of it (nothing declined).
        if self.m.call.call.is_some() || self.m.call.incoming.is_some() {
            log::info!("incoming call while busy; not ringing here");
            return;
        }
        let now = self.ui.clock.now();
        self.want_picture(&crate::media::Pic::Avatar(caller_mri.trim_start_matches("8:orgid:").to_owned()));
        self.m.call.incoming = Some(IncomingRing { call_id, caller_mri, caller_name, link, rang_at: now });
        self.play_call_sound(CallSound::Ring);
        self.arm_ring();
        self.start_call_tick();
    }

    /// The ring's next tone, once this one and the gap have played out.
    fn arm_ring(&mut self) {
        let Some(ring) = &self.m.call.incoming else { return };
        let tone = self.m.call.sounds.lengths.get(&CallSound::Ring).copied();
        let at = next_ring(ring.rang_at, tone.or(Some(RING_TONE)));
        self.ui.timers.arm(at, Timer::Ring);
    }

    /// The ring's timer: ring again while the call still rings.
    pub fn ring_again(&mut self) -> bool {
        let now = self.ui.clock.now();
        let Some(ring) = self.m.call.incoming.as_mut() else { return false };
        ring.rang_at = now;
        self.play_call_sound(CallSound::Ring);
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
        let Some(ring) = self.m.call.incoming.take() else { return };
        ring.link.accept();
        let chat = teams_model::vm::one_on_one_thread_id(&self.m.me.id, ring.caller_mri.trim_start_matches("8:orgid:"));
        let choice = JoinChoice { title: ring.caller_name.clone(), muted: false, camera: None, mic: None, speaker: None, camera_device: None, thread: None };
        self.install_call(ring.link, ring.caller_name, false, Some(chat), &choice);
    }

    /// Decline the ringing call.
    pub fn decline_incoming(&mut self) {
        if let Some(ring) = self.m.call.incoming.take() {
            ring.link.reject();
        }
    }

    /// Play `sound` when sounds are on (the GPUI app's `play_call_sound`).
    pub fn play_call_sound(&mut self, sound: CallSound) {
        if !self.m.prefs.notification_sound {
            return;
        }
        self.m.call.sounds.played.push(sound);
        if self.m.call.sounds.played.len() > 64 {
            self.m.call.sounds.played.remove(0);
        }
        match &self.m.call.sounds.player {
            Some(play) => play(sound),
            None => log::debug!("call sound {}: no player in this copy yet", sound.name()),
        }
    }

    /// Read the call's state every [`TICK`] while anything of a call is up.
    fn start_call_tick(&mut self) {
        if self.m.call.ticking {
            return;
        }
        self.m.call.ticking = true;
        let at = self.ui.clock.now() + TICK;
        self.ui.timers.arm(at, Timer::CallTick);
    }

    /// The call's tick: its state and roster (whether the view changes),
    /// who is talking, the meter, a share that never started, the video's
    /// sources.
    pub fn tick_call(&mut self) -> bool {
        let now = self.ui.clock.now();
        let mut changed = false;
        let mut faces: Vec<String> = Vec::new();
        if let Some(pre) = self.m.call.prejoin.as_mut() {
            pre.tick();
        }
        changed |= self.tick_ring();
        if let Some(call) = self.m.call.call.as_mut() {
            let status = call.link.status();
            if status != call.status {
                if status == CallStatus::Connected && call.connected_at.is_none() {
                    call.connected_at = Some(now);
                    if call.is_meeting {
                        self.m.call.sounds_due.push(CallSound::MeetingJoin);
                    }
                }
                call.status = status;
                changed = true;
            }
            let roster = call.link.roster();
            if roster != call.roster {
                call.roster = roster;
                faces.extend(call.roster.iter().filter_map(|p| p.user_id().map(str::to_owned)));
                changed = true;
            }
            // A share whose picker was cancelled, or whose source went.
            if call.sharing && !call.link.is_sharing() && call.share_asked.is_none_or(|t| now - t > SHARE_GRACE) {
                call.sharing = false;
                changed = true;
            }
            if call.reaction.as_ref().is_some_and(|(_, until)| now >= *until) {
                call.reaction = None;
                changed = true;
            }
            call.clock.set(status_line(&call.status, call.is_meeting, call.connected_at.map(|t| (now - t).max(0.0) as u64)));
            changed |= call.light_rings();
            if let Some(feed) = call.video.as_mut() {
                feed.step();
            }
        }
        for sound in std::mem::take(&mut self.m.call.sounds_due) {
            self.play_call_sound(sound);
        }
        for face in faces {
            self.want_picture(&crate::media::Pic::Avatar(face));
        }
        // A meeting's chat comes once the call knows its thread.
        if self.call_chat_shown() && self.open_id(crate::state::Pane::Meeting).is_none() && self.call_chat_conv().is_some() {
            self.open_call_chat();
            changed = true;
        }
        if self.m.call.call.as_ref().is_some_and(|c| c.status.is_over()) {
            changed |= self.call_ended_there();
        }
        changed |= self.sync_call_video();
        changed
    }

    /// The tick's timer: the tick, then the next while anything of a call
    /// is up.
    pub fn call_tick_due(&mut self) -> bool {
        let changed = self.tick_call();
        if self.call_up() {
            let at = self.ui.clock.now() + TICK;
            self.ui.timers.arm(at, Timer::CallTick);
        } else {
            self.m.call.ticking = false;
        }
        changed
    }

    /// The ringing call was given up by its caller, or failed: the ring
    /// stops.
    fn tick_ring(&mut self) -> bool {
        let over = self.m.call.incoming.as_ref().is_some_and(|r| r.link.status().is_over());
        if over {
            self.m.call.incoming = None;
        }
        over
    }

    /// The call ended from the other side, or failed: the call's end
    /// sounds (ours already did on Leave), a failure is said, and the
    /// surface goes.
    fn call_ended_there(&mut self) -> bool {
        let Some(call) = self.m.call.call.take() else { return false };
        if let CallStatus::Failed(e) = &call.status {
            self.notify(format!("Call failed: {e}"));
        }
        self.play_call_sound(CallSound::CallEnded);
        self.call_closed();
        true
    }

    /// Copy the video pump's board when it changed: a tile turns from a
    /// face to video, or back.
    pub fn sync_call_video(&mut self) -> bool {
        let board = self.m.call.call.as_ref().and_then(|c| c.video.as_ref()).map(|f| f.snapshot());
        let board = board.unwrap_or_default();
        if board.rev == self.ui.call.video.rev && board.slots.len() == self.ui.call.video.slots.len() {
            return false;
        }
        // The next share starts fitted.
        if stage::stage_slot(&board).is_none() {
            self.ui.call.share_view.reset();
        }
        self.ui.call.video = board;
        true
    }

    /// The window's wake, for the video pumps (`AppSpec::setup`): a feed
    /// already running (a scene's) goes on on its own thread.
    pub fn call_setup(&mut self, wake: rune::Waker) {
        if let Some(feed) = self.m.call.call.as_mut().and_then(|c| c.video.as_mut()) {
            feed.go_threaded(wake.clone());
        }
        if let Some(feed) = self.m.call.prejoin.as_mut().and_then(|p| p.video.as_mut()) {
            feed.go_threaded(wake.clone());
        }
        self.m.call.wake = Some(wake);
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
        JoinTarget::Link(url) if url.contains("/meet/") => "Teams meeting".into(),
        JoinTarget::Link(_) => "Meeting".into(),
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
