use super::*;

/// How large a call reaction is drawn in the picker and over the stage.
const PICKER_FACE: f32 = 24.;
const FLOAT_FACE: f32 = 56.;

/// The private preview's frames are cached under this key (apart from the
/// call's own local preview, whose frames come from the send side).
const PANEL_PREVIEW: usize = usize::MAX - 1;
/// Settings' camera preview's frames are cached under this key.
const SETTINGS_PREVIEW: usize = usize::MAX - 2;

/// What the camera panel shows.
pub(super) enum VideoPanel {
    /// The camera is on: the panel shows the picture the call is sending.
    Sending,
    /// The camera is off: a private look through it, seen by nobody else.
    Preview(crate::call::media::CameraPreview),
}

/// The object ids a 1:1 thread id (`<a>_<b>`, sorted) names.
fn c_ids(pair: &str) -> Vec<String> {
    pair.split('_').map(String::from).collect()
}

/// A call placed to us, ringing: its push, the handle attached to it (rung,
/// awaiting accept or reject), and when the tone last played.
pub(super) struct IncomingRing {
    pub(super) invite: crate::call::IncomingCall,
    pub(super) handle: CallHandle,
    rang_at: std::time::Instant,
}

impl AppRoot {
    /// A meeting link was activated: open the pre-join screen (devices, mute)
    /// rather than joining blind. The actual join is [`Self::join_from_prejoin`].
    /// `name` is the meeting's, when the caller has its event.
    pub(in crate::ui) fn start_call(&mut self, url: &str, name: Option<String>, cx: &mut Context<Self>) {
        match crate::call::Target::parse(url) {
            Ok(target) => self.open_prejoin(url, target, name, cx),
            Err(e) => {
                log::warn!("not a joinable meeting link ({e}): {url}");
                self.status = Some("Can't join: this meeting link isn't in a form the app understands yet.".into());
                cx.notify();
            }
        }
    }

    /// Join from a meeting chat whose call is running: connect to that
    /// call at its conversation URL, with the meeting context the roster
    /// peek's attach returned, as the official client does. Resolving the
    /// link afresh (epconv) would start a second call in the thread and
    /// leave us alone in it. While the call's context is still on its way
    /// (the attach answers within a moment of opening the chat), Join asks
    /// for a retry rather than falling back to a link join. With no live
    /// call at all, the link is joined the ordinary way.
    pub(super) fn start_live_call(&mut self, url: &str, cx: &mut Context<Self>) {
        let Some(live) = self.live_meeting() else {
            return self.start_call(url, None, cx);
        };
        let attached = chat!(self)
            .meeting_peek
            .as_ref()
            .filter(|(id, _)| *id == live.call_id)
            .and_then(|(_, peek)| peek.meeting());
        match (live.conversation_url, attached) {
            (Some(conversation_url), Some(meeting)) => {
                self.open_prejoin(url, crate::call::Target::Live { conversation_url, meeting }, None, cx)
            }
            _ => {
                log::warn!("not joining {url} yet: the running call's meeting context hasn't arrived");
                self.status = Some("Still connecting to the running meeting. Try Join again in a moment.".into());
                cx.notify();
            }
        }
    }

    fn open_prejoin(&mut self, url: &str, target: crate::call::Target, name: Option<String>, cx: &mut Context<Self>) {
        if self.call.is_some() {
            return; // already in a call
        }
        self.settings_camera = None; // the pre-join screen may open the camera
        let name = name.filter(|n| !n.trim().is_empty()).or_else(|| self.call_name(url, &target));
        let mut pre = PreJoin::new(url, target, cx);
        if let Some(name) = name {
            pre.title = name;
        }
        // The preferred devices, when they are here; the picker still
        // offers the others for this one call.
        pre.mic_device = self.prefs.mic_device.as_ref().filter(|d| pre.inputs.iter().any(|i| i.id == d.id)).map(|d| d.id.clone());
        pre.camera_device = self.preferred_camera();
        pre.speaker_device = self.prefs.speaker_device.as_ref().filter(|d| pre.outputs.iter().any(|o| o.id == d.id)).map(|d| d.id.clone());
        if pre.mic_device.is_some() {
            pre.preview = None;
            pre.preview = Some(MicPreview::start(pre.mic_device.clone()));
        }
        pre.background = self.prefs.camera_background.clone();
        if pre.background != crate::call::background::Background::Off {
            // The matting engine takes seconds to load: start it now, not
            // when the camera comes on; the lease keeps it while the screen is up.
            pre.matting = crate::call::background::Matting::warm();
        }
        self.prejoin = Some(pre);
        self.open_call_window(cx);
        self.start_call_tick(cx);
        cx.notify();
    }

    /// What a call is called, as the official client names it: the
    /// calendar event the link is from, else the chat the call is in, else
    /// the person called. `None` when none of them is known here.
    fn call_name(&self, url: &str, target: &crate::call::Target) -> Option<String> {
        let event = self.events.iter().find(|e| e.join_url.as_deref() == Some(url)).map(|e| e.subject.clone());
        let chat = target.thread_id().and_then(|id| self.find_chat(&id)).map(|c| c.title.clone());
        let person = match target {
            crate::call::Target::Mri(mri) => self.names.get(mri.trim_start_matches("8:orgid:")).cloned(),
            _ => None,
        };
        [event, chat, person].into_iter().flatten().find(|n| !n.trim().is_empty())
    }

