//! The profile card that opens when a person's avatar is hovered, as the
//! official client's: who they are, their presence and hours, how to reach
//! them, and an org chart tab. Its data comes from the People Cards
//! service, fetched once per person per session.

use std::time::Duration;

use super::*;
use crate::api::{OrgChart, OrgPerson, PeopleCard, PersonRef};
use crate::ui::hover_intent::Tick;

/// The card as it is open: whose, where, and which tab.
#[derive(Clone)]
pub(super) struct ProfileCardState {
    pub(super) user_id: String,
    pub(super) name: String,
    pub(super) pos: gpui::Point<Pixels>,
    pub(super) tab: CardTab,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum CardTab {
    Card,
    Org,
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
            if self.profile_hover.note_anchor(true, false) {
                cx.notify();
            }
        } else if self.profile_pending.as_ref().is_some_and(|(pid, _, _)| pid == id) {
            if self.profile_hover.note_anchor(false, false) {
                cx.notify();
            }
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
                self.profile_card = Some(ProfileCardState { user_id: id.clone(), name: name.clone(), pos, tab: CardTab::Card });
                self.ensure_people_card(&id, &name, cx);
                cx.notify();
            }
        }
    }

    fn ensure_people_card(&mut self, id: &str, name: &str, cx: &mut Context<Self>) {
        if self.people_cards.contains_key(id) || !self.people_loading.insert(id.to_string()) {
            return;
        }
        let client = self.client.clone();
        let (uid, uname) = (id.to_string(), name.to_string());
        let key = uid.clone();
        self.spawn_api(
            cx,
            async move { client.people_card(PersonRef { id: &uid, name: &uname, email: None }).await },
            move |this, result, cx| {
                this.people_loading.remove(&key);
                match result {
                    Ok(card) => {
                        this.people_cards.insert(key, card);
                        cx.notify();
                    }
                    Err(e) => log::warn!("profile card for {key}: {e:#}"),
                }
            },
        );
    }

    fn ensure_org_chart(&mut self, id: &str, name: &str, cx: &mut Context<Self>) {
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
                        this.fetch_avatars_for(org_people_ids(&org), cx);
                        this.org_charts.insert(key, org);
                        cx.notify();
                    }
                    Err(e) => log::warn!("org chart for {key}: {e:#}"),
                }
            },
        );
    }

    /// Open (or start) the 1:1 chat with the card's person.
    fn message_person(&mut self, id: &str, name: &str, cx: &mut Context<Self>) {
        let person = Person { object_id: id.to_string(), display_name: name.to_string(), email: None };
        self.profile_card = None;
        self.profile_hover.reset();
        self.open_person_chat(&person, cx);
    }

    pub(super) fn render_profile_card(&self, state: ProfileCardState, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::current(cx);
        let card = self.people_cards.get(&state.user_id).cloned();
        let name = card.as_ref().map(|c| c.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| state.name.clone());
        let availability = card
            .as_ref()
            .map(|c| c.availability.clone())
            .filter(|a| !a.is_empty())
            .or_else(|| self.presence_by_id.get(&state.user_id).cloned());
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
                    .child(
                        div()
                            .absolute()
                            .right(px(-1.))
                            .bottom(px(-1.))
                            .size(px(16.))
                            .rounded_full()
                            .bg(presence_color(availability.as_deref(), &t))
                            .border_2()
                            .border_color(t.raised),
                    ),
            )
            .child(
                v_flex()
                    .min_w_0()
                    .gap(px(1.))
                    .child(div().map(|d| self.name_clip(d)).text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child(self.name_el(&name)))
                    .children(card.as_ref().filter(|c| !c.title.is_empty()).map(|c| div().min_w_0().truncate().text_size(px(12.)).text_color(t.text_secondary).child(c.title.clone())))
                    .children(card.as_ref().filter(|c| !c.department.is_empty()).map(|c| div().text_size(px(12.)).text_color(t.text_tertiary).child(c.department.clone()))),
            );
        let tabs = h_flex()
            .px(px(14.))
            .pt(px(8.))
            .gap(px(2.))
            .child(action("profile-chat", "reply", "Chat").on_click(cx.listener({
                let (uid, uname) = (uid.clone(), uname.clone());
                move |this, _, _, cx| this.message_person(&uid, &uname, cx)
            })))
            .child(
                action("profile-org", "users", "Org")
                    .when(state.tab == CardTab::Org, |d| d.bg(t.sidebar_item_background))
                    .on_click(cx.listener({
                        let (uid, uname) = (uid.clone(), uname.clone());
                        move |this, _, _, cx| {
                            if let Some(c) = this.profile_card.as_mut() {
                                c.tab = if c.tab == CardTab::Org { CardTab::Card } else { CardTab::Org };
                            }
                            this.ensure_org_chart(&uid, &uname, cx);
                            cx.notify();
                        }
                    })),
            );
        let body: AnyElement = match (state.tab, card.as_ref()) {
            (CardTab::Org, _) => self.render_org_tab(&state.user_id, &t, cx),
            (CardTab::Card, Some(c)) => self.render_card_body(c, &t),
            (CardTab::Card, None) => div()
                .px(px(14.))
                .py(px(18.))
                .flex()
                .items_center()
                .gap(px(8.))
                .text_size(px(12.))
                .text_color(t.text_tertiary)
                .child(crate::ui::motion::spinner("profile-loading", 13., t.text_tertiary))
                .child("Looking them up…")
                .into_any_element(),
        };
        let panel = v_flex()
            .id("profile-card-panel")
            .w(px(340.))
            .pb(px(12.))
            .bg(t.raised)
            .rounded(px(12.))
            .border_1()
            .border_color(t.border_strong)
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

    /// The card's facts: presence and hours, then how to reach them.
    fn render_card_body(&self, c: &PeopleCard, t: &Theme) -> AnyElement {
        let mut lines: Vec<String> = Vec::new();
        // "Last seen 53 m ago · Free"
        let seen = chrono::DateTime::parse_from_rfc3339(&c.last_active)
            .ok()
            .map(|at| at.with_timezone(&chrono::Utc))
            .and_then(|at| {
                let ago = chrono::Utc::now().signed_duration_since(at);
                Some(match ago.num_minutes() {
                    m if m < 1 => "Active now".to_string(),
                    m if m < 60 => format!("Last seen {m} m ago"),
                    m if m < 60 * 24 => format!("Last seen {} h ago", m / 60),
                    m => format!("Last seen {} d ago", m / (60 * 24)),
                })
            });
        let status = match c.status_now.as_str() {
            "" => None,
            s => Some(if c.status_changes_at.starts_with("0001") {
                s.to_string()
            } else {
                match chrono::NaiveDateTime::parse_from_str(&c.status_changes_at, "%Y-%m-%dT%H:%M:%S%.f") {
                    Ok(until) => format!("{s} until {}", until.and_utc().with_timezone(&chrono::Local).format("%-I:%M %p")),
                    Err(_) => s.to_string(),
                }
            }),
        };
        if c.out_of_office {
            lines.push("Out of office".into());
        }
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
            contact = contact.child(fact("send", c.email.clone(), false));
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
        v_flex().child(facts).child(contact).into_any_element()
    }

    /// The org tab: the chain above, the person, their directs, and who
    /// they work with.
    fn render_org_tab(&self, user_id: &str, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let Some(org) = self.org_charts.get(user_id) else {
            return div()
                .px(px(14.))
                .py(px(18.))
                .flex()
                .items_center()
                .gap(px(8.))
                .text_size(px(12.))
                .text_color(t.text_tertiary)
                .child(crate::ui::motion::spinner("org-loading", 13., t.text_tertiary))
                .child("Loading the org chart…")
                .into_any_element();
        };
        let row = |p: &OrgPerson, highlight: bool, cx: &mut Context<Self>| {
            let (pid, pname) = (p.id.clone(), p.name.clone());
            h_flex()
                .id(SharedString::from(format!("org-{}", p.id)))
                .px(px(8.))
                .py(px(5.))
                .gap(px(8.))
                .items_center()
                .rounded(px(7.))
                .when(highlight, |d| d.bg(t.sidebar_item_background))
                .cursor_pointer()
                .hover(|d| d.bg(t.overlay))
                .child(self.look().avatar_el(&self.shown_name(&p.name), &p.id, Some(&p.id), 26.))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(div().min_w_0().truncate().text_size(px(12.5)).text_color(t.text).child(self.name_el(&p.name)))
                        .child(div().min_w_0().truncate().text_size(px(11.)).text_color(t.text_tertiary).child(p.title.clone())),
                )
                .when(p.reports > 0, |d| d.child(div().flex_none().text_size(px(11.)).text_color(t.text_ghost).child(format!("{}", p.reports))))
                .on_click(cx.listener(move |this, _, _, cx| {
                    // Walk the chart: the card moves to this person.
                    if let Some(c) = this.profile_card.as_mut() {
                        c.user_id = pid.clone();
                        c.name = pname.clone();
                    }
                    this.ensure_people_card(&pid, &pname, cx);
                    this.ensure_org_chart(&pid, &pname, cx);
                    cx.notify();
                }))
        };
        let label = |text: &'static str| div().px(px(8.)).pt(px(8.)).pb(px(2.)).text_size(px(11.)).text_color(t.text_tertiary).child(text);
        let mut list = v_flex().id("org-chart").px(px(6.)).max_h(px(380.)).overflow_y_scroll();
        if !org.chain.is_empty() {
            list = list.child(label("Reports to"));
            for p in &org.chain {
                list = list.child(row(p, false, cx));
            }
        }
        list = list.child(row(&org.person, true, cx));
        if !org.directs.is_empty() {
            list = list.child(label("Direct reports"));
            for p in &org.directs {
                list = list.child(row(p, false, cx));
            }
        }
        if !org.works_with.is_empty() {
            list = list.child(label("Works with"));
            for p in org.works_with.iter().take(8) {
                list = list.child(row(p, false, cx));
            }
        }
        list.into_any_element()
    }
}

/// Avatars for the chart's people, once the chart is in hand.
pub(super) fn org_people_ids(org: &OrgChart) -> Vec<String> {
    org.chain.iter().chain(org.directs.iter()).chain(org.works_with.iter().take(8)).map(|p| p.id.clone()).collect()
}
