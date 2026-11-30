use super::*;

impl AppRoot {
    /// Ours, plus everyone the sidebar and the open chat show a dot for.
    pub(super) fn refresh_presence(&mut self, cx: &mut Context<Self>) {
        let client = self.client.clone();
        let me = format!("8:orgid:{}", self.my_id);
        let mut ids: Vec<String> = Vec::new();
        for c in self.folders.iter().flat_map(|f| f.chats.iter()).chain(self.recent.iter().take(80)) {
            ids.extend(c.user_id.iter().cloned());
        }
        if let Some(chat) = chat!(self).selected.as_deref().and_then(|id| self.find_chat(id)) {
            ids.extend(chat.member_ids.iter().take(40).cloned());
        }
        ids.retain(|id| *id != self.my_id);
        ids.sort();
        ids.dedup();
        let mut mris = vec![me];
        mris.extend(ids.iter().map(|id| format!("8:orgid:{id}")));
        // Subscribe to whoever is new to the list: their changes are then
        // pushed (the poll stays as the backstop and the first read).
        if let Some(surl) = self.trouter_surl.clone() {
            let fresh: Vec<String> = mris.iter().filter(|m| !self.presence_subscribed.contains(*m)).cloned().collect();
            if !fresh.is_empty() {
                let purge = self.presence_subscribed.is_empty();
                self.presence_subscribed.extend(fresh.iter().cloned());
                let (client, endpoint) = (self.client.clone(), self.endpoint_id.clone());
                self.spawn_api(cx, async move { client.subscribe_presence(&endpoint, &surl, &fresh, purge).await }, |_, result, _| {
                    if let Err(e) = result {
                        log::warn!("presence subscription: {e:#}");
                    }
                });
            }
        }
        self.spawn_api(cx, async move { client.get_presence(&mris).await }, move |this, result, cx| match result {
            Ok(entries) => {
                this.take_presence(entries);
                cx.notify();
            }
            Err(e) => log::warn!("presence: {e:#}"),
        });
    }

    /// What a presence read answered: ours, and each other person's dot.
    pub(super) fn take_presence(&mut self, entries: Vec<crate::api::models::PresenceEntry>) {
        let me = format!("8:orgid:{}", self.my_id);
        for entry in entries {
            if entry.mri == me {
                self.my_presence = entry.presence;
                continue;
            }
            if let (Some(id), Some(presence)) = (entry.mri.strip_prefix("8:orgid:"), entry.presence) {
                self.note_presence(id, &presence);
            }
        }
    }

    /// Someone's presence as read or pushed: their dot, and when they
    /// were last active (their card's "Last seen").
    pub(super) fn note_presence(&mut self, id: &str, presence: &crate::api::models::Presence) {
        if let Some(availability) = presence.shown_availability() {
            self.presence_by_id.insert(id.to_string(), availability);
        }
        match presence.last_active_time.as_deref().filter(|at| !at.is_empty()) {
            Some(at) => self.last_active_by_id.insert(id.to_string(), at.to_string()),
            None => self.last_active_by_id.remove(id),
        };
    }