    /// Repaint ~20×/s while the pre-join or call surface (or Settings' camera
    /// preview) is up, so the level meter, call timer and pictures move.
    /// Stops itself when none is showing.
    pub(super) fn start_call_tick(&mut self, cx: &mut Context<Self>) {
        if self.call_tick_running {
            return;
        }
        self.call_tick_running = true;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(50)).await;
            let keep = this.update(cx, |this, cx| {
                // Settings' preview goes when its page does, or when a call
                // or the pre-join screen wants the camera.
                if this.settings_camera.is_some() && (this.settings_page != Some(SettingsPage::Calls) || !this.settings_camera_allowed()) {
                    this.settings_camera = None;
                }
                // Settings' microphone test goes the same way, and when it
                // has run its course: how it ended stays to be said.
                if let Some(test) = this.mic_test.as_ref() {
                    use crate::call::media::MicTestPhase;
                    let phase = test.phase();
                    if this.settings_page != Some(SettingsPage::Calls) || !this.settings_camera_allowed() {
                        this.mic_test = None;
                        cx.notify();
                    } else if !matches!(phase, MicTestPhase::Recording | MicTestPhase::Playing) {
                        this.mic_test = None;
                        this.mic_test_ended = Some(phase);
                        cx.notify();
                    }
                }
                let alive = this.prejoin.is_some() || this.call.is_some() || this.incoming.is_some() || this.settings_camera.is_some() || this.mic_test.is_some();
                if alive {
                    this.tick_ring();
                    cx.notify();
                } else {
                    this.call_tick_running = false;
                }
                alive
            });
            if !matches!(keep, Ok(true)) {
                break;
            }
        })
        .detach();
    }

    pub(super) fn cancel_prejoin(&mut self, cx: &mut Context<Self>) {
        self.prejoin = None;
        self.close_call_window(cx);
        cx.notify();
    }

    /// A recorder for a call starting now, when Settings asks for one.
    fn recorder_for(&self, title: &str, thread: Option<String>) -> Option<crate::call::record::Recorder> {
        if !self.prefs.record_calls || std::env::var_os("TEAMS_NO_PERSIST").is_some() {
            return None;
        }
        crate::call::record::start(crate::call::record::Request { dir: crate::call::record::dir_for(title), title: title.to_string(), thread, me: self.my_name.clone() })
    }

    /// Join with the choices made on the pre-join screen.
    pub(super) fn join_from_prejoin(&mut self, cx: &mut Context<Self>) {
        let Some(pre) = self.prejoin.take() else { return };
        let target = pre.target.clone();
        self.call_is_meeting = !matches!(target, crate::call::Target::Mri(_));
        // A direct call's chat is the 1:1 conversation; a meeting's thread
        // comes from the call once it is known.
        self.call_chat_direct = match &target {
            crate::call::Target::Mri(mri) => Some(one_on_one_thread_id(&self.my_id, mri.trim_start_matches("8:orgid:"))),
            _ => None,
        };
        self.call_chat_open = false;
        self.call_people_open = false;
        self.call_notes_open = false;
        self.call_notes = None;
        self.call_chat_unseen = 0;
        let media = MediaOptions {
            mic: MicSource::Default,
            mic_device: pre.mic_device.clone(),
            speaker_device: pre.speaker_device.clone(),
            muted: !pre.mic_on,
            recorder: self.recorder_for(&pre.title, target.thread_id()),
            ..MediaOptions::default()
        };
        let camera_source = pre.camera_source();
        drop(pre.preview);
        drop(pre.camera_preview); // waits for the capture thread: the call reopens the device
        let handle = crate::call::join_call(
            self.rt.clone(),
            self.client.tokens().clone(),
            self.my_id.clone(),
            self.my_name.clone(),
            target,
            media,
            Some(self.calling.clone()),
        );
        self.call_camera_source = camera_source;
        self.call_mic_device = pre.mic_device.clone();
        self.call_speaker_device = pre.speaker_device.clone();
        self.call_devices = None;
        if pre.camera_on {
            handle.set_camera(Some((self.call_camera_source.clone(), self.prefs.camera_background.clone())));
        }
        self.call_camera = pre.camera_on;
        self.install_call(handle, pre.title.clone(), !pre.mic_on, cx);
    }

    /// Make `handle` the call the surface shows, and follow it: the time it
    /// connected, and its end, when the call and its window go.
    fn install_call(&mut self, handle: CallHandle, title: String, muted: bool, cx: &mut Context<Self>) {
        let mut state = handle.state_watch();
        let mut roster = handle.roster_watch();
        self.call = Some(handle);
        self.call_muted = muted;
        self.forget_video_images();
        self.call_connected_at = None;
        self.call_title = title;
        self.start_call_tick(cx);
        cx.notify();
        // Track state/roster changes; drop the call when it ends.
        cx.spawn(async move |this, cx| loop {
            let ended = tokio::select! {
                r = state.changed() => r.is_err() || {
                    matches!(*state.borrow(), CallState::Ended | CallState::Failed(_))
                },
                r = roster.changed() => r.is_err(),
            };
            let connected = matches!(*state.borrow(), CallState::Connected);
            if this
                .update(cx, |this, cx| {
                    if connected && this.call_connected_at.is_none() {
                        this.call_connected_at = Some(std::time::Instant::now());
                        if this.call_is_meeting {
                            this.play_call_sound("meeting-join");
                        }
                    }
                    cx.notify();
                })
                .is_err()
            {
                break;
            }
            if ended {
                let failure = match &*state.borrow() {
                    CallState::Failed(e) => Some(e.clone()),
                    _ => None,
                };
                let _ = this.update(cx, |this, cx| {
                    // A failure is said where the user is looking, the call
                    // window being about to close with it.
                    if let Some(e) = failure {
                        this.status = Some(format!("Call failed: {e}"));
                    }
                    // Ended from the other side (Leave already played ours).
                    if this.call.is_some() {
                        this.play_call_sound("call-ended");
                    }
                    this.call = None;
                    this.call_connected_at = None;
                    this.close_call_window(cx);
                    cx.notify();
                });
                break;
            }
        })
        .detach();
    }

    /// Start taking calls placed to us: each push becomes a ringing call
    /// (attached and reported ringing at once) until answered or declined.
    pub(super) fn watch_incoming_calls(&mut self, cx: &mut Context<Self>) {
        let mut rx = self.calling.watch_incoming(&self.rt, self.client.tokens().clone());
        cx.spawn(async move |this, cx| {
            while let Some(invite) = rx.recv().await {
                if this.update(cx, |this, cx| this.on_incoming_call(invite, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// A call placed to us: ring, unless a call is already up or ringing
    /// (the service keeps ringing our other clients).
    fn on_incoming_call(&mut self, invite: crate::call::IncomingCall, cx: &mut Context<Self>) {
        if self.call.is_some() || self.incoming.is_some() {
            log::info!("incoming call from {} while busy; not ringing here", invite.caller_name);
            return;
        }
        let media = MediaOptions {
            mic: MicSource::Default,
            mic_device: self.call_mic_device.clone(),
            speaker_device: self.call_speaker_device.clone(),
            muted: false,
            recorder: self.recorder_for(&invite.caller_name, None),
            ..MediaOptions::default()
        };
        let handle = crate::call::join_call(
            self.rt.clone(),
            self.client.tokens().clone(),
            self.my_id.clone(),
            self.my_name.clone(),
            crate::call::Target::Incoming(Box::new(invite.clone())),
            media,
            Some(self.calling.clone()),
        );
        let mut state = handle.state_watch();
        let call_id = invite.call_id.clone();
        self.play_call_sound("ring");
        self.incoming = Some(IncomingRing { invite, handle, rang_at: std::time::Instant::now() });
        self.start_call_tick(cx);
        cx.notify();
        // The caller gave up, or the attach failed: the ring stops.
        cx.spawn(async move |this, cx| loop {
            if state.changed().await.is_err() {
                break;
            }
            let over = matches!(*state.borrow(), CallState::Ended | CallState::Failed(_));
            if over {
                let _ = this.update(cx, |this, cx| {
                    if this.incoming.as_ref().is_some_and(|r| r.invite.call_id == call_id) {
                        this.incoming = None;
                        cx.notify();
                    }
                });
                break;
            }
        })
        .detach();
    }

    /// Answer the ringing call: it becomes the call the surface shows.
    pub(super) fn accept_incoming(&mut self, cx: &mut Context<Self>) {
        let Some(ring) = self.incoming.take() else { return };
        ring.handle.accept();
        self.call_is_meeting = false;
        self.call_chat_direct = Some(one_on_one_thread_id(&self.my_id, ring.invite.caller_mri.trim_start_matches("8:orgid:")));
        self.call_chat_open = false;
        self.call_people_open = false;
        self.call_notes_open = false;
        self.call_notes = None;
        self.call_chat_unseen = 0;
        self.call_camera = false;
        self.call_video_panel = None;
        self.install_call(ring.handle, ring.invite.caller_name.clone(), false, cx);
        self.open_call_window(cx);
    }

    /// Decline the ringing call.
    pub(super) fn decline_incoming(&mut self, cx: &mut Context<Self>) {
        if let Some(ring) = self.incoming.take() {
            ring.handle.reject();
        }
        cx.notify();
    }

    /// Ring again once the tone has played out, while the call rings.
    pub(super) fn tick_ring(&mut self) {
        let Some(ring) = self.incoming.as_mut() else { return };
        let tone = self.call_sounds.get("ring").map(|s| s.duration()).unwrap_or(Duration::from_secs(3));
        if ring.rang_at.elapsed() >= tone + Duration::from_millis(600) {
            ring.rang_at = std::time::Instant::now();
            self.play_call_sound("ring");
        }
    }

    /// The ringing card at the top of the main window: who is calling, and
    /// Accept and Decline.
    pub(super) fn render_incoming_call(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let ring = self.incoming.as_ref()?;
        let t = Theme::current(cx);
        let caller_id = ring.invite.caller_mri.trim_start_matches("8:orgid:").to_string();
        let name = ring.invite.caller_name.clone();
        let button = |id: &'static str, label: &str, bg: gpui::Hsla, icon_name: &'static str| {
            h_flex()
                .id(id)
                .h(px(34.))
                .px(px(14.))
                .gap(px(8.))
                .items_center()
                .rounded(px(17.))
                .bg(bg)
                .text_color(gpui::white())
                .text_size(px(13.))
                .font_weight(FontWeight::SEMIBOLD)
                .cursor_pointer()
                .hover(|d| d.opacity(0.9))
                .active(|d| d.opacity(0.7))
                .child(icon(icon_name, 14., gpui::white()))
                .child(label.to_string())
        };
        Some(
            div()
                .absolute()
                .top(px(14.))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    t.glass(h_flex())
                        .occlude()
                        .rounded(px(14.))
                        .px(px(16.))
                        .py(px(12.))
                        .gap(px(14.))
                        .items_center()
                        .child(self.look().avatar_el(&self.shown_name(&name), &caller_id, Some(&caller_id), 44.))
                        .child(
                            v_flex()
                                .gap(px(2.))
                                .child(div().text_size(px(12.)).text_color(t.text_tertiary).child("Incoming call"))
                                .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child(self.name_el(&name))),
                        )
                        .child(
                            h_flex()
                                .ml(px(8.))
                                .gap(px(8.))
                                .child(button("incoming-decline", "Decline", gpui::rgb(0xd13438).into(), "phone-off").on_click(cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.decline_incoming(cx);
                                })))
                                .child(button("incoming-accept", "Accept", gpui::rgb(0x2e9e5b).into(), "phone").on_click(cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.accept_incoming(cx);
                                }))),
                        ),
                )
                .into_any_element(),
        )
    }

    /// The people palette, narrowed to adding someone to the call: it lives
    /// in the main window, which comes forward.
    fn open_add_to_call(&mut self, cx: &mut Context<Self>) {
        self.search_open = true;
        self.search_mode = SearchMode::AddToCall;
        self.search_query.clear();
        self.people_results.clear();
        self.search_ix = 0;
        self.search_focus_pending = true;
        let _ = self.window_handle.update(cx, |_, window, _| window.activate_window());
        cx.notify();
    }

    /// Bring `person` into the call, as the web client does: a group chat
    /// for everyone in it (made now for a 1:1 call, or the one the call
    /// already moved onto) and the add on the call itself.
    pub(super) fn add_to_call(&mut self, person: Person, cx: &mut Context<Self>) {
        let Some(handle) = self.call.as_ref() else { return };
        let me = format!("8:orgid:{}", self.my_id);
        let mut members: Vec<String> = handle
            .roster()
            .iter()
            .filter(|p| p.active && p.id != me)
            .map(|p| p.id.trim_start_matches("8:orgid:").to_string())
            .collect();
        // A 1:1 call's chat is the pair's; a group thread carries the call
        // once it has more people.
        let group = self.call_chat_conv().filter(|c| c.ends_with("@thread.v2"));
        if members.is_empty() {
            if let Some(other) = self.call_chat_direct.as_deref().and_then(|c| c.strip_prefix("19:")).and_then(|c| c.split('@').next()) {
                members.extend(c_ids(other).into_iter().filter(|id| *id != self.my_id));
            }
        }
        let client = self.client.clone();
        let mut all = vec![self.my_id.clone()];
        all.extend(members.iter().cloned());
        all.push(person.object_id.clone());
        let added = person.object_id.clone();
        let name = person.display_name.clone();
        let pane = self.pane;
        self.status = Some(format!("Adding {name} to the call…"));
        cx.notify();
        self.spawn_api(
            cx,
            async move {
                match group {
                    Some(thread) => {
                        client.add_members(&thread, std::slice::from_ref(&added), 0).await?;
                        Ok(thread)
                    }
                    None => client.create_group_chat(&all).await,
                }
            },
            move |this, result, cx| match this.entered(pane, result) {
                Ok(thread) => {
                    if let Some(handle) = this.call.as_ref() {
                        handle.add_participant(format!("8:orgid:{}", person.object_id), thread.clone());
                    }
                    this.call_chat_direct = Some(thread);
                    this.status = None;
                    cx.notify();
                }
                Err(e) => {
                    log::warn!("adding {name} to the call: {e:#}");
                    this.status = Some(format!("Couldn't add {name}: {e}"));
                    cx.notify();
                }
            },
        );
    }

    /// The participants pane, in the chat's slot beside the stage.
    pub(super) fn toggle_call_people(&mut self, cx: &mut Context<Self>) {
        self.call_people_open = !self.call_people_open;
        if self.call_people_open {
            self.call_chat_open = false;
            self.call_notes_open = false;
        }
        cx.notify();
    }

    /// Everyone in the call: face, name, and whether their microphone is
    /// off, as the official client's participants pane lists them.
    fn render_call_people_panel(&self, roster: &[crate::call::CallParticipant], me_id: &str, t: Theme, cx: &mut Context<Self>) -> AnyElement {
        let hover_bg = t.overlay;
        let mut people: Vec<&crate::call::CallParticipant> = roster.iter().filter(|p| p.active).collect();
        people.sort_by_key(|p| (p.id != me_id, p.name.to_lowercase()));
        let in_roster = people.iter().any(|p| p.id == me_id);
        let count = people.len() + usize::from(!in_roster);
        let row = |id: String, name: String, is_me: bool, muted: bool, cx: &mut Context<Self>| {
            let user_id = id.strip_prefix("8:orgid:").map(String::from);
            h_flex()
                .px(px(14.))
                .py(px(6.))
                .gap(px(10.))
                .items_center()
                .child(self.avatar_el(&self.shown_name(&name), &id, user_id.as_deref(), 32., cx))
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(px(4.))
                        .items_center()
                        .text_size(px(13.))
                        .text_color(t.text)
                        .child(div().min_w_0().map(|d| self.name_clip(d)).child(self.name_el(&name)))
                        .when(is_me, |d| d.child(div().flex_none().text_color(t.text_secondary).child("(You)"))),
                )
                .child(icon(if muted { "mic-off" } else { "mic" }, 14., if muted { t.danger } else { t.text_tertiary }))
        };
        let mut list = v_flex().py(px(6.));
        // Bring someone in (a direct call: it moves onto a group chat).
        if !self.call_is_meeting {
            list = list.child(
                h_flex()
                    .id("call-add-people")
                    .mx(px(8.))
                    .px(px(6.))
                    .py(px(6.))
                    .gap(px(10.))
                    .items_center()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(move |d| d.bg(hover_bg))
                    .active(|d| d.opacity(0.65))
                    .child(div().size(px(32.)).rounded_full().bg(t.inset).flex().items_center().justify_center().child(icon("circle-plus", 16., t.text_secondary)))
                    .child(div().text_size(px(13.)).text_color(t.text).child("Add people"))
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.open_add_to_call(cx);
                    })),
            );
        }
        list = list.child(div().px(px(14.)).py(px(6.)).text_size(px(12.)).text_color(t.text_tertiary).child(format!("In this meeting ({count})")));
        if !in_roster {
            list = list.child(row(format!("8:orgid:{}", self.my_id), self.my_name.clone(), true, self.call_muted, cx));
        }
        for p in people {
            let is_me = p.id == me_id;
            list = list.child(row(p.id.clone(), p.name.clone(), is_me, if is_me { self.call_muted } else { p.muted }, cx));
        }
        v_flex()
            .w(px(self.prefs.call_panel_w))
            .flex_none()
            .h_full()
            .border_l_1()
            .border_color(t.border)
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .px(px(14.))
                    .h(px(40.))
                    .border_b_1()
                    .border_color(t.border)
                    .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).child("Participants"))
                    .child(
                        div()
                            .id("call-people-close")
                            .p(px(4.))
                            .rounded(px(6.))
                            .cursor_pointer()
                            .hover(move |d| d.bg(hover_bg))
                            .child(icon("x", 14., t.text_secondary))
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_call_people(cx))),
                    ),
            )
            .child(div().id("call-people-scroll").flex_1().min_h_0().overflow_y_scroll().child(list))
            .into_any_element()
    }

    /// Leave the active call and hide the surface.
    pub(super) fn end_call(&mut self, cx: &mut Context<Self>) {
        if let Some(call) = self.call.take() {
            call.leave();
            // The web client's leaving sound: the meeting's, or a call's end.
            self.play_call_sound(if self.call_is_meeting { "meeting-leave" } else { "call-ended" });
        }
        self.call_connected_at = None;
        self.call_camera = false;
        self.call_video_panel = None;
        self.call_camera_menu = false;
        self.call_sharing = false;
        self.call_share_requested = None;
        self.call_devices = None;
        self.call_chat_open = false;
        self.call_people_open = false;
        self.call_notes_open = false;
        self.call_notes = None;
        self.call_chat_direct = None;
        self.call_chat_unseen = 0;
        // The meeting chat's unsent text stays with that chat.
        let prev = self.pane;
        self.enter(Pane::Meeting);
        self.note_draft(cx);
        self.stash_staged();
        self.enter(prev);
        self.panes[Pane::Meeting as usize].close();
        self.share_view.reset();
        self.forget_video_images();
        self.close_call_window(cx);
        cx.notify();
    }

    /// Toggle the camera on the active call (first camera for now).
    pub(super) fn toggle_camera(&mut self, cx: &mut Context<Self>) {
        if self.call.is_none() {
            return;
        }
        self.call_camera = !self.call_camera;
        self.settings_camera = None; // the call takes the camera from Settings' preview
        // The panel, when open, follows the camera: the private preview
        // gives the device up before the call opens it (its drop waits for
        // the capture thread), and takes it back when the camera goes off.
        if self.call_video_panel.is_some() {
            self.call_video_panel = Some(if self.call_camera { VideoPanel::Sending } else { self.start_panel_preview() });
        }
        if let Some(call) = &self.call {
            call.set_camera(self.call_camera.then(|| (self.call_camera_source.clone(), self.prefs.camera_background.clone())));
        }
        if !self.call_camera {
            self.forget_video_image(LOCAL_PREVIEW);
        }
        cx.notify();
    }

    /// A private preview of the call's camera, under the chosen background.
    fn start_panel_preview(&mut self) -> VideoPanel {
        self.forget_video_image(PANEL_PREVIEW);
        VideoPanel::Preview(crate::call::media::CameraPreview::start(self.call_camera_source.clone(), self.prefs.camera_background.clone()))
    }

    /// Show or hide the camera preview at the top of the camera menu (its
    /// "Preview camera"). With the camera off it is a private look through
    /// it, so you can check how you look and what is behind you before
    /// anyone else sees it. The menu stays open either way.
    pub(super) fn toggle_video_panel(&mut self, cx: &mut Context<Self>) {
        if self.call.is_none() {
            return;
        }
        self.call_video_panel = match self.call_video_panel.take() {
            Some(_) => None,
            None => Some(if self.call_camera { VideoPanel::Sending } else { self.start_panel_preview() }),
        };
        self.keep_picking = false;
        cx.notify();
    }

    /// Open or close the camera chevron's menu; the preview in it closes
    /// with it.
    pub(super) fn toggle_camera_menu(&mut self, cx: &mut Context<Self>) {
        self.call_camera_menu = !self.call_camera_menu;
        self.call_video_panel = None;
        self.keep_picking = false;
        if self.call_camera_menu {
            self.call_devices = None;
            self.call_reactions_open = false;
        }
        cx.notify();
    }

    /// The camera chevron's menu: the preview when it is shown, the
    /// background choices, and the preview's switch. Picking a background
    /// keeps the menu open, so the change can be watched and another tried.
    fn render_camera_menu(&mut self, t: Theme, cx: &mut Context<Self>) -> AnyElement {
        let preview = self.call_video_panel.is_some().then(|| self.render_video_panel(t, cx));
        let row = |id: SharedString, lead: AnyElement, name: String, t: Theme| {
            h_flex()
                .id(id)
                .h(px(30.))
                .px(px(10.))
                .gap(px(8.))
                .items_center()
                .rounded(px(6.))
                .cursor_pointer()
                .hover(move |d| d.bg(t.overlay))
                .child(div().w(px(14.)).flex_none().child(lead))
                .child(div().flex_1().min_w_0().text_size(px(13.)).text_color(t.text).whitespace_nowrap().text_ellipsis().overflow_hidden().child(name))
        };
        let selected = Self::background_entry_id(&self.prefs.camera_background);
        let mut col = v_flex().gap(px(1.)).child(
            div().px(px(10.)).pt(px(8.)).pb(px(4.)).text_size(px(11.)).text_color(t.text_tertiary).child("Background"),
        );
        let mut list: Vec<(Option<String>, String)> = vec![(None, "None".into())];
        list.extend(self.background_entries().iter().map(|d| (Some(d.id.clone()), d.name.clone())));
        for (id, name) in list {
            let is_sel = id.as_deref() == selected.as_deref();
            let id_for_click = id.clone();
            let check = if is_sel { icon("check", 14., t.accent).into_any_element() } else { div().into_any_element() };
            col = col.child(row(SharedString::from(format!("call-video-bg-{}", id.unwrap_or_default())), check, name, t).on_click(cx.listener(
                move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.choose_background_entry(id_for_click.clone(), window, cx);
                },
            )));
        }
        if self.keep_offered() {
            col = col.child(row("call-video-keep".into(), icon("circle-plus", 14., if self.keep_picking { t.accent } else { t.text_secondary }).into_any_element(), self.keep_label().into(), t).on_click(cx.listener(
                |this, _, _, cx| {
                    cx.stop_propagation();
                    // The click is made in the preview: it opens for it.
                    if this.call_video_panel.is_none() {
                        this.toggle_video_panel(cx);
                    }
                    this.keep_pick(cx);
                },
            )));
            if self.keep_clicks() > 0 {
                col = col.child(row("call-video-keep-clear".into(), icon("x", 14., t.text_secondary).into_any_element(), "Keep only me".into(), t).on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.keep_forget(cx);
                })));
            }
        }
        col = col.child(div().h(px(1.)).my(px(4.)).mx(px(6.)).bg(t.border)).child(
            row(
                "call-video-preview".into(),
                icon(if preview.is_some() { "video-off" } else { "video" }, 14., t.text_secondary).into_any_element(),
                if preview.is_some() { "Hide preview" } else { "Preview camera" }.into(),
                t,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.toggle_video_panel(cx);
            })),
        );
        v_flex()
            .id("call-camera-menu")
            .w(px(if preview.is_some() { 360. } else { 260. }))
            .p(px(6.))
            .rounded(px(10.))
            .bg(t.raised)
            .border_1()
            .border_color(t.border_strong)
            .shadow_lg()
            .occlude()
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(|_, _, cx| cx.stop_propagation())
            .children(preview)
            .child(col)
            .into_any_element()
    }

    /// A group of bar buttons on one rounded surface.
    fn bar_pill(t: Theme) -> gpui::Div {
        h_flex().h(px(44.)).p(px(4.)).gap(px(2.)).items_center().rounded(px(10.)).bg(t.overlay)
    }

    /// A bar button: an icon with a tooltip. `danger` draws it as the muted
    /// mic (red on its own red tint), `active` as a switched-on state.
    fn bar_button(id: &'static str, icon_name: &'static str, tip: &'static str, danger: bool, active: bool, t: Theme) -> gpui::Stateful<gpui::Div> {
        let (bg, fg) = if danger {
            (t.danger.opacity(0.22), t.danger)
        } else if active {
            (t.accent, gpui::white())
        } else {
            (gpui::transparent_black(), t.text)
        };
        div()
            .id(id)
            .a11y_button(tip)
            .w(px(44.))
            .h(px(36.))
            .rounded(px(8.))
            .bg(bg)
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(move |d| d.bg(if danger { t.danger.opacity(0.3) } else if active { t.accent.opacity(0.85) } else { t.overlay_strong }))
            .tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(tip).build(window, cx))
            .child(icon(icon_name, 18., fg))
    }

    /// The chevron beside a bar button, opening its menu.
    fn bar_chevron(id: &'static str, tip: &'static str, open: bool, danger: bool, t: Theme) -> gpui::Stateful<gpui::Div> {
        div()
            .id(id)
            .a11y_fold(tip, open)
            .w(px(22.))
            .h(px(36.))
            .rounded(px(8.))
            .bg(if open { t.overlay_strong } else { gpui::transparent_black() })
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(move |d| d.bg(t.overlay_strong))
            .tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(tip).build(window, cx))
            .child(icon(if open { "chevron-up" } else { "chevron-down" }, 13., if danger { t.danger } else { t.text_secondary }))
    }

    /// The side panels' switches, a pill at the bar's right end: people
    /// (with the count), the notes (a meeting's), the chat (with what
    /// arrived while it was closed); the open panel's is lit.
    fn render_panel_switches(&self, count: usize, t: Theme, cx: &mut Context<Self>) -> AnyElement {
        let people_open = self.call_people_open;
        let notes_open = self.call_notes_open;
        let chat_open = self.call_chat_open;
        let unseen = self.call_chat_unseen;
        let has_chat = self.call_chat_conv().is_some();
        Self::bar_pill(t)
            .child(
                Self::bar_button("call-people-count", "users", "People", false, people_open, t)
                    .w_auto()
                    .px(px(10.))
                    .gap(px(5.))
                    .child(div().text_size(px(13.)).text_color(if people_open { gpui::white() } else { t.text }).child(format!("{count}")))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_call_people(cx))),
            )
            .when(self.call_is_meeting, |row| {
                row.child(
                    Self::bar_button("call-notes", "notebook-pen", "Notes", false, notes_open, t)
                        .when(!has_chat, |b| b.opacity(0.4))
                        .when(has_chat, |b| b.on_click(cx.listener(|this, _, _, cx| this.toggle_call_notes(cx)))),
                )
            })
            .child(
                div()
                    .relative()
                    .child(
                        Self::bar_button("call-chat", "message-square", "Chat", false, chat_open, t)
                            .when(!has_chat, |b| b.opacity(0.4))
                            .when(has_chat, |b| b.on_click(cx.listener(|this, _, _, cx| this.toggle_call_chat(cx)))),
                    )
                    .when(!chat_open && unseen > 0, |d| {
                        d.child(
                            div()
                                .absolute()
                                .top(px(-3.))
                                .right(px(-4.))
                                .min_w(px(16.))
                                .h(px(16.))
                                .px(px(4.))
                                .rounded_full()
                                .bg(t.danger)
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(10.))
                                .text_color(gpui::white())
                                .child(format!("{unseen}")),
                        )
                    }),
            )
            .into_any_element()
    }

    /// The camera preview at the top of the camera menu: the picture and
    /// the camera switch.
    fn render_video_panel(&mut self, t: Theme, cx: &mut Context<Self>) -> AnyElement {
        let sending = self.call_camera;
        let frame = match &self.call_video_panel {
            Some(VideoPanel::Preview(preview)) => preview.frame().map(|f| (PANEL_PREVIEW, f)),
            Some(VideoPanel::Sending) => self.call.as_ref().and_then(|c| c.video_frames().into_iter().find(|(slot, _)| *slot == LOCAL_PREVIEW)),
            None => None,
        };
        let size = frame.as_ref().map(|(_, f)| (f.width, f.height));
        let img = frame.map(|(slot, f)| self.video_image(slot, &f));
        let background = self.prefs.camera_background.clone();
        let keep = self.keep_layer(size, t, cx);
        v_flex()
            .id("call-video-panel")
            .gap(px(6.))
            .pb(px(4.))
            .child(
                div()
                    .w_full()
                    .h(px(195.))
                    .rounded(px(8.))
                    .overflow_hidden()
                    .relative()
                    .bg(t.canvas)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(match img {
                        Some(img) => gpui::img(img).size_full().object_fit(gpui::ObjectFit::Cover).into_any_element(),
                        None => div().text_size(px(12.)).text_color(t.text_tertiary).child("Starting the camera…").into_any_element(),
                    })
                    .children(self.background_status_pill(&background, t))
                    .children(keep)
                    .when(!sending, |d| {
                        d.child(
                            div()
                                .absolute()
                                .top(px(8.))
                                .left(px(8.))
                                .px(px(8.))
                                .py(px(3.))
                                .rounded(px(6.))
                                .bg(gpui::black().opacity(0.6))
                                .text_size(px(11.))
                                .text_color(gpui::white())
                                .child("Preview: only you can see this"),
                        )
                    }),
            )
            .child(
                div()
                    .id("call-video-switch")
                    .mt(px(2.))
                    .h(px(34.))
                    .rounded(px(8.))
                    .bg(if sending { t.overlay_strong } else { t.accent })
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|d| d.opacity(0.85))
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if sending { t.text } else { gpui::white() })
                    .child(if sending { "Turn camera off" } else { "Turn camera on" })
                    .on_click(cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.toggle_camera(cx);
                    })),
            )
            .into_any_element()
    }

    /// Open/close the in-call device popover (lists refreshed on open).
    /// The reactions a call offers, as the official client's bar lists them.
    pub(super) const CALL_REACTIONS: [&'static str; 5] = ["like", "heart", "laugh", "surprised", "applause"];

    pub(super) fn toggle_call_reactions(&mut self, cx: &mut Context<Self>) {
        self.call_reactions_open = !self.call_reactions_open;
        if self.call_reactions_open {
            self.fetch_call_reaction_anims(cx);
            self.call_devices = None;
            self.call_video_panel = None;
            self.call_camera_menu = false;
        }
        cx.notify();
    }

    /// Send a reaction on the call, and show it over the stage for a moment.
    pub(super) fn react_on_call(&mut self, name: &str, cx: &mut Context<Self>) {
        if let Some(call) = &self.call {
            call.react(name);
        }
        self.call_reaction_sent = Some((name.to_string(), std::time::Instant::now()));
        self.call_reactions_open = false;
        cx.notify();
    }

    /// The CDN strip a call reaction is drawn from at `size`: its 50 px
    /// frames in the picker, its 100 px ones floated over the stage, sharp
    /// at twice the scale.
    fn call_reaction_strip(size: f32) -> &'static str {
        if size <= 25. { "50_anim_f" } else { "100_anim_f" }
    }

    /// A call reaction's face, animated as the official client's are once
    /// its strip is in, the still picture until then.
    fn call_reaction_face(&self, name: &str, size: f32) -> AnyElement {
        let key = format!("{name}@{}", Self::call_reaction_strip(size));
        match self.call_reaction_anims.get(&key) {
            // gpui steps an image's frames only when the element has an id.
            Some(Some(anim)) => gpui::img(gpui::ImageSource::Render(anim.clone())).id(SharedString::from(format!("call-reaction-{key}"))).size(px(size)).into_any_element(),
            _ => self.reaction_face(name, size),
        }
    }

    /// Load the call reactions' animations, for the picker and the float,
    /// once each: the strip from the disk cache, else from the CDN.
    fn fetch_call_reaction_anims(&mut self, cx: &mut Context<Self>) {
        for strip in [Self::call_reaction_strip(PICKER_FACE), Self::call_reaction_strip(FLOAT_FACE)] {
            for name in Self::CALL_REACTIONS {
                let key = format!("{name}@{strip}");
                if self.call_reaction_anims.contains_key(&key) {
                    continue;
                }
                self.call_reaction_anims.insert(key.clone(), None);
                let url = super::html::emoticon_asset_url(&reaction_art_key(name), strip);
                let cache_key = format!("callreact-{key}");
                let client = self.client.clone();
                self.spawn_api(
                    cx,
                    async move {
                        if let Some(cached) = store::load_image(&cache_key) {
                            return emoji_strip_to_frames(&cached);
                        }
                        let fetched = client.fetch_public(&url).await?;
                        let anim = emoji_strip_to_frames(&fetched)?;
                        store::save_image(&cache_key, &fetched);
                        Ok(anim)
                    },
                    move |this, result, cx| match result {
                        Ok(anim) => {
                            this.call_reaction_anims.insert(key, Some(anim));
                            cx.notify();
                        }
                        Err(e) => {
                            // Tried again the next time the picker opens.
                            log::warn!("call reaction animation {key}: {e:#}");
                            this.call_reaction_anims.remove(&key);
                        }
                    },
                );
            }
        }
    }

    /// The reactions picker: the faces in a row over the button.
    fn render_call_reactions(&self, t: Theme, cx: &mut Context<Self>) -> AnyElement {
        let mut row = h_flex().p(px(6.)).gap(px(4.));
        for name in Self::CALL_REACTIONS {
            let hover_bg = t.overlay;
            row = row.child(
                div()
                    .id(SharedString::from(format!("call-react-{name}")))
                    .size(px(40.))
                    .rounded(px(8.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(move |d| d.bg(hover_bg))
                    .active(|d| d.opacity(0.65))
                    .child(self.call_reaction_face(name, PICKER_FACE))
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.react_on_call(name, cx);
                    })),
            );
        }
        t.glass(row).rounded(px(12.)).occlude().into_any_element()
    }

    pub(super) fn toggle_call_devices(&mut self, cx: &mut Context<Self>) {
        self.call_devices = match self.call_devices {
            Some(_) => None,
            None => {
                self.call_video_panel = None;
                self.call_camera_menu = false;
                self.call_reactions_open = false;
                let (inputs, outputs) = list_devices();
                Some(CallDevices { inputs, outputs })
            }
        };
        cx.notify();
    }

    /// Whether Settings may open the camera: no call or pre-join screen
    /// has it.
    pub(in crate::ui) fn settings_camera_allowed(&self) -> bool {
        self.call.is_none() && self.prejoin.is_none()
    }

    /// The camera chosen in settings, where it is plugged in: its index
    /// now (a camera's index changes between boots; its name doesn't).
    pub(super) fn preferred_camera(&self) -> Option<u32> {
        let name = self.prefs.camera_device.as_ref()?;
        crate::call::media::list_cameras().into_iter().find(|camera| camera.name == *name).map(|camera| camera.index)
    }

    /// Start Settings' test of the microphone and speaker chosen there
    /// (five seconds heard, then played back), or stop the one running.
    pub(in crate::ui) fn toggle_mic_test(&mut self, cx: &mut Context<Self>) {
        self.mic_test_ended = None;
        if self.mic_test.take().is_none() && self.settings_camera_allowed() {
            let id = |device: &Option<PreferredDevice>| device.as_ref().map(|d| d.id.clone());
            self.mic_test = Some(crate::call::media::MicTest::start(id(&self.prefs.mic_device), id(&self.prefs.speaker_device)));
            self.start_call_tick(cx);
        }
        cx.notify();
    }

    /// Start or stop Settings' camera preview, under the chosen background.
    pub(in crate::ui) fn toggle_settings_camera(&mut self, cx: &mut Context<Self>) {
        self.keep_picking = false;
        if self.settings_camera.take().is_none() && self.settings_camera_allowed() {
            self.forget_video_image(SETTINGS_PREVIEW);
            self.settings_camera = Some(crate::call::media::CameraPreview::start(super::camera_source_for(self.preferred_camera()), self.prefs.camera_background.clone()));
            self.start_call_tick(cx);
        }
        cx.notify();
    }

    /// The size of Settings' preview's picture, while it has one.
    pub(in crate::ui) fn settings_camera_size(&self) -> Option<(u32, u32)> {
        let frame = self.settings_camera.as_ref()?.frame()?;
        Some((frame.width, frame.height))
    }

    /// Settings' preview's latest picture, while it is on and has one.
    pub(in crate::ui) fn settings_camera_image(&mut self) -> Option<Arc<gpui::RenderImage>> {
        let frame = self.settings_camera.as_ref()?.frame()?;
        Some(self.video_image(SETTINGS_PREVIEW, &frame))
    }

    /// The picture that is, or was last, the camera's background.
    pub(in crate::ui) fn background_picture(&self) -> Option<std::path::PathBuf> {
        match &self.prefs.camera_background {
            crate::call::background::Background::Image(path) => Some(path.clone()),
            _ => self.prefs.camera_picture.clone(),
        }
    }

    /// The background picker's entries, as device entries: blur, the
    /// picture in use or last used, and a way to choose another.
    pub(in crate::ui) fn background_entries(&self) -> Vec<AudioDevice> {
        use crate::call::background::Background;
        let mut entries = vec![AudioDevice { id: "blur".into(), name: "Blur".into() }];
        let picture = self.background_picture();
        if let Some(path) = &picture {
            entries.push(AudioDevice { id: format!("image:{}", path.display()), name: Background::Image(path.clone()).label() });
        }
        entries.push(AudioDevice { id: "pick".into(), name: if picture.is_some() { "Choose another picture…" } else { "Choose a picture…" }.into() });
        entries
    }

    /// The entry id a background is shown selected by (`None` for off).
    pub(in crate::ui) fn background_entry_id(background: &crate::call::background::Background) -> Option<String> {
        use crate::call::background::Background;
        match background {
            Background::Off => None,
            Background::Blur => Some("blur".into()),
            Background::Image(path) => Some(format!("image:{}", path.display())),
        }
    }

    /// A background entry picked (on the pre-join screen or in a call).
    pub(in crate::ui) fn choose_background_entry(&mut self, id: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        use crate::call::background::Background;
        match id.as_deref() {
            None => self.set_camera_background(Background::Off, cx),
            Some("blur") => self.set_camera_background(Background::Blur, cx),
            Some("pick") => self.pick_background_image(window, cx),
            Some(image) => match image.strip_prefix("image:").map(std::path::Path::new) {
                Some(path) if path.is_file() => self.set_camera_background(Background::Image(path.into()), cx),
                // The picture kept from last time has gone: another is chosen.
                Some(path) => {
                    log::info!("background: {} is no longer there; asking for another picture", path.display());
                    self.pick_background_image(window, cx);
                }
                None => {}
            },
        }
    }

    /// Keep the background choice, and put it on the camera wherever it is
    /// running: the pre-join preview, Settings', or the call.
    pub(super) fn set_camera_background(&mut self, background: crate::call::background::Background, cx: &mut Context<Self>) {
        if background != crate::call::background::Background::Off {
            // The weights (and an NVIDIA runtime) come first, under their terms.
            let plan = crate::call::background::Plan::for_this_machine();
            if !plan.ready() {
                self.offer_matting_setup(plan, background, cx);
                return;
            }
        }
        if let crate::call::background::Background::Image(path) = &background {
            self.prefs.camera_picture = Some(path.clone());
        }
        self.prefs.camera_background = background.clone();
        self.prefs.save();
        // The running camera takes the change as it is; nothing reopens.
        if let Some(p) = &mut self.prejoin {
            p.background = background.clone();
            if let Some(preview) = &p.camera_preview {
                preview.set_background(background.clone());
            }
        }
        if let Some(VideoPanel::Preview(preview)) = &self.call_video_panel {
            preview.set_background(background.clone());
        }
        if let Some(preview) = &self.settings_camera {
            preview.set_background(background.clone());
        }
        if let Some(call) = &self.call {
            call.set_background(background.clone());
        }
        cx.notify();
    }

    /// The desktop's file picker for a background picture.
    fn pick_background_image(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(gpui::PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Choose".into()) });
        cx.spawn_in(window, async move |this, cx| {
            let path = match picked.await {
                Ok(Ok(Some(paths))) => paths.into_iter().next(),
                _ => None,
            };
            if let Some(path) = path {
                let _ = this.update(cx, |this, cx| this.set_camera_background(crate::call::background::Background::Image(path), cx));
            }
        })
        .detach();
        cx.notify();
    }

    /// A word over the camera tile while the background's model loads (the
    /// room alone goes out until then), or when it has failed.
    pub(in crate::ui) fn background_status_pill(&self, background: &crate::call::background::Background, t: Theme) -> Option<AnyElement> {
        use crate::call::background::{matting_status, Background, MattingStatus};
        if *background == Background::Off {
            return None;
        }
        let (text, colour) = match matting_status() {
            MattingStatus::Loading => ("Setting up the background…", t.text),
            MattingStatus::Failed => ("Background unavailable", t.danger),
            MattingStatus::Off | MattingStatus::Ready => return None,
        };
        Some(
            div()
                .absolute()
                .bottom(px(8.))
                .left(px(8.))
                .px(px(8.))
                .py(px(3.))
                .rounded(px(6.))
                .bg(t.overlay_strong)
                .text_size(px(11.))
                .text_color(colour)
                .child(text)
                .into_any_element(),
        )
    }

    /// Switch a device mid-call and close the popover.
    pub(super) fn pick_call_device(&mut self, which: DevicePicker, id: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        match which {
            DevicePicker::Mic => self.call_mic_device = id,
            DevicePicker::Speaker => self.call_speaker_device = id,
            DevicePicker::Camera => {}
            DevicePicker::Background => {
                self.call_devices = None;
                self.choose_background_entry(id, window, cx);
                return;
            }
        }
        if let Some(call) = &self.call {
            call.set_devices(self.call_mic_device.clone(), self.call_speaker_device.clone());
        }
        self.call_devices = None;
        cx.notify();
    }

    /// The mic chevron's menu: mic and speaker lists, current one checked.
    pub(super) fn render_call_devices(&self, devices: &CallDevices, t: Theme, cx: &mut Context<Self>) -> AnyElement {
        let section = |which: DevicePicker, title: &'static str, none: &'static str, list: &[AudioDevice], selected: Option<&str>, cx: &mut Context<Self>| {
            let mut col = v_flex().gap(px(1.)).child(
                div().px(px(10.)).pt(px(8.)).pb(px(4.)).text_size(px(11.)).text_color(t.text_tertiary).child(title),
            );
            let mut entries: Vec<(Option<String>, String)> = vec![(None, none.into())];
            entries.extend(list.iter().map(|d| (Some(d.id.clone()), d.name.clone())));
            for (id, name) in entries {
                let is_sel = id.as_deref() == selected;
                let id_for_click = id.clone();
                col = col.child(
                    h_flex()
                        .id(SharedString::from(format!("call-dev-{title}-{}", id.clone().unwrap_or_default())))
                        .h(px(30.))
                        .px(px(10.))
                        .gap(px(8.))
                        .items_center()
                        .rounded(px(6.))
                        .cursor_pointer()
                        .hover(|d| d.bg(t.overlay))
                        .child(div().w(px(14.)).flex_none().child(if is_sel { icon("check", 14., t.accent).into_any_element() } else { div().into_any_element() }))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(13.))
                                .text_color(t.text)
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .overflow_hidden()
                                .child(name),
                        )
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.pick_call_device(which, id_for_click.clone(), window, cx);
                        })),
                );
            }
            col
        };
        v_flex()
            .id("call-devices")
            .w(px(360.))
            .max_h(px(360.))
            .p(px(6.))
            .rounded(px(10.))
            .bg(t.raised)
            .border_1()
            .border_color(t.border_strong)
            .shadow_lg()
            .overflow_y_scroll()
            .occlude()
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(section(DevicePicker::Mic, "Microphone", "System default", &devices.inputs, self.call_mic_device.as_deref(), cx))
            .child(section(DevicePicker::Speaker, "Speaker", "System default", &devices.outputs, self.call_speaker_device.as_deref(), cx))
            .into_any_element()
    }

    /// Toggle screen sharing (the desktop's own picker chooses the source).
    pub(super) fn toggle_share(&mut self, cx: &mut Context<Self>) {
        if let Some(call) = &self.call {
            self.call_sharing = !self.call_sharing;
            self.call_share_requested = Some(std::time::Instant::now());
            call.set_screen_share(self.call_sharing);
            cx.notify();
        }
    }

    /// Latest frame for a video slot as a GPU image (cached per frame seq).
    pub(super) fn video_image(&mut self, slot: usize, frame: &VideoFrame) -> Arc<gpui::RenderImage> {
        if let Some((seq, img)) = self.video_images.get(&slot) {
            if *seq == frame.seq {
                return img.clone();
            }
        }
        let buf = image::ImageBuffer::<image::Rgba<u8>, Vec<u8>>::from_raw(
            frame.width,
            frame.height,
            (*frame.bgra).clone(),
        )
        .unwrap_or_else(|| image::ImageBuffer::new(1, 1));
        let img = Arc::new(gpui::RenderImage::new(vec![image::Frame::new(buf)]));
        if let Some((_, old)) = self.video_images.insert(slot, (frame.seq, img.clone())) {
            self.retired_images.push(old);
        }
        img
    }

    /// Forget a slot's frame (its video went), and take it off the GPU.
    fn forget_video_image(&mut self, slot: usize) {
        if let Some((_, old)) = self.video_images.remove(&slot) {
            self.retired_images.push(old);
        }
    }

    /// Forget every slot's frame, as a call starts or ends.
    fn forget_video_images(&mut self) {
        self.retired_images.extend(self.video_images.drain().map(|(_, (_, img))| img));
    }

    /// Take the frames no longer shown out of every window's atlas.
    pub(super) fn drop_retired_images(&mut self, window: &mut Window, cx: &mut App) {
        for img in std::mem::take(&mut self.retired_images) {
            cx.drop_image(img, Some(&mut *window));
        }
    }

    /// Toggle mute on the active call.
    pub(super) fn toggle_mute(&mut self, cx: &mut Context<Self>) {
        if let Some(call) = &self.call {
            self.call_muted = !self.call_muted;
            call.set_muted(self.call_muted);
            cx.notify();
        }
    }

    /// Open the separate meeting window (when the preference is on) hosting
    /// the pre-join/call surface; a no-op if it's already open.
    pub(super) fn open_call_window(&mut self, cx: &mut Context<Self>) {
        if !self.prefs.meeting_window || self.call_window.is_some() || self.call_window_opening {
            return;
        }
        self.call_window_opening = true;
        let app = cx.entity();
        cx.defer(move |cx| {
            let opened = Self::open_call_window_now(app.clone(), cx);
            app.update(cx, |this, cx| {
                this.call_window_opening = false;
                this.call_window = opened;
                cx.notify();
            });
        });
    }

    pub(super) fn open_call_window_now(app: Entity<AppRoot>, cx: &mut App) -> Option<gpui::WindowHandle<gpui_component::Root>> {
        let options = gpui::WindowOptions {
            window_bounds: Some(gpui::WindowBounds::centered(size(px(1000.), px(680.)), cx)),
            titlebar: cfg!(target_os = "macos").then(Default::default),
            window_decorations: Some(if cfg!(target_os = "macos") {
                gpui::WindowDecorations::Server
            } else {
                gpui::WindowDecorations::Client
            }),
            window_background: if cfg!(target_os = "macos") {
                gpui::WindowBackgroundAppearance::Opaque
            } else {
                gpui::WindowBackgroundAppearance::Transparent
            },
            window_min_size: Some(size(px(640.), px(440.))),
            app_id: Some("teams-client".into()),
            ..Default::default()
        };
        match cx.open_window(options, |window, cx| {
            window.set_window_title("Teams meeting");
            #[cfg(target_os = "macos")]
            {
                let app = app.clone();
                window.on_window_should_close(cx, move |_, cx| {
                    app.update(cx, |this, cx| {
                        // The native close button has the same call cleanup as
                        // the client-drawn controls on Linux.
                        this.call_window = None;
                        if this.call.is_some() {
                            this.end_call(cx);
                        } else {
                            this.cancel_prejoin(cx);
                        }
                    });
                    true
                });
            }
            let view = cx.new(|cx| CallWindow::new(app.clone(), window, cx));
            cx.new(|cx| {
                gpui_component::Root::new(view, window, cx)
                    .bordered(false)
                    .bg(gpui::transparent_black())
            })
        }) {
            Ok(handle) => Some(handle),
            Err(e) => {
                log::warn!("meeting window: {e}; showing the call in the main window");
                None
            }
        }
    }

    /// Close the separate meeting window, if open.
    pub(super) fn close_call_window(&mut self, cx: &mut Context<Self>) {
        if let Some(handle) = self.call_window.take() {
            // Deferred: this often runs from a handler inside that very window
            // (its close button), where the window can't be updated again.
            cx.defer(move |cx| {
                if let Err(e) = handle.update(cx, |_, window, _| window.remove_window()) {
                    log::debug!("meeting window already gone: {e}");
                }
            });
        }
    }

    /// Whether the meeting surface lives (or is about to live) in its own window.
    pub(super) fn call_in_own_window(&self) -> bool {
        self.call_window.is_some() || self.call_window_opening
    }

    /// "Meeting started" / "Meeting ended: 23m 56s", a quiet line with the
    /// call's time, as the official client shows a meeting chat's calls.
    /// A call that has ended is one row, where its end was posted: the
    /// meeting, its time from start to end and how long it ran (its
    /// started line folds into it). One still going says it started.
    pub(super) fn render_call_event(&self, msg: &MessageVm, event: &CallEvent, cx: &mut Context<Self>) -> AnyElement {
        let t = Theme::current(cx);
        let ends_later = !event.ended
            && chat!(self).messages.iter().any(|m| m.call_event.as_ref().is_some_and(|e| e.ended && e.call_id == event.call_id));
        if ends_later {
            return div().into_any_element();
        }
        let local = |iso: &str| chrono::DateTime::parse_from_rfc3339(iso).ok().map(|d| d.with_timezone(&chrono::Local));
        // A quiet line across the reading column, not a card: a meeting's
        // sessions mark time between its messages without weighing as
        // much as one.
        let band = h_flex()
            .w_full()
            // (As far under the day's label as the next day's is under it.)
            .mt(px(8.))
            .h(px(24.))
            .gap(px(7.))
            .items_center()
            .justify_center()
            .text_size(px(12.))
            .text_color(t.text_tertiary)
            .child(icon("video", 13., t.text_tertiary));
        let band = if event.ended {
            let end = local(&msg.iso);
            let start = end.zip(event.duration_secs).map(|(end, secs)| end - chrono::Duration::seconds(secs as i64));
            // The time alone: the day is its divider's, as it is a message's.
            let span = match (start, end) {
                (Some(s), Some(e)) => format!("{} – {}", s.format("%-I:%M"), e.format("%-I:%M %p")),
                _ => msg.time.clone(),
            };
            // The call as recorded on this computer, where it was: the
            // recording of this chat's that began within the meeting.
            let recording = start.zip(end).and_then(|(s, e)| {
                let thread = chat!(self).selected.as_deref()?;
                // (A call joined from the calendar is recorded without its
                // chat's id: that one is known by the meeting's name.)
                let title = self.find_chat(thread).map(|chat| chat.title.clone());
                self.recorded.entries.iter().find(|entry| {
                    let of_chat = match entry.thread.as_deref() {
                        Some(recorded_in) => recorded_in == thread,
                        None => title.as_deref() == Some(entry.title.as_str()),
                    };
                    of_chat && local(&entry.started).is_some_and(|began| began >= s - chrono::Duration::minutes(10) && began <= e)
                })
            });
            band.child(div().font_weight(FontWeight::MEDIUM).text_color(t.text_secondary).child("Meeting ended"))
                .child(div().child(span))
                .when_some(event.duration_secs, |r, secs| r.child("·").child(div().child(short_duration(secs))))
                .children(recording.map(|entry| {
                    let id = entry.id.clone();
                    let hover_bg = t.overlay;
                    h_flex()
                        .id(SharedString::from(format!("call-recording-{}", entry.id)))
                        .ml(px(4.))
                        .h(px(22.))
                        .px(px(8.))
                        .gap(px(5.))
                        .items_center()
                        .rounded(px(6.))
                        .border_1()
                        .border_color(t.border_strong)
                        .text_color(t.text)
                        .cursor_pointer()
                        .hover(move |d| d.bg(hover_bg))
                        .child(icon("play", 11., t.text_secondary))
                        .child(if entry.has_transcript { "Recording and transcript" } else { "Recording" })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.show_recordings(cx);
                            this.open_recording(&id, cx);
                        }))
                }))
        } else {
            // Still running: for how long, and the way in, as the header
            // has them (the last thing in the transcript agrees with it).
            let live = self.live_meeting().filter(|live| live.call_id == event.call_id);
            let join_url = live.as_ref().and_then(|_| chat!(self).selected.as_deref()).and_then(|id| self.find_chat(id)).and_then(|chat| chat.meeting_join_url.clone());
            band.child(div().font_weight(FontWeight::MEDIUM).text_color(t.text_secondary).child("Meeting started"))
                .child(div().child(local(&msg.iso).map(|d| d.format("%-I:%M %p").to_string()).unwrap_or_else(|| msg.time.clone())))
                .when_some(live, |r, live| r.child("·").child(div().child(live_elapsed(live.started_ms))))
                .children(join_url.map(|url| {
                    div()
                        .id("transcript-join")
                        .ml(px(4.))
                        .h(px(22.))
                        .px(px(10.))
                        .flex()
                        .items_center()
                        .rounded(px(6.))
                        // (Outlined, as the recording's button is: the
                        // header's Join is the filled one.)
                        .border_1()
                        .border_color(t.border_strong)
                        .text_color(t.text)
                        .cursor_pointer()
                        .hover(|d| d.bg(t.overlay))
                        .active(|d| d.opacity(0.8))
                        .child("Join")
                        .on_click(cx.listener(move |this, _, _, cx| this.start_live_call(&url, cx)))
                }))
        };
        let row = div().w_full().pt(px(8.)).pb(px(2.)).child(band);
        row.into_any_element()
    }

    /// The open meeting chat's call that has started and not ended, with
    /// its start (the event's id is its time in ms).
    pub(super) fn live_meeting(&self) -> Option<LiveMeeting> {
        live_call(chat!(self).messages.iter().filter_map(|m| m.call_event.as_ref().map(|e| (m.id.as_str(), e))))
    }

    /// Whether the main pane's chat has a call running (for its row in
    /// the list).
    pub(super) fn open_chat_is_live(&self) -> bool {
        live_call(self.panes[Pane::Main as usize].messages.iter().filter_map(|m| m.call_event.as_ref().map(|e| (m.id.as_str(), e)))).is_some()
    }

    /// Dev hook: `TEAMS_DEBUG_LIVE=<minutes>` in a test copy puts a
    /// "meeting started" line of that long ago at the foot of the open
    /// meeting chat, so its header and transcript are drawn as they are
    /// while its call runs (for a screenshot). There is no call behind it:
    /// the line names no signaling URL, so nothing is attached to, and
    /// Join says it is still connecting.
    pub(super) fn debug_live_row(&mut self) {
        static STARTED: std::sync::OnceLock<Option<i64>> = std::sync::OnceLock::new();
        let started = *STARTED.get_or_init(|| {
            let minutes: i64 = std::env::var("TEAMS_DEBUG_LIVE").ok()?.parse().ok()?;
            Some(chrono::Utc::now().timestamp_millis() - minutes * 60_000)
        });
        let Some(started) = started.filter(|_| !crate::store::persists()) else { return };
        let id = started.to_string();
        let meeting = chat!(self).selected.as_deref().and_then(|id| self.find_chat(id)).is_some_and(|chat| chat.is_meeting());
        if !meeting || chat!(self).messages.is_empty() || chat!(self).messages.iter().any(|m| m.id == id) {
            return;
        }
        let Some(at) = chrono::DateTime::from_timestamp_millis(started).map(|at| at.with_timezone(&chrono::Local)) else { return };
        let row = serde_json::from_value::<MessageVm>(serde_json::json!({
            "id": id,
            "sender": "",
            "html": "",
            "time": at.format("%-I:%M %p").to_string(),
            "from_me": false,
            "reactions": [],
            "images": [],
            "iso": at.to_rfc3339(),
            "call_event": {"call_id": "debug", "ended": false, "duration_secs": null},
        }));
        if let Ok(row) = row {
            chat!(self).messages.push(row);
        }
    }

    /// Keep a roster peek attached to the open chat's live call, and none
    /// otherwise: started when a live call shows up, dropped (which leaves
    /// its signaling) when the chat changes or the call ends.
    pub(super) fn sync_meeting_peek(&mut self, cx: &mut Context<Self>) {
        let live = self.live_meeting();
        let wanted = live.as_ref().and_then(|l| l.conversation_url.clone().map(|url| (l.call_id.clone(), url)));
        let Some((call_id, url)) = wanted else {
            if chat!(self).meeting_peek.take().is_some() {
                chat!(self).meeting_roster.clear();
                cx.notify();
            }
            return;
        };
        if chat!(self).meeting_peek.as_ref().is_some_and(|(id, _)| *id == call_id) {
            return;
        }
        let Some(conv_id) = chat!(self).selected.clone() else { return };
        let organizer_id = self.find_chat(&conv_id).and_then(|c| c.meeting_organizer_id.clone());
        let peek = crate::call::start_roster_peek(
            &self.rt,
            self.client.tokens().clone(),
            self.calling.clone(),
            self.my_id.clone(),
            self.my_name.clone(),
            crate::call::PeekTarget { conversation_url: url, thread_id: conv_id, organizer_id },
        );
        let mut roster = peek.roster_watch();
        let mut ended = peek.ended_watch();
        let for_call = call_id.clone();
        chat!(self).meeting_roster.clear();
        chat!(self).meeting_peek = Some((call_id, peek));
        self.start_meeting_tick(cx);
        cx.spawn(async move |this, cx| {
            loop {
                tokio::select! {
                    changed = roster.changed() => {
                        if changed.is_err() {
                            break;
                        }
                        let people = roster.borrow().clone();
                        let alive = this.update(cx, |this, cx| {
                            let same = chat!(this).meeting_peek.as_ref().is_some_and(|(id, _)| *id == for_call);
                            if same {
                                chat!(this).meeting_roster = people;
                                cx.notify();
                            }
                            same
                        });
                        if !matches!(alive, Ok(true)) {
                            break;
                        }
                    }
                    changed = ended.changed() => {
                        if changed.is_err() || *ended.borrow() {
                            let _ = this.update(cx, |this, cx| {
                                if chat!(this).meeting_peek.as_ref().is_some_and(|(id, _)| *id == for_call) {
                                    chat!(this).meeting_peek = None;
                                    chat!(this).meeting_roster.clear();
                                    cx.notify();
                                }
                            });
                            break;
                        }
                    }
                }
            }
        })
        .detach();
    }

    /// Repaint once a second while a live meeting's timer is showing.
    pub(super) fn start_meeting_tick(&mut self, cx: &mut Context<Self>) {
        if self.meeting_tick_running {
            return;
        }
        self.meeting_tick_running = true;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let keep = this.update(cx, |this, cx| {
                let alive = this.live_meeting().is_some();
                if alive {
                    cx.notify();
                } else {
                    this.meeting_tick_running = false;
                }
                alive
            });
            if !matches!(keep, Ok(true)) {
                break;
            }
        })
        .detach();
    }

    /// Full-window dimmed overlay showing one message image at full available
    /// resolution. Scroll wheel and pinch zoom anchored at the cursor (fit →
    /// A round icon button for the call surfaces (44px, label underneath).
    pub(super) fn call_button(
        id: &'static str,
        icon_name: &'static str,
        label: &'static str,
        bg: Hsla,
        fg: Hsla,
        enabled: bool,
        t: Theme,
    ) -> gpui::Stateful<gpui::Div> {
        v_flex()
            .id(id)
            .a11y_button(label)
            .items_center()
            .gap(px(6.))
            .when(enabled, |d| d.cursor_pointer())
            .when(!enabled, |d| d.opacity(0.4))
            .child(
                div()
                    .size(px(44.))
                    .rounded_full()
                    .bg(bg)
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(enabled, |d| d.hover(|d| d.opacity(0.85)))
                    .child(icon(icon_name, 20., fg)),
            )
            .child(div().text_size(px(11.)).text_color(t.text_secondary).child(label))
    }

    /// Pre-join screen: preview yourself, pick devices, decide mute, then join.
    pub(super) fn render_prejoin(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = Theme::current(cx);
        // Camera frame → GPU image first (needs `&mut self` for the cache).
        let cam_frame = self.prejoin.as_ref().and_then(|p| p.camera_preview.as_ref().and_then(|c| c.frame()));
        let cam_img = cam_frame.map(|f| self.video_image(LOCAL_PREVIEW, &f));
        let Some(pre) = &self.prejoin else {
            return div().into_any_element();
        };
        if !pre.focus.is_focused(window) {
            window.focus(&pre.focus, cx);
        }
        let level = pre.preview.as_ref().map(|p| p.level()).unwrap_or(0.0);
        let speaking = pre.preview.as_ref().is_some_and(|p| p.is_speaking());
        let mic_on = pre.mic_on;
        let camera_on = pre.camera_on;
        let has_camera = !pre.cameras.is_empty();
        let mic_name = PreJoin::device_name(&pre.inputs, pre.mic_device.as_deref());
        let spk_name = PreJoin::device_name(&pre.outputs, pre.speaker_device.as_deref());
        let cam_default = pre.camera_default_label();
        let bg_entries = self.background_entries();
        let bg_selected = Self::background_entry_id(&pre.background);
        let cam_id = pre.camera_device.map(|i| i.to_string());
        let cam_name = PreJoin::device_name_or(&pre.cameras, cam_id.as_deref(), &cam_default);

        // A device row: label, current choice, chevron; expands into the list.
        let device_row = |which: DevicePicker,
                          label: &'static str,
                          current: String,
                          list: &[AudioDevice],
                          selected: Option<&str>,
                          default_label: String,
                          open: bool,
                          cx: &mut Context<Self>| {
            let mut col = v_flex().gap(px(2.));
            col = col.child(
                h_flex()
                    .id(SharedString::from(format!("prejoin-dev-{label}")))
                    .h(px(36.))
                    .px(px(12.))
                    .gap(px(10.))
                    .items_center()
                    .rounded(px(8.))
                    .cursor_pointer()
                    .hover(|d| d.bg(t.overlay))
                    .when(open, |d| d.bg(t.overlay))
                    .child(icon(
                        match which {
                            DevicePicker::Mic => "mic",
                            DevicePicker::Speaker => "volume-2",
                            DevicePicker::Camera => "video",
                            DevicePicker::Background => "image",
                        },
                        15.,
                        t.text_secondary,
                    ))
                    .child(div().text_size(px(12.)).text_color(t.text_tertiary).w(px(78.)).child(label))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(13.))
                            .text_color(t.text)
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .overflow_hidden()
                            .child(current),
                    )
                    .child(icon("chevron-down", 14., t.text_tertiary))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        // Don't let this click reach the card, whose handler
                        // closes any open picker (that's for clicks elsewhere).
                        cx.stop_propagation();
                        if let Some(p) = &mut this.prejoin {
                            p.picker = if p.picker == Some(which) { None } else { Some(which) };
                            cx.notify();
                        }
                    })),
            );
            if open {
                let mut options = v_flex()
                    .id(SharedString::from(format!("prejoin-list-{label}")))
                    .w(px(480.))
                    .max_h(px(240.))
                    .p(px(6.))
                    .gap(px(1.))
                    .rounded(px(10.))
                    .bg(t.raised)
                    .border_1()
                    .border_color(t.border_strong)
                    .shadow_lg()
                    .overflow_y_scroll()
                    .occlude()
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation());
                let mut entries: Vec<(Option<String>, String)> = vec![(None, default_label)];
                entries.extend(list.iter().map(|d| (Some(d.id.clone()), d.name.clone())));
                for (id, name) in entries {
                    let is_sel = id.as_deref() == selected;
                    let id_for_click = id.clone();
                    options = options.child(
                        h_flex()
                            .id(SharedString::from(format!("prejoin-opt-{label}-{}", id.clone().unwrap_or_default())))
                            .h(px(32.))
                            .px(px(10.))
                            .gap(px(8.))
                            .items_center()
                            .rounded(px(6.))
                            .cursor_pointer()
                            .hover(|d| d.bg(t.overlay))
                            .child(div().w(px(14.)).flex_none().child(if is_sel { icon("check", 14., t.accent).into_any_element() } else { div().into_any_element() }))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(13.))
                                    .text_color(t.text)
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .overflow_hidden()
                                    .child(name),
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                if which == DevicePicker::Background {
                                    if let Some(p) = &mut this.prejoin {
                                        p.picker = None;
                                    }
                                    this.choose_background_entry(id_for_click.clone(), window, cx);
                                    return;
                                }
                                if let Some(p) = &mut this.prejoin {
                                    match which {
                                        DevicePicker::Mic => {
                                            p.mic_device = id_for_click.clone();
                                            p.restart_preview();
                                        }
                                        DevicePicker::Speaker => p.speaker_device = id_for_click.clone(),
                                        DevicePicker::Camera => {
                                            p.camera_device = id_for_click.as_deref().and_then(|s| s.parse().ok());
                                            p.restart_camera_preview();
                                        }
                                        DevicePicker::Background => {}
                                    }
                                    p.picker = None;
                                    cx.notify();
                                }
                            })),
                    );
                }
                // Float the list just below the row, above everything else, and
                // keep it inside the window.
                col = col.child(
                    gpui::deferred(
                        gpui::anchored()
                            .anchor(gpui::Anchor::TopLeft)
                            .offset(gpui::point(px(0.), px(40.)))
                            .snap_to_window_with_margin(gpui::Edges::all(px(8.)))
                            .child(crate::ui::motion::pop_in("cal-view-options-in", options, 0., -4.)),
                    )
                    .with_priority(10),
                );
            }
            col
        };

        let mic_row = device_row(
            DevicePicker::Mic,
            "Microphone",
            mic_name,
            &pre.inputs,
            pre.mic_device.as_deref(),
            "System default".into(),
            pre.picker == Some(DevicePicker::Mic),
            cx,
        );
        let spk_row = device_row(
            DevicePicker::Speaker,
            "Speaker",
            spk_name,
            &pre.outputs,
            pre.speaker_device.as_deref(),
            "System default".into(),
            pre.picker == Some(DevicePicker::Speaker),
            cx,
        );
        let cam_row = device_row(
            DevicePicker::Camera,
            "Camera",
            cam_name,
            &pre.cameras,
            cam_id.as_deref(),
            cam_default.clone(),
            pre.picker == Some(DevicePicker::Camera),
            cx,
        );
        let bg_row = device_row(
            DevicePicker::Background,
            "Background",
            pre.background.label(),
            &bg_entries,
            bg_selected.as_deref(),
            "None".into(),
            pre.picker == Some(DevicePicker::Background),
            cx,
        );

        let avatar = self.avatar_el(&self.shown_name(&self.my_name), &self.my_id, Some(&self.my_id), 72., cx);
        let title = pre.title.clone();

        // Level meter: 24 cells, filled by level, accent when speaking.
        let cells = 24usize;
        let lit = ((level * cells as f32).round() as usize).min(cells);
        let mut meter = h_flex().gap(px(3.)).h(px(10.)).items_end();
        for i in 0..cells {
            let on = mic_on && i < lit;
            meter = meter.child(
                div()
                    .w(px(6.))
                    .h(px(10.))
                    .rounded(px(2.))
                    .bg(if !on { t.overlay_strong } else if speaking { t.accent } else { t.text_tertiary }),
            );
        }

        let own_window = self.call_in_own_window();
        div()
            .id("prejoin-backdrop")
            .track_focus(&pre.focus)
            // In its own window the backdrop doubles as the titlebar: drag to
            // move, with window controls top-right (close = cancel).
            .when(own_window, |d| {
                d.on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, _, _| this.titlebar_move_armed = true))
                    .on_mouse_up(gpui::MouseButton::Left, cx.listener(|this, _, _, _| this.titlebar_move_armed = false))
                    .on_mouse_move(cx.listener(|this, _, window, cx| {
                        if this.titlebar_move_armed {
                            this.titlebar_move_armed = false;
                            Self::begin_window_move(window, cx);
                        }
                    }))
                    .child(
                        div()
                            .absolute()
                            .top(px(9.))
                            .right(px(12.))
                            .child(window_controls_with(window, CloseAction::CancelPrejoin, cx)),
                    )
            })
            .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, _, cx| {
                match ev.keystroke.key.as_str() {
                    "escape" => {
                        match &mut this.prejoin {
                            Some(p) if p.picker.is_some() => {
                                p.picker = None;
                                cx.notify();
                            }
                            _ => this.cancel_prejoin(cx),
                        }
                        cx.stop_propagation();
                    }
                    "enter" => {
                        this.join_from_prejoin(cx);
                        cx.stop_propagation();
                    }
                    _ => {}
                }
            }))
            .absolute()
            .inset_0()
            .occlude()
            // Over the main window: a dim scrim. As a window of its own: the
            // app canvas (the window itself is transparent for the chrome).
            .bg(if own_window { t.canvas } else { gpui::black().opacity(0.55) })
            .flex()
            .items_center()
            .justify_center()
            .on_click(cx.listener(|this, _, _, cx| {
                match &mut this.prejoin {
                    Some(p) if p.picker.is_some() => {
                        p.picker = None;
                        cx.notify();
                    }
                    _ => this.cancel_prejoin(cx),
                }
            }))
            .child(
                v_flex()
                    .id("prejoin-card")
                    .w(px(520.))
                    .bg(t.raised)
                    .rounded(px(14.))
                    .border_1()
                    .border_color(t.border_strong)
                    .overflow_hidden()
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        if let Some(p) = &mut this.prejoin {
                            if p.picker.is_some() {
                                p.picker = None;
                                cx.notify();
                            }
                        }
                    }))
                    // Header
                    .child(
                        v_flex()
                            .px(px(20.))
                            .pt(px(18.))
                            .pb(px(12.))
                            .gap(px(2.))
                            .child(div().text_size(px(17.)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child(self.name_el(&title)))
                            .child(div().text_size(px(12.)).text_color(t.text_tertiary).child("Choose your audio and video settings before joining")),
                    )
                    // Preview panel
                    .child(
                        v_flex()
                            .mx(px(20.))
                            .h(px(200.))
                            .rounded(px(12.))
                            .bg(t.canvas)
                            .border_1()
                            .border_color(t.border)
                            .items_center()
                            .justify_center()
                            .gap(px(10.))
                            .child(match cam_img {
                                // Camera on: the live picture instead of the avatar.
                                Some(img) => div()
                                    .w(px(232.))
                                    .h(px(130.))
                                    .rounded(px(10.))
                                    .overflow_hidden()
                                    .relative()
                                    .border_2()
                                    .border_color(if speaking && mic_on { t.accent } else { gpui::transparent_black() })
                                    .child(gpui::img(img).size_full().rounded(px(8.)).object_fit(gpui::ObjectFit::Cover))
                                    .children(self.background_status_pill(&pre.background, t))
                                    .into_any_element(),
                                None => div()
                                    .rounded_full()
                                    .p(px(3.))
                                    .border_2()
                                    .border_color(if speaking && mic_on { t.accent } else { gpui::transparent_black() })
                                    .child(avatar)
                                    .into_any_element(),
                            })
                            .child(div().text_size(px(13.)).text_color(t.text).child(self.name_el(&self.my_name)))
                            .child(meter),
                    )
                    // Mic toggle + devices
                    .child(
                        v_flex()
                            .px(px(20.))
                            .pt(px(14.))
                            .pb(px(6.))
                            .gap(px(6.))
                            .child(
                                h_flex()
                                    .justify_center()
                                    .gap(px(16.))
                                    .pb(px(8.))
                                    .child(
                                        Self::call_button(
                                            "prejoin-mic",
                                            if mic_on { "mic" } else { "mic-off" },
                                            if mic_on { "Mic on" } else { "Mic off" },
                                            // Off draws in the danger colour, on stays plain, mic
                                            // and camera alike: what Meet and Zoom do, so the state
                                            // to notice is the one that shows.
                                            if mic_on { t.overlay_strong } else { t.danger },
                                            if mic_on { t.text } else { gpui::white() },
                                            true,
                                            t,
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if let Some(p) = &mut this.prejoin {
                                                p.mic_on = !p.mic_on;
                                                p.restart_preview();
                                                cx.notify();
                                            }
                                        })),
                                    )
                                    .child(
                                        Self::call_button(
                                            "prejoin-camera",
                                            if camera_on { "video" } else { "video-off" },
                                            if camera_on { "Camera on" } else { "Camera off" },
                                            if camera_on { t.overlay_strong } else { t.danger },
                                            if camera_on { t.text } else { gpui::white() },
                                            has_camera,
                                            t,
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if let Some(p) = &mut this.prejoin {
                                                if has_camera {
                                                    p.camera_on = !p.camera_on;
                                                    p.restart_camera_preview();
                                                    cx.notify();
                                                }
                                            }
                                        })),
                                    ),
                            )
                            .child(mic_row)
                            .child(spk_row)
                            .child(cam_row)
                            .child(bg_row),
                    )
                    // Footer
                    .child(
                        h_flex()
                            .px(px(20.))
                            .py(px(14.))
                            .gap(px(10.))
                            .justify_end()
                            .border_t_1()
                            .border_color(t.border)
                            .child(
                                div()
                                    .id("prejoin-cancel")
                                    .a11y_button("Cancel")
                                    .px(px(14.))
                                    .h(px(34.))
                                    .flex()
                                    .items_center()
                                    .rounded(px(8.))
                                    .text_size(px(13.))
                                    .text_color(t.text_secondary)
                                    .cursor_pointer()
                                    .hover(|d| d.bg(t.overlay))
                                    .child("Cancel")
                                    .on_click(cx.listener(|this, _, _, cx| this.cancel_prejoin(cx))),
                            )
                            .child(
                                div()
                                    .id("prejoin-join")
                                    .a11y_button("Join")
                                    .px(px(18.))
                                    .h(px(34.))
                                    .flex()
                                    .items_center()
                                    .rounded(px(8.))
                                    .bg(t.accent)
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(gpui::white())
                                    .cursor_pointer()
                                    .hover(|d| d.opacity(0.9))
                                    .child("Join now")
                                    .on_click(cx.listener(|this, _, _, cx| this.join_from_prejoin(cx))),
                            ),
                    ),
            )
            .into_any_element()
    }

    /// In-call surface: header (title, timer), participant tiles, control bar.
    pub(super) fn render_call_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = Theme::current(cx);
        // The chat box lives in whichever window hosts the call, so its
        // focus and clearing happen here rather than in the main render.
        if self.call_chat_open {
            let prev = self.pane;
            self.enter(Pane::Meeting);
            self.settle_pane_pending(window, cx);
            self.tick_pane(window, cx);
            self.enter(prev);
        }
        // The side panel is the chat (the main transcript, drawn here) or
        // the participants; built ahead of the tree, as the transcript
        // draws from the whole app.
        let panel_theme = Theme::current(cx);
        let side_panel: Option<AnyElement> = if self.call_chat_open {
            Some(self.render_call_chat_panel(panel_theme, cx))
        } else if self.call_people_open {
            let roster = self.call.as_ref().map(|c| c.roster()).unwrap_or_default();
            let me_id = format!("8:orgid:{}", self.my_id);
            Some(self.render_call_people_panel(&roster, &me_id, panel_theme, cx))
        } else if self.call_notes_open {
            Some(self.render_call_notes_panel(panel_theme, window, cx))
        } else {
            None
        };
        let side_handle = self.resize_handle(resize::SidePanel::CallSide, cx);
        // Video: resolve frames into GPU images up front (needs &mut for the cache).
        let frames: Vec<(usize, VideoFrame)> = self.call.as_ref().map(|c| c.video_frames()).unwrap_or_default();
        let mut video: HashMap<usize, Arc<gpui::RenderImage>> = HashMap::new();
        for (slot, f) in &frames {
            let img = self.video_image(*slot, f);
            video.insert(*slot, img);
        }
        let Some(call) = &self.call else {
            return div().into_any_element();
        };
        let state = call.state();
        let roster = call.roster();
        let me_id = format!("8:orgid:{}", self.my_id);
        let muted = self.call_muted;
        let speaking = !muted && call.is_speaking();
        let remote_speaking = call.remote_speaking();
        // Share ends without a click when the picker is cancelled or the
        // source goes away; give the request a moment to reach the media plane.
        if self.call_sharing
            && !call.is_sharing()
            && self.call_share_requested.is_none_or(|t| t.elapsed() > std::time::Duration::from_secs(2))
        {
            self.call_sharing = false;
        }
        let status: String = match &state {
            CallState::Connecting => if self.call_is_meeting { "Connecting…".into() } else { "Calling…".into() },
            CallState::Ringing => "Ringing…".into(),
            CallState::Connected => match self.call_connected_at {
                Some(t0) => {
                    let s = t0.elapsed().as_secs();
                    if s >= 3600 {
                        format!("{}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
                    } else {
                        format!("{}:{:02}", s / 60, s % 60)
                    }
                }
                None => "Connected".into(),
            },
            CallState::Ended => "Call ended".into(),
            CallState::Failed(e) => format!("Call failed: {e}"),
        };

        // Participant tiles (us first).
        let mut people: Vec<&crate::call::CallParticipant> = roster.iter().filter(|p| p.active).collect();
        people.sort_by_key(|p| p.id != me_id);
        let in_roster = people.iter().any(|p| p.id == me_id);
        let count = people.len() + usize::from(!in_roster);
        // With a shared screen on stage (someone else's, or our own as sent)
        // the tiles become one small strip.
        let stage_slot = if video.contains_key(&REMOTE_SHARE) {
            Some(REMOTE_SHARE)
        } else if video.contains_key(&LOCAL_SHARE) {
            Some(LOCAL_SHARE)
        } else {
            None
        };
        if stage_slot.is_none() {
            // The next share starts fitted.
            self.share_view.reset();
        }
        let has_stage = stage_slot.is_some();
        // The tiles fit the stage beside an open side panel (its padding is 24 a side).
        let panel_w = if self.call_chat_open || self.call_people_open || self.call_notes_open { self.prefs.call_panel_w } else { 0. };
        let stage_w = (window.viewport_size().width - px(48. + panel_w)).max(px(160.));
        let layout = TileLayout::new(count, has_stage, Some(f32::from(stage_w)));
        let tile_w = layout.w;
        let tile = |name: String, id: String, user_id: Option<String>, is_me: bool, show_mute: bool, ring: bool, video: Option<Arc<gpui::RenderImage>>, cx: &mut Context<Self>| {
            self.call_tile(Tile { name, id, user_id, is_me, muted: show_mute, ring, video }, &layout, &t, cx)
        };
        let cols = layout.cols;
        let mut tiles: Vec<gpui::Div> = Vec::new();
        if !in_roster {
            let el = tile(self.my_name.clone(), self.my_id.clone(), Some(self.my_id.clone()), true, muted, speaking, video.get(&LOCAL_PREVIEW).cloned(), cx);
            let el = match self.background_status_pill(&self.prefs.camera_background, t) {
                Some(pill) if self.call_camera => div().relative().child(el).child(pill),
                _ => el,
            };
            tiles.push(el);
        }
        // Incoming audio is one mix; the SFU names the dominant speaker on
        // its control channel. Until it has, with exactly one other
        // participant the audio is unambiguously theirs.
        let others = people.iter().filter(|p| p.id != me_id).count();
        let any_dominant = people.iter().any(|p| p.dominant);
        for p in &people {
            let is_me = p.id == me_id;
            let user_id = p.id.strip_prefix("8:orgid:").map(String::from);
            let ring = if is_me {
                speaking
            } else if any_dominant {
                p.dominant && remote_speaking
            } else {
                others == 1 && remote_speaking
            };
            // Remote video sits on the slot the session subscribed for them;
            // our own tile shows the local preview, or our other device's
            // camera when it's the one sending.
            let slot_frame = p.video_slot.and_then(|s| video.get(&s).cloned());
            let vid = if is_me {
                video.get(&LOCAL_PREVIEW).cloned().or(slot_frame)
            } else {
                slot_frame
            };
            // Our mute is what we set; theirs is what the roster reports.
            let el = tile(p.name.clone(), p.id.clone(), user_id, is_me, if is_me { muted } else { p.muted }, ring, vid, cx);
            tiles.push(el);
        }
        // Under a share the tiles are one row; one too long for the window
        // even at their smallest scrolls sideways rather than running off it.
        let grid = if has_stage {
            div().id("call-strip").max_w_full().flex_none().overflow_x_scroll().child(tile_grid(tiles, cols))
        } else {
            div().id("call-grid").child(tile_grid(tiles, cols))
        };

        div()
            .id("call-surface")
            .absolute()
            .inset_0()
            .occlude()
            .bg(t.canvas)
            .child(crate::ui::grain::grain())
            .flex()
            .flex_col()
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            // The side panel's edge is dragged over this surface (which
            // occludes the window root, so its listeners never see the
            // pointer here).
            .on_mouse_move(cx.listener(|this, e: &gpui::MouseMoveEvent, _, cx| {
                if e.pressed_button != Some(gpui::MouseButton::Left) {
                    this.panel_resize_ended(cx);
                }
                this.panel_resize_moved(f32::from(e.position.x), cx);
            }))
            .capture_any_mouse_up(cx.listener(|this, e: &gpui::MouseUpEvent, _, cx| {
                if e.button == gpui::MouseButton::Left {
                    this.panel_resize_ended(cx);
                }
            }))
            .on_click(cx.listener(|this, _, _, cx| {
                if this.call_devices.is_some() || this.call_reactions_open || this.call_video_panel.is_some() || this.call_camera_menu {
                    this.call_devices = None;
                    this.call_reactions_open = false;
                    this.call_video_panel = None;
                    this.call_camera_menu = false;
                    cx.notify();
                }
            }))
            // Header: doubles as the window titlebar (drag to move, double-click
            // to maximize) and keeps the window controls reachable during a call.
            .child(
                h_flex()
                    .h(px(44.))
                    .pl(px(20.))
                    .pr(px(12.))
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(t.border)
                    .child(
                        h_flex()
                            .id("call-titlebar")
                            .flex_1()
                            .h_full()
                            .gap(px(10.))
                            .items_center()
                            .on_double_click(cx.listener(|_, _, window, cx| {
                                if cfg!(target_os = "macos") {
                                    window.titlebar_double_click();
                                } else {
                                    window.zoom_window();
                                }
                                cx.notify();
                            }))
                            .on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(|this, _, _, _| this.titlebar_move_armed = true),
                            )
                            .on_mouse_up(
                                gpui::MouseButton::Left,
                                cx.listener(|this, _, _, _| this.titlebar_move_armed = false),
                            )
                            .on_mouse_move(cx.listener(|this, _, window, cx| {
                                if this.titlebar_move_armed {
                                    this.titlebar_move_armed = false;
                                    Self::begin_window_move(window, cx);
                                }
                            }))
                            .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child(self.call_title.clone()))
                            .child(div().text_size(px(12.)).text_color(t.text_tertiary).child(status))
                            .child(div().flex_1()),
                    )
                    .child(window_controls_with(
                        window,
                        if self.call_in_own_window() { CloseAction::EndCall } else { CloseAction::Window },
                        cx,
                    )),
            )
            // Stage (shared screen, when someone is sharing) + tiles. `min_h_0`
            // lets the stage shrink to what's left above the control bar
            // instead of growing to the image's natural size.
            .child(
                h_flex().flex_1().min_h_0().child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(16.))
                    .p(px(24.))
                    .when_some(stage_slot.and_then(|s| video.get(&s).cloned().map(|img| (s, img))), |d, (slot, img)| {
                        // Whose screen this is: ours as sent, or the participant
                        // with a share source in the roster.
                        let sharer = if slot == LOCAL_SHARE {
                            "You are sharing your screen".to_string()
                        } else {
                            people
                                .iter()
                                .find(|p| p.id != me_id && p.share_source.is_some())
                                .map(|p| format!("{} is sharing", p.name))
                                .unwrap_or_else(|| "Shared screen".to_string())
                        };
                        // Explicit height: header 44 + bar 72 + padding 48 + gap 16
                        // + the tile strip; with an indefinite box the image
                        // scaled to width and got clipped instead of letterboxed.
                        let strip_h = tile_w * 0.62 + 4.;
                        let stage_h = (window.viewport_size().height - px(44. + 72. + 48. + 16. + strip_h)).max(px(120.));
                        // Letterbox by hand (gpui's Contain scaled to width here).
                        let (fw, fh) = frames
                            .iter()
                            .find(|(s, _)| *s == slot)
                            .map(|(_, f)| (f.width.max(1) as f32, f.height.max(1) as f32))
                            .unwrap_or((16., 9.));
                        let scale = (f32::from(stage_w) / fw).min(f32::from(stage_h) / fh);
                        // The viewer's look at it: the wheel zooms about the
                        // pointer, a drag pans, a double-click toggles fit and 2x.
                        let view = self.share_view;
                        let zone = self.share_zone.clone();
                        let stage_box = move || {
                            let b = zone.get().unwrap_or_default();
                            ((f32::from(b.origin.x), f32::from(b.origin.y)), (f32::from(b.size.width), f32::from(b.size.height)))
                        };
                        let at = |p: gpui::Point<Pixels>| (f32::from(p.x), f32::from(p.y));
                        d.child(
                            div()
                                .id("share-stage")
                                .h(stage_h)
                                .w_full()
                                .flex_none()
                                .rounded(px(12.))
                                .overflow_hidden()
                                .bg(gpui::black())
                                .relative()
                                .flex()
                                .items_center()
                                .justify_center()
                                .map(|d| {
                                    if view.dragging() {
                                        d.cursor_grabbing()
                                    } else if view.zoomed() {
                                        d.cursor_grab()
                                    } else {
                                        d
                                    }
                                })
                                .child(zone_recorder(&self.share_zone))
                                .child(
                                    gpui::img(img)
                                        .relative()
                                        .left(px(view.pan.0))
                                        .top(px(view.pan.1))
                                        .w(px(fw * scale * view.zoom))
                                        .h(px(fh * scale * view.zoom))
                                        .flex_none()
                                        .rounded(px(12.))
                                        .object_fit(gpui::ObjectFit::Fill),
                                )
                                .on_scroll_wheel(cx.listener({
                                    let stage_box = stage_box.clone();
                                    move |this, e: &gpui::ScrollWheelEvent, _, cx| {
                                        let (origin, size) = stage_box();
                                        this.share_view.wheel(&e.delta, at(e.position), origin, size);
                                        cx.notify();
                                    }
                                }))
                                .on_pinch(cx.listener({
                                    let stage_box = stage_box.clone();
                                    move |this, e: &gpui::PinchEvent, _, cx| {
                                        let (origin, size) = stage_box();
                                        let zoom = this.share_view.zoom * (1. + e.delta);
                                        this.share_view.set_zoom(zoom, Some(at(e.position)), origin, size);
                                        cx.notify();
                                    }
                                }))
                                .on_mouse_down(
                                    gpui::MouseButton::Left,
                                    cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                                        if this.share_view.zoomed() {
                                            this.share_view.begin_drag(at(e.position));
                                            cx.notify();
                                        }
                                    }),
                                )
                                .on_mouse_move(cx.listener(move |this, e: &gpui::MouseMoveEvent, _, cx| {
                                    if this.share_view.drag_to(at(e.position)) {
                                        cx.notify();
                                    }
                                }))
                                .on_mouse_up(gpui::MouseButton::Left, cx.listener(|this, _, _, _| this.share_view.end_drag()))
                                .on_click(cx.listener(move |this, e: &gpui::ClickEvent, _, cx| {
                                    this.share_view.end_drag();
                                    if e.click_count() == 2 && !this.share_view.dragged {
                                        let (origin, size) = stage_box();
                                        this.share_view.toggle(at(e.position()), origin, size);
                                    }
                                    this.share_view.dragged = false;
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .absolute()
                                        .top(px(10.))
                                        .left(px(10.))
                                        .px(px(8.))
                                        .py(px(3.))
                                        .rounded(px(6.))
                                        .bg(t.overlay_strong)
                                        .text_size(px(12.))
                                        .text_color(t.text)
                                        .child(sharer),
                                ),
                        )
                    })
                    .when(self.call_sharing && stage_slot.is_none(), |d| {
                        d.child(div().text_size(px(12.)).text_color(t.text_secondary).child("Starting your screen share…"))
                    })
                    .child(grid),
                )
                // The reaction just sent, large over the stage for three seconds.
                .when_some(
                    self.call_reaction_sent.as_ref().filter(|(_, at)| at.elapsed() < Duration::from_secs(3)).map(|(n, _)| n.clone()),
                    |d, name| {
                        d.child(
                            div()
                                .absolute()
                                .bottom(px(24.))
                                .left(px(24.))
                                .child(crate::ui::motion::pop_in("call-reaction-float", div().child(self.call_reaction_face(&name, FLOAT_FACE)), 0., 12.)),
                        )
                    },
                )
                // The meeting chat, the participants or the notes, beside
                // the stage, its edge draggable.
                .children(side_panel.map(|panel| div().relative().flex_none().h_full().child(panel).child(side_handle).into_any_element())),
            )
            // Control bar, as Discord's: the mic and camera in one pill, each
            // with a chevron for its menu, share and react in a second, and
            // the red leave button apart; icons with tooltips, no labels.
            .child(
                h_flex()
                    .h(px(72.))
                    .px(px(20.))
                    .items_center()
                    .border_t_1()
                    .border_color(t.border)
                    .bg(t.canvas)
                    // The controls sit centred between two equal halves; the
                    // side panels' switches ride the right one.
                    .child(div().flex_1())
                    .child(h_flex().gap(px(12.)).items_center()
                    .child({
                        let mic_open = self.call_devices.is_some();
                        let cam_open = self.call_camera_menu;
                        let cam = self.call_camera;
                        let preview_open = self.call_video_panel.is_some();
                        let mut wrap = div().relative().child(
                            Self::bar_pill(t)
                                .child(
                                    Self::bar_button("call-mic", if muted { "mic-off" } else { "mic" }, if muted { "Unmute" } else { "Mute" }, muted, false, t)
                                        .on_click(cx.listener(|this, _, _, cx| this.toggle_mute(cx))),
                                )
                                .child(
                                    Self::bar_chevron("call-mic-more", "Audio devices", mic_open, muted, t).on_click(cx.listener(|this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.toggle_call_devices(cx)
                                    })),
                                )
                                .child(div().w(px(6.)))
                                .child(
                                    Self::bar_button("call-video", if cam { "video" } else { "video-off" }, if cam { "Turn camera off" } else { "Turn camera on" }, false, false, t)
                                        .on_click(cx.listener(|this, _, _, cx| this.toggle_camera(cx))),
                                )
                                .child(
                                    Self::bar_chevron("call-video-more", "Camera options", cam_open || preview_open, false, t).on_click(cx.listener(|this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.toggle_camera_menu(cx)
                                    })),
                                ),
                        );
                        let popover = |el: AnyElement, key: &'static str, x: f32| {
                            gpui::deferred(
                                gpui::anchored()
                                    // Laid out below the pill: lifted by its height and a gap.
                                    .anchor(gpui::Anchor::BottomLeft)
                                    .offset(gpui::point(px(x), px(-52.)))
                                    .snap_to_window_with_margin(gpui::Edges::all(px(8.)))
                                    .child(crate::ui::motion::pop_in(key, div().child(el), 0., 4.)),
                            )
                            .with_priority(10)
                        };
                        if let Some(devices) = &self.call_devices {
                            wrap = wrap.child(popover(self.render_call_devices(devices, t, cx), "call-devices-in", 0.));
                        }
                        if cam_open {
                            wrap = wrap.child(popover(self.render_camera_menu(t, cx), "call-camera-menu-in", if preview_open { 40. } else { 76. }));
                        }
                        wrap
                    })
                    .child({
                        let sharing = self.call_sharing;
                        let open = self.call_reactions_open;
                        let mut wrap = div().relative().child(
                            Self::bar_pill(t)
                                .child(
                                    Self::bar_button("call-share", "screen-share", if sharing { "Stop sharing" } else { "Share your screen" }, false, sharing, t)
                                        .on_click(cx.listener(|this, _, _, cx| this.toggle_share(cx))),
                                )
                                .child(
                                    // React: the faces in a popover above the button; the
                                    // one picked goes to everyone and floats over the stage.
                                    Self::bar_button("call-react", "smile-plus", "React", false, open, t).on_click(cx.listener(|this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.toggle_call_reactions(cx)
                                    })),
                                ),
                        );
                        if open {
                            wrap = wrap.child(
                                gpui::deferred(
                                    gpui::anchored()
                                        .anchor(gpui::Anchor::BottomLeft)
                                        .offset(gpui::point(px(-40.), px(-52.)))
                                        .snap_to_window_with_margin(gpui::Edges::all(px(8.)))
                                        .child(crate::ui::motion::pop_in("call-react-in", div().child(self.render_call_reactions(t, cx)), 0., 4.)),
                                )
                                .with_priority(10),
                            );
                        }
                        wrap
                    })
                    .child(
                        div()
                            .id("call-leave")
                            .a11y_button("Leave")
                            .w(px(64.))
                            .h(px(44.))
                            .rounded(px(10.))
                            .bg(t.danger)
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|d| d.opacity(0.85))
                            .tooltip(|window, cx| gpui_component::tooltip::Tooltip::new("Leave").build(window, cx))
                            .child(icon("phone-off", 20., gpui::white()))
                            .on_click(cx.listener(|this, _, _, cx| this.end_call(cx))),
                    ))
                    .child(h_flex().flex_1().justify_end().child(self.render_panel_switches(count, t, cx))),
            )
            .into_any_element()
    }
}

