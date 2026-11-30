//! The profile card that opens when a person's avatar is hovered, as the
//! official client's: who they are, their presence and hours, how to reach
//! them, and a way into the organization view. Its data comes from the
//! People Cards service, fetched once per person per session.

use std::time::Duration;

use super::*;
use crate::api::{PeopleCard, PersonRef};
use crate::ui::hover_intent::Tick;

/// The card as it is open: whose and where.
#[derive(Clone)]
pub(super) struct ProfileCardState {
    pub(super) user_id: String,
    pub(super) name: String,
    pub(super) pos: gpui::Point<Pixels>,
}

/// The pointer rests this long on an avatar before the card opens.
const OPEN_DELAY: Duration = Duration::from_millis(550);

impl AppRoot {
    pub(super) fn profile_hover_intent() -> HoverIntent {
        HoverIntent::default().with_open_delay(OPEN_DELAY)
    }

    /// An avatar (or name) that opens the card: wraps `el` so hovering it
    /// arms the card for this person at the pointer. `key` tells this
    /// placement from the same person's others (two messages of theirs in
    /// one transcript): element ids must be unique, or gpui's hover
    /// tracking flips between the twins every frame.
    pub(in crate::ui) fn person_anchor(&self, el: AnyElement, id: String, name: String, key: &str, cx: &mut Context<Self>) -> AnyElement {
        if id.is_empty() || id == self.my_id {
            return el;
        }
        let (hover_id, hover_name) = (id.clone(), name);
        div()
            .id(SharedString::from(format!("person-anchor-{key}-{id}")))
            .flex_none()
            .on_hover(cx.listener(move |this, hovered: &bool, window, cx| {
                this.person_anchor_hover(&hover_id, &hover_name, *hovered, window.mouse_position(), cx);
            }))
            .child(el)
            .into_any_element()
    }

    /// The pointer came onto, or left, a person's avatar.
    pub(in crate::ui) fn person_anchor_hover(&mut self, id: &str, name: &str, hovered: bool, pos: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        if hovered {
            let changed = self.profile_pending.as_ref().map(|(pid, _, _)| pid != id).unwrap_or(true);
            if changed && self.profile_card.as_ref().is_some_and(|c| c.user_id != id) {
                // Straight from one avatar to another: the card follows.
                self.profile_card = None;
                self.profile_hover.reset();
            }
            self.profile_pending = Some((id.to_string(), name.to_string(), pos));
            // Looked up as the pointer arrives, so the answer is usually
            // in by the time the card opens.
            self.ensure_people_card(id, name, cx);
            if self.profile_hover.note_anchor(true, false) {
                cx.notify();
            }
        } else if self.profile_pending.as_ref().is_some_and(|(pid, _, _)| pid == id) && self.profile_hover.note_anchor(false, false) {
            cx.notify();
        }
    }