    /// Run a presence write, then re-read our presence.
    pub(super) fn presence_write<F>(&mut self, what: &'static str, fut: F, cx: &mut Context<Self>)
    where
        F: std::future::Future<Output = anyhow::Result<()>> + Send + 'static,
    {
        self.spawn_api(cx, fut, move |this, result, cx| {
            if let Err(e) = result {
                this.status = Some(format!("Couldn't {what}: {e}"));
            }
            this.refresh_presence(cx);
        });
    }

    pub(super) fn set_my_availability(&mut self, availability: &'static str, duration: PresenceDuration, cx: &mut Context<Self>) {
        let client = self.client.clone();
        let expires = duration.expires_at();
        self.presence_menu = None;
        self.duration_dialog = None;
        self.presence_write("set status", async move { client.set_availability(availability, expires.as_deref()).await }, cx);
    }

    pub(super) fn reset_my_availability(&mut self, cx: &mut Context<Self>) {
        let client = self.client.clone();
        self.presence_menu = None;
        self.presence_write("reset status", async move { client.reset_availability().await }, cx);
    }

    pub(super) fn save_status_message(&mut self, cx: &mut Context<Self>) {
        let text = self.status_input.read(cx).value().trim().to_string();
        self.status_editing = false;
        let client = self.client.clone();
        self.presence_write("set the status message", async move { client.publish_note(&text, None).await }, cx);
    }

    pub(super) fn clear_status_message(&mut self, cx: &mut Context<Self>) {
        let client = self.client.clone();
        self.presence_write("clear the status message", async move { client.publish_note("", None).await }, cx);
    }

    /// 1 = Office, 2 = Remote, 0 = clear; set ones lapse at the end of the day.
    pub(super) fn set_my_work_location(&mut self, location: u8, cx: &mut Context<Self>) {
        let client = self.client.clone();
        let expires = (location != 0).then(|| end_of_local_day().to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
        self.presence_write("set the work location", async move { client.set_work_location(location, expires.as_deref()).await }, cx);
    }

    /// Forget the account and start over at the sign-in window. Signing in
    /// happens before the UI exists (a blocking GTK loop that can't nest in
    /// the running app), so the app relaunches itself: the new process shows
    /// the sign-in window and opens the client, and this one exits.
    pub(super) fn sign_out(&mut self, cx: &mut Context<Self>) {
        if let Err(e) = crate::auth::Session::delete() {
            self.status = Some(format!("Couldn't sign out: {e}"));
            cx.notify();
            return;
        }
        match std::env::current_exe().and_then(|exe| std::process::Command::new(exe).args(std::env::args_os().skip(1)).spawn()) {
            Ok(_) => log::info!("signed out; relaunching for sign-in"),
            Err(e) => log::warn!("signed out, but couldn't relaunch for sign-in ({e}); start the app again"),
        }
        cx.quit();
    }

    pub(in crate::ui) fn open_presence_menu(&mut self, pos: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        self.presence_menu = Some(pos);
        self.presence_submenu = None;
        self.status_editing = false;
        self.refresh_presence(cx);
        cx.notify();
    }

    /// The avatar menu, laid out like the official client's: who and how,
    /// then a status row and a work-location row whose submenus open beside
    /// them on hover, the status message, and Sign out.
    pub(super) fn render_presence_menu(&self, pos: gpui::Point<Pixels>, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::current(cx);
        let hover_bg = t.overlay;
        let presence = self.my_presence.clone().unwrap_or_default();
        let availability = presence.shown_availability();
        let note = presence.note.as_ref().map(|n| html_to_text(&n.message).trim().to_string()).unwrap_or_default();
        let location = presence.work_location.as_ref().and_then(|w| w.location.clone());
        let row = |id: &'static str, label: &str| menu::row(&t, id, label.to_string());
        let panel = |menu: gpui::Stateful<gpui::Div>| menu.on_mouse_move(cx.listener(|_, _, _, cx| cx.notify()));
        // Hovering a plain row puts any submenu away; hovering a submenu's
        // row brings that one out.
        let close_sub = || {
            cx.listener(|this, hovered: &bool, _, cx| {
                if *hovered && this.presence_submenu.is_some() {
                    this.presence_submenu = None;
                    cx.notify();
                }
            })
        };
        let open_sub = |which: PresenceSub| {
            cx.listener(move |this, hovered: &bool, _, cx| {
                if *hovered && this.presence_submenu != Some(which) {
                    this.presence_submenu = Some(which);
                    cx.notify();
                }
            })
        };
        let toggle_sub = |which: PresenceSub| {
            cx.listener(move |this, _, _, cx| {
                this.presence_submenu = if this.presence_submenu == Some(which) { None } else { Some(which) };
                cx.notify();
            })
        };
        let chevron = || icon("chevron-right", 13., t.text_tertiary);

        let mut menu = menu::panel(&t).w(px(260.));
        // Header: who and how.
        menu = menu.child(
            h_flex()
                .gap(px(10.))
                .items_center()
                .px(px(10.))
                .py(px(8.))
                .child(self.look().avatar_el(&self.shown_name(&self.my_name), &self.my_id, Some(&self.my_id), 36.))
                .child(
                    v_flex()
                        .min_w_0()
                        .child(div().map(|d| self.name_clip(d)).text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).child(self.name_el(&self.my_name)))
                        .child(div().text_size(px(12.)).text_color(t.text_secondary).child(if note.is_empty() { "No status message".to_string() } else { note.clone() })),
                ),
        );
        menu = menu.child(menu::separator(&t));
        // Status: the current one, submenu to change it.
        let status_open = self.presence_submenu == Some(PresenceSub::Status);
        menu = menu.child(
            row("presence-status", availability_label(availability.as_deref()))
                .relative()
                .when(status_open, |d| d.bg(hover_bg))
                .child(div().flex_1())
                .child(presence_dot(availability.as_deref(), 8., &t))
                .child(chevron())
                .child(zone_recorder(&self.status_row_zone))
                .on_hover(open_sub(PresenceSub::Status))
                .on_mouse_down(gpui::MouseButton::Left, toggle_sub(PresenceSub::Status)),
        );
        // Status message.
        if self.status_editing {
            menu = menu.child(
                div()
                    .px(px(10.))
                    .py(px(4.))
                    .child(Input::new(&self.status_input))
                    .child(div().pt(px(2.)).text_size(px(11.)).text_color(t.text_ghost).child("Enter saves · Esc cancels")),
            );
        } else {
            let note_for_edit = note.clone();
            menu = menu.child(
                row("presence-note", if note.is_empty() { "Set status message" } else { "Edit status message" })
                    .on_hover(close_sub())
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.status_editing = true;
                            this.presence_submenu = None;
                            this.pending_prefill_status = Some(note_for_edit.clone());
                            cx.notify();
                        }),
                    ),
            );
            if !note.is_empty() {
                menu = menu.child(row("presence-note-clear", "Clear status message").on_hover(close_sub()).on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|this, _, _, cx| this.clear_status_message(cx)),
                ));
            }
        }
        // Work location: the current one, submenu to change it.
        let location_open = self.presence_submenu == Some(PresenceSub::Location);
        menu = menu.child(
            row("presence-location", "Work location")
                .relative()
                .when(location_open, |d| d.bg(hover_bg))
                .child(div().flex_1())
                .child(div().text_color(t.text_secondary).child(location.clone().unwrap_or_else(|| "Not set".into())))
                .child(chevron())
                .child(zone_recorder(&self.location_row_zone))
                .on_hover(open_sub(PresenceSub::Location))
                .on_mouse_down(gpui::MouseButton::Left, toggle_sub(PresenceSub::Location)),
        );
        menu = menu.child(menu::separator(&t));
        menu = menu.child(row("presence-sign-out", "Sign out").text_color(t.danger).on_hover(close_sub()).on_mouse_down(
            gpui::MouseButton::Left,
            cx.listener(|this, _, _, cx| this.sign_out(cx)),
        ));

        // The submenu beside its row (the row's bounds come from the frame
        // that opened it).
        let submenu = match self.presence_submenu {
            Some(PresenceSub::Status) => self.status_row_zone.get().map(|bounds| {
                let mut sub = menu::panel(&t).w(px(220.));
                for (key, label) in AVAILABILITIES {
                    let current = availability.as_deref() == Some(key);
                    sub = sub.child(
                        row("presence-choice", label)
                            .child(div().flex_1())
                            .when(current, |d| d.child(icon("check", 13., t.accent)))
                            .child(div().size(px(8.)).rounded_full().bg(presence_color(Some(key), &t)))
                            .on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(move |this, _, _, cx| this.set_my_availability(key, PresenceDuration::UntilReset, cx)),
                            ),
                    );
                }
                // "Duration" opens the dialog with the current status drafted.
                let drafted = AVAILABILITIES
                    .iter()
                    .find(|(key, _)| availability.as_deref() == Some(key))
                    .map(|(key, _)| *key)
                    .unwrap_or("Busy");
                sub = sub
                    .child(menu::separator(&t))
                    .child(row("presence-duration", "Duration").on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.close_layer(overlay::Layer::PresenceMenu, cx);
                            this.presence_submenu = None;
                            this.duration_dialog =
                                Some(DurationDraft { availability: drafted, reset_after: PresenceDuration::Minutes(30) });
                            cx.notify();
                        }),
                    ))
                    .child(row("presence-reset", "Reset status").on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.reset_my_availability(cx)),
                    ));
                (bounds, sub)
            }),
            Some(PresenceSub::Location) => self.location_row_zone.get().map(|bounds| {
                let loc = location.as_deref();
                let mut sub = menu::panel(&t).w(px(160.));
                for (code, label, on) in [(1u8, "Office", loc == Some("Office")), (2u8, "Remote", loc == Some("Remote"))] {
                    sub = sub.child(
                        row("presence-location-choice", label)
                            .child(div().flex_1())
                            .when(on, |d| d.child(icon("check", 13., t.accent)))
                            .on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(move |this, _, _, cx| this.set_my_work_location(code, cx)),
                            ),
                    );
                }
                if loc.is_some() {
                    sub = sub.child(menu::separator(&t)).child(
                        row("presence-location-clear", "Clear work location").on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener(move |this, _, _, cx| this.set_my_work_location(0, cx)),
                        ),
                    );
                }
                (bounds, sub)
            }),
            None => None,
        }
        .map(|(bounds, sub)| {
            gpui::deferred(
                gpui::anchored()
                    .position(gpui::point(bounds.right() - px(2.), bounds.top() - px(5.)))
                    .snap_to_window_with_margin(gpui::Edges::all(px(8.)))
                    .child(crate::ui::motion::pop_in(SharedString::from(format!("presence-sub-in-{}", self.presence_submenu == Some(PresenceSub::Status))), panel(sub), -4., 0.)),
            )
            .with_priority(61)
        });

        overlay::Overlay::popover("presence-menu", pos, 60)
            .anchor(gpui::Anchor::BottomLeft)
            .pop(0., 4.)
            .sibling(submenu.map(gpui::IntoElement::into_any_element))
            .render(
                panel(menu).into_any_element(),
                overlay::Layer::PresenceMenu,
                cx,
            )
    }

    /// The "Set status duration" dialog: a status and how long until it
    /// resets, applied together by Done.
    pub(super) fn render_duration_dialog(&self, draft: DurationDraft, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::current(cx);
        let hover_bg = t.overlay;
        let label = |text: &str| div().text_size(px(12.)).text_color(t.text_tertiary).child(text.to_string());
        let chip = move |label: &str, on: bool| {
            h_flex()
                .gap(px(6.))
                .items_center()
                .px(px(10.))
                .py(px(5.))
                .rounded(px(6.))
                .text_size(px(13.))
                .cursor_pointer()
                .border_1()
                .border_color(if on { t.accent } else { t.border })
                .when(on, |d| d.text_color(t.link()))
                .hover(move |d| d.bg(hover_bg))
                .child(label.to_string())
        };
        let mut statuses = h_flex().flex_wrap().gap(px(6.));
        for (key, name) in AVAILABILITIES {
            let on = draft.availability == key;
            statuses = statuses.child(
                chip(name, on)
                    .child(div().size(px(8.)).rounded_full().bg(presence_color(Some(key), &t)))
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            if let Some(d) = this.duration_dialog.as_mut() {
                                d.availability = key;
                                cx.notify();
                            }
                        }),
                    ),
            );
        }
        let mut durations = h_flex().flex_wrap().gap(px(6.));
        for choice in PresenceDuration::CHOICES {
            durations = durations.child(chip(choice.label(), draft.reset_after == choice).on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    if let Some(d) = this.duration_dialog.as_mut() {
                        d.reset_after = choice;
                        cx.notify();
                    }
                }),
            ));
        }
        let button = move |text: &str, primary: bool| {
            div()
                .px(px(14.))
                .py(px(6.))
                .rounded(px(6.))
                .text_size(px(13.))
                .cursor_pointer()
                .border_1()
                .border_color(if primary { t.accent } else { t.border })
                .when(primary, |d| d.bg(t.accent).text_color(gpui::white()))
                .when(!primary, |d| d.hover(move |d| d.bg(hover_bg)))
                .child(text.to_string())
        };
        let panel = v_flex()
                    .w(px(440.))
                    .max_w_full()
                    .map(|d| t.glass_dialog(d))
                    .rounded(px(12.))
                    .border_1()
                    .border_color(t.border_strong)
                    .on_mouse_move(cx.listener(|_, _, _, cx| cx.notify()))
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .px(px(20.))
                            .pt(px(16.))
                            .pb(px(8.))
                            .text_size(px(16.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Set status duration"),
                    )
                    .child(v_flex().px(px(20.)).py(px(6.)).gap(px(6.)).child(label("Status")).child(statuses))
                    .child(v_flex().px(px(20.)).py(px(6.)).gap(px(6.)).child(label("Reset status after")).child(durations))
                    .child(
                        h_flex()
                            .justify_end()
                            .gap(px(8.))
                            .px(px(20.))
                            .pt(px(12.))
                            .pb(px(16.))
                            .child(button("Cancel", false).on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.close_layer(overlay::Layer::DurationDialog, cx);
                                }),
                            ))
                            .child(button("Done", true).on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    this.set_my_availability(draft.availability, draft.reset_after, cx);
                                }),
                            )),
                    );
        overlay::Overlay::modal("duration-dialog").render(
            panel.into_any_element(),
            overlay::Layer::DurationDialog,
            cx,
        )
    }
}