/// The earliest call that has started and not ended, from a chat's call
/// events in order (each paired with its message id, the event's time in
/// ms). Calls in one thread can overlap: a stray second call (a join that
/// missed the running one) must not hide the first when it ends.
/// How long a running call has been on, in words ("17 min", "1 h 5 min").
pub(super) fn live_elapsed(started_ms: i64) -> String {
    let elapsed = (chrono::Utc::now().timestamp_millis() - started_ms).max(0) / 1000;
    match (elapsed / 3600, (elapsed % 3600) / 60) {
        (0, 0) => "just started".to_string(),
        (0, m) => format!("{m} min"),
        (h, m) => format!("{h} h {m} min"),
    }
}

pub(super) fn live_call<'a>(events: impl Iterator<Item = (&'a str, &'a CallEvent)>) -> Option<LiveMeeting> {
    let mut live: Vec<LiveMeeting> = Vec::new();
    for (msg_id, event) in events {
        if event.ended {
            live.retain(|l| l.call_id != event.call_id);
        } else if !live.iter().any(|l| l.call_id == event.call_id) {
            live.push(LiveMeeting {
                call_id: event.call_id.clone(),
                started_ms: msg_id.parse().unwrap_or(0),
                conversation_url: event.conversation_url.clone(),
            });
        }
    }
    live.into_iter().next()
}