    /// Once per frame: open the card once the pointer has rested, close it
    /// once the pointer has left it and its avatar.
    pub(super) fn tick_profile_hover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pointer = window.mouse_position();
        match self.profile_hover.tick(false, pointer, None) {
            Tick::Closed => {
                if self.profile_card.take().is_some() {
                    cx.notify();
                }
                self.profile_pending = None;
            }
            Tick::Waiting => window.request_animation_frame(),
            Tick::Idle => {}
        }
        if self.profile_card.is_none() && self.profile_hover.is_open() {
            if let Some((id, name, pos)) = self.profile_pending.clone() {
                self.overlays_pane = self.pane;
                self.profile_card = Some(ProfileCardState { user_id: id.clone(), name: name.clone(), pos });
                self.reply_open = None;
                self.ensure_people_card(&id, &name, cx);
                cx.notify();
            }
        }
    }

    /// The official client asks the card service on every hover; ours asks
    /// again once its answer is a minute old (presence and the calendar
    /// move), the old card standing in until the new one is in.
    pub(super) fn ensure_people_card(&mut self, id: &str, name: &str, cx: &mut Context<Self>) {
        const FRESH: Duration = Duration::from_secs(60);
        let fresh = self.people_cards_at.get(id).is_some_and(|at| at.elapsed() < FRESH);
        if fresh || !self.people_loading.insert(id.to_string()) {
            return;
        }
        // Their presence is Teams' own, read here for someone whose changes
        // are not pushed (nobody the sidebar or the open chat shows).
        let mri = format!("8:orgid:{id}");
        if !self.presence_subscribed.contains(&mri) {
            let client = self.client.clone();
            self.spawn_api(cx, async move { client.get_presence(&[mri]).await }, |this, result, cx| match result {
                Ok(entries) => {
                    this.take_presence(entries);
                    cx.notify();
                }
                Err(e) => log::warn!("presence for a card: {e:#}"),
            });
        }
        let client = self.client.clone();
        let (uid, uname) = (id.to_string(), name.to_string());
        let key = uid.clone();
        let known = self.externals.get(id).cloned();
        self.spawn_api(
            cx,
            async move {
                let mut card = client.people_card(PersonRef { id: &uid, name: &uname, email: None }).await?;
                // Someone from another organisation: the card service knows
                // nothing of them (an empty card), and the federated lookup
                // has their address and organisation. Asked here when the
                // sidebar's resolution didn't (a name cached from before).
                if card.email.is_empty() {
                    let ext = match known {
                        Some(k) => Some(k),
                        None => {
                            let mri = format!("8:orgid:{uid}");
                            client.fetch_profile_details(std::slice::from_ref(&mri)).await.ok().and_then(|mut m| m.remove(&mri))
                        }
                    };
                    if let Some(ext) = ext {
                        card.email = ext.email.unwrap_or_default();
                        if card.department.is_empty() {
                            card.department = ext.organisation.unwrap_or_default();
                        }
                    }
                }
                Ok(card)
            },
            move |this, result, cx| {
                this.people_loading.remove(&key);
                match result {
                    Ok(card) => {
                        this.people_cards_at.insert(key.clone(), std::time::Instant::now());
                        this.people_cards.insert(key, card);
                        cx.notify();
                    }
                    Err(e) => log::warn!("profile card for {key}: {e:#}"),
                }
            },
        );
    }

    pub(super) fn ensure_org_chart(&mut self, id: &str, name: &str, cx: &mut Context<Self>) {
        if self.org_charts.contains_key(id) || !self.people_loading.insert(format!("org:{id}")) {
            return;
        }
        let client = self.client.clone();
        let (uid, uname) = (id.to_string(), name.to_string());
        let key = uid.clone();
        self.spawn_api(
            cx,
            async move { client.org_chart(PersonRef { id: &uid, name: &uname, email: None }).await },
            move |this, result, cx| {
                this.people_loading.remove(&format!("org:{key}"));
                match result {
                    Ok(org) => {
                        this.fetch_avatars_for(org::org_people_ids(&org), cx);
                        this.org_charts.insert(key, org);
                        cx.notify();
                    }
                    Err(e) => log::warn!("org chart for {key}: {e:#}"),
                }
            },
        );
    }

    /// Open (or start) the 1:1 chat with the card's person.
    pub(super) fn message_person(&mut self, id: &str, name: &str, cx: &mut Context<Self>) {
        let person = Person { object_id: id.to_string(), display_name: name.to_string(), email: None };
        self.profile_card = None;
        self.profile_hover.reset();
        self.open_person_chat(&person, cx);
    }

    /// A person's dot on their card, as the official client's card has it:
    /// Teams' own presence, the sidebar's (its card asks the card service
    /// for none), so the two never differ. (They did on 2026-11-30: out of
    /// office in the sidebar by their calendar, offline on the card, whose
    /// service knew only that their automatic replies were off.) The card
    /// service's, where Teams has said nothing of them yet.
    pub(super) fn card_presence(&self, id: &str, card: Option<&PeopleCard>) -> Option<String> {
        self.presence_by_id.get(id).cloned().or_else(|| card.map(|c| c.availability.clone()).filter(|a| !a.is_empty()))
    }

    pub(super) fn render_profile_card(&self, state: ProfileCardState, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::current(cx);
        let card = self.people_cards.get(&state.user_id).cloned();
        let name = card.as_ref().map(|c| c.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| state.name.clone());
        let availability = self.card_presence(&state.user_id, card.as_ref());
        let directory = self.directory.get(&state.user_id);
        let known = |from_card: fn(&PeopleCard) -> &str, from_directory: fn(&crate::api::models::Profile) -> &str| -> Option<String> {
            card.as_ref()
                .map(from_card)
                .filter(|s| !s.is_empty())
                .or_else(|| directory.map(from_directory).filter(|s| !s.is_empty()))
                .map(str::to_string)
        };
        let title = known(|c| &c.title, |p| &p.title);
        let department = known(|c| &c.department, |p| &p.department);
        let (uid, uname) = (state.user_id.clone(), name.clone());
        let hover_bg = t.overlay;
        let action = |id: &'static str, glyph: &'static str, label: &'static str| {
            v_flex()
                .id(id)
                .w(px(56.))
                .py(px(6.))
                .gap(px(3.))
                .items_center()
                .rounded(px(7.))
                .cursor_pointer()
                .hover(move |d| d.bg(hover_bg))
                .active(|d| d.opacity(0.7))
                .child(icon(glyph, 16., t.text_secondary))
                .child(div().text_size(px(10.5)).text_color(t.text_tertiary).child(label))
        };
        let header = h_flex()
            .px(px(14.))
            .pt(px(14.))
            .gap(px(12.))
            .items_center()
            .child(
                div()
                    .relative()
                    .flex_none()
                    .child(self.look().avatar_el(&self.shown_name(&name), &state.user_id, Some(&state.user_id), 56.))
                    .child(presence_badge(availability.as_deref(), 16., t.raised, &t).absolute().right(px(-1.)).bottom(px(-1.))),
            )
            .child(
                v_flex()
                    .min_w_0()
                    .gap(px(1.))
                    .child(div().map(|d| self.name_clip(d)).text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child(self.name_el(&name)))
                    .children(title.map(|title| div().min_w_0().truncate().text_size(px(12.)).text_color(t.text_secondary).child(title)))
                    .children(department.map(|department| div().text_size(px(12.)).text_color(t.text_tertiary).child(department))),
            );
        let tabs = h_flex()
            .px(px(14.))
            .pt(px(8.))
            .gap(px(2.))
            .child(action("profile-chat", "reply", "Chat").on_click(cx.listener({
                let (uid, uname) = (uid.clone(), uname.clone());
                move |this, _, _, cx| this.message_person(&uid, &uname, cx)
            })))
            .child(action("profile-org", "users", "Org").on_click(cx.listener({
                let (uid, uname) = (uid.clone(), uname.clone());
                move |this, _, _, cx| this.open_org_modal(&uid, &uname, org::OrgTab::Organization, cx)
            })));
        let body: AnyElement = match card.as_ref() {
            Some(c) => self.render_card_body(&state.user_id, c, &t, cx),
            None => Self::render_card_skeleton(&t),
        };
        let panel = v_flex()
            .id("profile-card-panel")
            .w(px(340.))
            .pb(px(12.))
            .map(|d| t.glass(d))
            .rounded(px(12.))
            .occlude()
            .child(zone_recorder(&self.profile_hover.panel_zone))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if this.profile_hover.note_panel(*hovered, false) {
                    cx.notify();
                }
            }))
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(header)
            .child(tabs)
            .child(body);
        overlay::Overlay::hover_card("profile-card", state.pos + gpui::point(px(0.), px(14.)), 65).render(
            panel.into_any_element(),
            overlay::Layer::ProfileCard,
            cx,
        )
    }

    /// Copy an address to the clipboard, and show it copied for a moment.
    fn copy_email(&mut self, email: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(email.clone()));
        self.copied_email = Some(email);
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(1500)).await;
            this.update(cx, |this, cx| {
                this.copied_email = None;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The card's body before its answer is in: the facts box and the
    /// contact lines as bars where the text will be.
    fn render_card_skeleton(t: &Theme) -> AnyElement {
        let bar = |w: f32| h_flex().gap(px(8.)).items_center().h(px(16.)).child(div().size(px(13.)).rounded_full().bg(t.overlay)).child(div().w(px(w)).h(px(10.)).rounded(px(5.)).bg(t.overlay));
        let facts = v_flex().mx(px(14.)).mt(px(10.)).px(px(12.)).py(px(8.)).gap(px(6.)).rounded(px(8.)).bg(t.inset).child(bar(150.)).child(bar(120.));
        let contact = v_flex()
            .px(px(14.))
            .pt(px(10.))
            .gap(px(6.))
            .child(div().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child("Contact"))
            .child(bar(180.))
            .child(bar(110.))
            .child(bar(140.));
        v_flex().child(facts).child(contact).into_any_element()
    }

    /// The card's facts: presence and hours, then how to reach them.
    pub(super) fn render_card_body(&self, id: &str, c: &PeopleCard, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let mut lines: Vec<String> = Vec::new();
        // "Last seen 53 m ago · Free"
        let seen = chrono::DateTime::parse_from_rfc3339(&c.last_active)
            .ok()
            .map(|at| at.with_timezone(&chrono::Utc))
            .map(|at| {
                let ago = chrono::Utc::now().signed_duration_since(at);
                match ago.num_minutes() {
                    m if m < 1 => "Active now".to_string(),
                    m if m < 60 => format!("Last seen {m} m ago"),
                    m if m < 60 * 24 => format!("Last seen {} h ago", m / 60),
                    m => format!("Last seen {} d ago", m / (60 * 24)),
                }
            });
        // While their automatic replies are on, that and when they end, as
        // the official client's card says it: "Out of office until 7:00 PM".
        // Out of office by their calendar alone (no replies on), it says
        // "Out of office" in place of when they are next free.
        let status = match &c.out_of_office {
            Some(away) => Some(match away.until.map(|until| until.with_timezone(&chrono::Local)) {
                Some(until) if until.date_naive() == chrono::Local::now().date_naive() => format!("Out of office until {}", until.format("%-I:%M %p")),
                Some(until) => format!("Out of office until {}", until.format("%b %d")),
                None => "Out of office".to_string(),
            }),
            None if self.presence_by_id.get(id).is_some_and(|a| a == "OutOfOffice") => Some("Out of office".to_string()),
            None => c.next_availability(chrono::Utc::now(), *chrono::Local::now().offset()),
        };
        // Their reply, over the facts as the official client's card has
        // it: two lines of it, and the rest on a click.
        let note = c.out_of_office.as_ref().map(|away| away.note.clone()).filter(|note| !note.is_empty()).map(|note| {
            let mark = presence_color(Some("OutOfOffice"), t);
            let open = self.reply_open.as_deref() == Some(c.email.as_str());
            let long = note.chars().count() > 90 || note.contains('\n');
            let who = c.email.clone();
            h_flex()
                .id("profile-reply")
                .mx(px(14.))
                .mt(px(10.))
                .items_start()
                .rounded(px(8.))
                .overflow_hidden()
                .bg(t.inset)
                .child(div().w(px(3.)).flex_none().self_stretch().bg(mark))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .px(px(10.))
                        .py(px(8.))
                        .gap(px(2.))
                        .text_size(px(12.))
                        .child(div().font_weight(FontWeight::MEDIUM).text_color(mark).child("Out of office"))
                        // (Closed, it is one run of words: a reply's own line breaks
                        // would each count as a line, uncut.)
                        .child(if open { div().text_color(t.text).child(note) } else { div().text_color(t.text).line_clamp(2).child(note.split_whitespace().collect::<Vec<_>>().join(" ")) })
                        .when(long, |d| d.child(div().text_color(t.link()).child(if open { "See less" } else { "See more" }))),
                )
                .when(long, |d| {
                    d.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                        this.reply_open = if this.reply_open.as_deref() == Some(who.as_str()) { None } else { Some(who.clone()) };
                        cx.notify();
                    }))
                })
        });
        match (seen, status) {
            (Some(a), Some(b)) => lines.push(format!("{a} · {b}")),
            (Some(a), None) => lines.push(a),
            (None, Some(b)) => lines.push(b),
            (None, None) => {}
        }
        let hours = |s: &str| chrono::NaiveTime::parse_from_str(s, "%H:%M:%S%.f").ok().map(|t| t.format("%-I:%M %p").to_string());
        if let (Some(a), Some(b)) = (hours(&c.work_start), hours(&c.work_end)) {
            lines.push(format!("Work hours: {a} - {b}"));
        }
        // Their local time, and how it relates to ours.
        let clock = c.tz_offset_hours.map(|offset| {
            let theirs = chrono::Utc::now() + chrono::Duration::minutes((offset * 60.) as i64);
            let ours_offset = chrono::Local::now().offset().local_minus_utc() as f32 / 3600.;
            let diff = offset - ours_offset;
            let rel = if diff.abs() < 0.01 {
                "Same time zone as you".to_string()
            } else {
                let h = diff.abs();
                let n = if h.fract() == 0. { format!("{}", h as i64) } else { format!("{h:.1}") };
                format!("{n} h {}", if diff > 0. { "ahead of you" } else { "behind you" })
            };
            format!("{} · {rel}", theirs.format("%-I:%M %p"))
        });
        let fact = |glyph: &'static str, text: String, muted: bool| {
            h_flex()
                .gap(px(8.))
                .items_center()
                .child(icon(glyph, 13., t.text_tertiary))
                .child(div().min_w_0().truncate().text_size(px(12.)).text_color(if muted { t.text_secondary } else { t.text }).child(text))
        };
        let has_facts = !lines.is_empty() || clock.is_some();
        let mut facts = v_flex().mx(px(14.)).mt(px(10.)).px(px(12.)).py(px(8.)).gap(px(6.)).rounded(px(8.)).bg(t.inset);
        for line in lines {
            facts = facts.child(fact("clock", line, false));
        }
        if let Some(clock) = clock {
            facts = facts.child(fact("clock", clock, true));
        }
        let mut contact = v_flex().px(px(14.)).pt(px(10.)).gap(px(6.));
        contact = contact.child(div().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child("Contact"));
        if !c.email.is_empty() {
            // The address, with a button that copies it (a check for a
            // moment after).
            let copied = self.copied_email.as_deref() == Some(c.email.as_str());
            let hover_bg = t.overlay;
            let email = c.email.clone();
            contact = contact.child(
                fact("send", c.email.clone(), false).child(
                    div()
                        .id("profile-copy-email")
                        .flex_none()
                        .p(px(3.))
                        .rounded(px(5.))
                        .cursor_pointer()
                        .hover(move |d| d.bg(hover_bg))
                        .child(if copied { icon("check", 13., t.success) } else { icon("copy", 13., t.text_tertiary) })
                        .on_click(cx.listener(move |this, _, _, cx| this.copy_email(email.clone(), cx))),
                ),
            );
        }
        if !c.phone.is_empty() {
            contact = contact.child(fact("phone", c.phone.clone(), false));
        }
        if !c.office.is_empty() {
            contact = contact.child(fact("map-pin", c.office.clone(), false));
        }
        if !c.manager_name.is_empty() {
            contact = contact.child(fact("users", format!("Reports to {}", c.manager_name), true));
        }
        // Nothing known of their presence or hours (someone from another
        // organisation): no empty box for it.
        v_flex().children(note).when(has_facts, |d| d.child(facts)).child(contact).into_any_element()
    }
}