#[cfg(test)]
mod live_call_tests {
    use super::*;

    fn ev(call_id: &str, ended: bool) -> CallEvent {
        CallEvent { call_id: call_id.into(), ended, duration_secs: None, conversation_url: Some(format!("https://conv/{call_id}")) }
    }

    /// The scrum of 2026-09-04: the real call started 08:49, a stray join
    /// started a second call at 08:59 and left it 12 s later, and the real
    /// call ran on until 09:14.
    #[test]
    fn a_stray_second_call_ending_keeps_the_first_live() {
        let events = [
            ("1788529772835", ev("a63cd49a", false)),
            ("1788530391834", ev("9b34e593", false)),
            ("1788530396102", ev("9b34e593", true)),
        ];
        let live = live_call(events.iter().map(|(id, e)| (*id, e))).expect("the first call is still live");
        assert_eq!(live.call_id, "a63cd49a");
        assert_eq!(live.started_ms, 1788529772835);
        assert_eq!(live.conversation_url.as_deref(), Some("https://conv/a63cd49a"));

        let mut all = events.to_vec();
        all.push(("1788531240663", ev("a63cd49a", true)));
        assert!(live_call(all.iter().map(|(id, e)| (*id, e))).is_none(), "nothing live once the first call ends");
    }

    #[test]
    fn back_to_back_calls_report_the_running_one() {
        let events = [("1", ev("x", false)), ("2", ev("x", true)), ("3", ev("y", false))];
        assert_eq!(live_call(events.iter().map(|(id, e)| (*id, e))).map(|l| l.call_id).as_deref(), Some("y"));
    }

    /// The row of tiles under a share, and the grid without one, as wide as they are drawn.
    fn row_w(layout: &TileLayout, count: usize) -> f32 {
        let n = count.min(layout.cols) as f32;
        layout.w * n + 12. * (n - 1.)
    }

    #[test]
    fn a_narrow_meeting_window_shrinks_its_tiles_to_fit() {
        // Half a 1680 pt screen without the chat: about 790 pt of stage.
        let strip = TileLayout::new(6, true, Some(790.));
        assert!(row_w(&strip, 6) <= 790., "strip {} wider than the stage", row_w(&strip, 6));
        // With the chat open, about 456 pt: the grid still fits, and the
        // strip stops at its smallest tile (the rest of it scrolls).
        let grid = TileLayout::new(6, false, Some(456.));
        assert!(row_w(&grid, 6) <= 456., "grid {} wider than the stage", row_w(&grid, 6));
        assert_eq!(TileLayout::new(6, true, Some(456.)).w, 72.);
    }
}

/// One person on a call's stage: as the call draws them, and as a
/// recording's playback does.
pub(super) struct Tile {
    pub name: String,
    /// Their participant id (or a stand-in), for the avatar's colour.
    pub id: String,
    /// Their user object id, for the avatar's picture.
    pub user_id: Option<String>,
    pub is_me: bool,
    pub muted: bool,
    /// Lit: they are talking.
    pub ring: bool,
    pub video: Option<Arc<gpui::RenderImage>>,
}

/// How a stage's tiles are laid out: a grid of large ones, or one small
/// strip under a shared screen.
pub(super) struct TileLayout {
    pub cols: usize,
    pub w: f32,
    small: bool,
    avatar: f32,
}

impl TileLayout {
    /// For `count` tiles, `small` under a share; narrowed to fit `fit_w`
    /// when given (the call's window is wide enough for the defaults).
    pub fn new(count: usize, small: bool, fit_w: Option<f32>) -> Self {
        let cols = if small {
            count.max(1)
        } else {
            match count {
                0..=1 => 1,
                2..=4 => 2,
                _ => 3,
            }
        };
        let mut w: f32 = if small {
            160.
        } else {
            match cols {
                1 => 420.,
                2 => 340.,
                _ => 280.,
            }
        };
        if let Some(fit) = fit_w {
            w = w.min((fit - 12. * (cols as f32 - 1.)) / cols as f32).max(72.);
        }
        let avatar = (if small { 36. } else { 64. } as f32).min(w * 0.62 * 0.45);
        TileLayout { cols, w, small, avatar }
    }
}

/// Tiles in rows of the layout's columns, centred.
pub(super) fn tile_grid(tiles: Vec<gpui::Div>, cols: usize) -> gpui::Div {
    let mut grid = v_flex().gap(px(12.)).items_center();
    let mut tiles = tiles.into_iter().peekable();
    while tiles.peek().is_some() {
        grid = grid.child(h_flex().gap(px(12.)).children(tiles.by_ref().take(cols.max(1))));
    }
    grid
}

impl AppRoot {
    pub(super) fn call_tile(&self, tile: Tile, layout: &TileLayout, t: &Theme, cx: &mut Context<Self>) -> gpui::Div {
        let Tile { name, id, user_id, is_me, muted, ring, video } = tile;
        // Kept inside the tile: a long name is cut short, "(You)" stays.
        let label = h_flex()
            .max_w_full()
            .px(px(6.))
            .gap(px(6.))
            .items_center()
            .child(
                // A row, not a block: as block children the name and
                // "(You)" stacked on two lines with the second one
                // hanging left.
                h_flex()
                    .gap(px(4.))
                    .items_center()
                    .min_w_0()
                    .text_size(px(if layout.small { 11. } else { 13. }))
                    .text_color(t.text)
                    .child(div().min_w_0().map(|d| self.name_clip(d)).child(self.name_el(&name)))
                    .when(is_me, |d| d.child(div().flex_none().text_color(t.text_secondary).child("(You)"))),
            )
            .when(muted, |d| d.child(icon("mic-off", 13., t.danger)));
        let base = div()
            .w(px(layout.w))
            .h(px(layout.w * 0.62))
            .rounded(px(12.))
            .bg(t.canvas)
            .border_2()
            .border_color(if ring { t.accent } else { t.border })
            .relative()
            .overflow_hidden();
        match video {
            // `overflow_hidden` clips to the rectangle, not the rounded
            // border; the image has to carry the (inner) radius itself.
            Some(img) => base
                .child(gpui::img(img).size_full().rounded(px(10.)).object_fit(gpui::ObjectFit::Cover))
                .child(
                    div()
                        .absolute()
                        .bottom(px(8.))
                        .left(px(10.))
                        .px(px(8.))
                        .py(px(3.))
                        .rounded(px(6.))
                        .bg(gpui::black().opacity(0.55))
                        .child(label),
                ),
            None => {
                let avatar = self.avatar_el(&self.shown_name(&name), &id, user_id.as_deref(), layout.avatar, cx);
                base.flex().flex_col().items_center().justify_center().gap(px(if layout.small { 4. } else { 10. })).child(avatar).child(label)
            }
        }
    }
}
