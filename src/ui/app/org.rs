//! The organization view the official client opens from a profile card's
//! Org button: a modal over the app with the person's chain of managers,
//! their direct reports, and who they work with. A click on anyone moves
//! the view to them, with back, forward and home like a browser; the
//! Overview tab is the profile card's facts at full width.

use super::*;
use crate::api::{OrgChart, OrgPerson};

/// The view as it is open: whom it opened on, whom it shows, and the way
/// back.
#[derive(Clone)]
pub(super) struct OrgModalState {
    /// Whom the view opened on: where Home goes.
    home: (String, String),
    /// Whom it shows now: id and name.
    person: (String, String),
    back: Vec<(String, String)>,
    forward: Vec<(String, String)>,
    tab: OrgTab,
    /// The whole chain of managers, not only the two nearest.
    chain_expanded: bool,
    /// Which page of "You work with" shows.
    works_page: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum OrgTab {
    Overview,
    Organization,
}

/// Managers shown above the person before the rest fold into "Show more".
const CHAIN_SHOWN: usize = 2;
/// "You work with" cards per page.
const WORKS_PER_PAGE: usize = 4;
const CARD_W: f32 = 520.;

impl AppRoot {
    /// Open the view on a person, over whatever was showing.
    pub(super) fn open_org_modal(&mut self, id: &str, name: &str, tab: OrgTab, cx: &mut Context<Self>) {
        self.close_layer(overlay::Layer::ProfileCard, cx);
        let who = (id.to_string(), name.to_string());
        self.org_modal = Some(OrgModalState {
            home: who.clone(),
            person: who,
            back: Vec::new(),
            forward: Vec::new(),
            tab,
            chain_expanded: false,
            works_page: 0,
        });
        self.org_focus_pending = true;
        self.ensure_people_card(id, name, cx);
        self.ensure_org_chart(id, name, cx);
        cx.notify();
    }

    /// Move the view to another person.
    fn org_go(&mut self, id: &str, name: &str, cx: &mut Context<Self>) {
        let Some(m) = self.org_modal.as_mut() else { return };
        if m.person.0 == id {
            return;
        }
        let prev = std::mem::replace(&mut m.person, (id.to_string(), name.to_string()));
        m.back.push(prev);
        m.forward.clear();
        m.chain_expanded = false;
        m.works_page = 0;
        self.ensure_people_card(id, name, cx);
        self.ensure_org_chart(id, name, cx);
        cx.notify();
    }

    fn org_step(&mut self, back: bool, cx: &mut Context<Self>) {
        let Some(m) = self.org_modal.as_mut() else { return };
        let Some(next) = (if back { m.back.pop() } else { m.forward.pop() }) else { return };
        let prev = std::mem::replace(&mut m.person, next.clone());
        if back {
            m.forward.push(prev);
        } else {
            m.back.push(prev);
        }
        m.chain_expanded = false;
        m.works_page = 0;
        self.ensure_people_card(&next.0, &next.1, cx);
        self.ensure_org_chart(&next.0, &next.1, cx);
        cx.notify();
    }

    fn org_home(&mut self, cx: &mut Context<Self>) {
        let Some(home) = self.org_modal.as_ref().map(|m| m.home.clone()) else { return };
        self.org_go(&home.0, &home.1, cx);
    }

    pub(super) fn render_org_modal(&self, state: OrgModalState, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::current(cx);
        // As tall as the person needs, within the backdrop's margins.
        let max_h = window.viewport_size().height - px(48.);
        let (uid, uname) = state.person.clone();
        let card = self.people_cards.get(&uid).cloned();
        let name = card.as_ref().map(|c| c.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| uname.clone());
        let availability = card
            .as_ref()
            .map(|c| c.availability.clone())
            .filter(|a| !a.is_empty())
            .or_else(|| self.presence_by_id.get(&uid).cloned());
        let hover_bg = t.overlay;
        let action = |id: &'static str, glyph: &'static str| {
            div()
                .id(id)
                .p(px(7.))
                .rounded(px(7.))
                .cursor_pointer()
                .hover(move |d| d.bg(hover_bg))
                .active(|d| d.opacity(0.7))
                .child(icon(glyph, 17., t.text_secondary))
        };
        let subtitle = card
            .as_ref()
            .map(|c| [c.title.as_str(), c.department.as_str()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" • "))
            .filter(|s| !s.is_empty());
        let header = h_flex()
            .px(px(28.))
            .pt(px(24.))
            .gap(px(18.))
            .items_center()
            .child(self.org_avatar(&name, &uid, availability.as_deref(), 84., &t))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.))
                    .child(div().map(|d| self.name_clip(d)).text_size(px(22.)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child(self.name_el(&name)))
                    .children(subtitle.map(|s| div().min_w_0().truncate().text_size(px(13.)).text_color(t.text_secondary).child(s)))
                    .child(
                        h_flex()
                            .pt(px(6.))
                            .gap(px(6.))
                            .child(action("org-modal-chat", "reply").on_click(cx.listener({
                                let (uid, uname) = (uid.clone(), uname.clone());
                                move |this, _, _, cx| {
                                    this.close_layer(overlay::Layer::OrgModal, cx);
                                    this.message_person(&uid, &uname, cx);
                                }
                            })))
                            .child(action("org-modal-org", "users").on_click(cx.listener(|this, _, _, cx| {
                                if let Some(m) = this.org_modal.as_mut() {
                                    m.tab = OrgTab::Organization;
                                }
                                cx.notify();
                            }))),
                    ),
            )
            .child(
                div()
                    .id("org-modal-close")
                    .self_start()
                    .p(px(6.))
                    .rounded(px(7.))
                    .cursor_pointer()
                    .hover(move |d| d.bg(hover_bg))
                    .child(icon("x", 16., t.text_secondary))
                    .on_click(cx.listener(|this, _, _, cx| this.close_layer(overlay::Layer::OrgModal, cx))),
            );
        let tab = |id: &'static str, label: &'static str, which: OrgTab| {
            let on = state.tab == which;
            div()
                .id(id)
                .pb(px(8.))
                .border_b_2()
                .border_color(if on { t.accent } else { gpui::transparent_black() })
                .text_size(px(14.))
                .font_weight(if on { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
                .text_color(if on { t.text } else { t.text_secondary })
                .cursor_pointer()
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(m) = this.org_modal.as_mut() {
                        m.tab = which;
                    }
                    cx.notify();
                }))
        };
        let tabs = h_flex()
            .px(px(28.))
            .pt(px(18.))
            .gap(px(24.))
            .border_b_1()
            .border_color(t.border)
            .child(tab("org-tab-overview", "Overview", OrgTab::Overview))
            .child(tab("org-tab-organization", "Organization", OrgTab::Organization));
        let body: AnyElement = match (state.tab, card.as_ref()) {
            (OrgTab::Organization, _) => self.render_org_chart(&state, &t, cx),
            (OrgTab::Overview, Some(c)) => div().px(px(14.)).py(px(10.)).child(self.render_card_body(c, &t, cx)).into_any_element(),
            (OrgTab::Overview, None) => self.org_loading("org-card-loading", "Looking them up…", &t),
        };
        let panel = v_flex()
            .id("org-modal-panel")
            .track_focus(&self.org_focus)
            .w(px(780.))
            .max_h(max_h)
            .map(|d| t.glass(d))
            .rounded(px(12.))
            .border_1()
            .border_color(t.border_strong)
            .occlude()
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(header)
            .child(tabs)
            .child(div().id("org-modal-body").flex_1().min_h_0().overflow_y_scroll().child(body));
        overlay::Overlay::modal("org-modal").dim(0.5).render(panel.into_any_element(), overlay::Layer::OrgModal, cx)
    }

    fn org_loading(&self, id: &'static str, text: &'static str, t: &Theme) -> AnyElement {
        div()
            .px(px(28.))
            .py(px(28.))
            .flex()
            .items_center()
            .gap(px(8.))
            .text_size(px(12.5))
            .text_color(t.text_tertiary)
            .child(crate::ui::motion::spinner(id, 13., t.text_tertiary))
            .child(text)
            .into_any_element()
    }

    /// An avatar with a presence dot when their presence is known.
    fn org_avatar(&self, name: &str, id: &str, availability: Option<&str>, size: f32, t: &Theme) -> AnyElement {
        let dot = size * 0.26;
        div()
            .relative()
            .flex_none()
            .child(self.look().avatar_el(&self.shown_name(name), id, Some(id), size))
            .when_some(availability, |d, a| {
                d.child(
                    div()
                        .absolute()
                        .right(px(-1.))
                        .bottom(px(-1.))
                        .size(px(dot))
                        .rounded_full()
                        .bg(presence_color(Some(a), t))
                        .border_2()
                        .border_color(t.raised),
                )
            })
            .into_any_element()
    }

    /// The chart: the chain above (the nearest two, the rest behind "Show
    /// more"), the person, their directs, then who they work with.
    fn render_org_chart(&self, state: &OrgModalState, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let (uid, _) = &state.person;
        let hover_bg = t.overlay;
        let nav = |id: &'static str, glyph: &'static str, enabled: bool| {
            div()
                .id(id)
                .p(px(6.))
                .rounded(px(7.))
                .when(enabled, |d| d.cursor_pointer().hover(move |d| d.bg(hover_bg)))
                .child(icon(glyph, 16., if enabled { t.text_secondary } else { t.text_ghost }))
        };
        let at_home = state.person.0 == state.home.0;
        let nav_row = h_flex()
            .px(px(28.))
            .py(px(10.))
            .gap(px(4.))
            .child(nav("org-nav-home", "house", !at_home).when(!at_home, |d| d.on_click(cx.listener(|this, _, _, cx| this.org_home(cx)))))
            .child(
                nav("org-nav-back", "arrow-left", !state.back.is_empty())
                    .when(!state.back.is_empty(), |d| d.on_click(cx.listener(|this, _, _, cx| this.org_step(true, cx)))),
            )
            .child(
                nav("org-nav-forward", "arrow-right", !state.forward.is_empty())
                    .when(!state.forward.is_empty(), |d| d.on_click(cx.listener(|this, _, _, cx| this.org_step(false, cx)))),
            );
        let Some(org) = self.org_charts.get(uid) else {
            return v_flex().child(nav_row).child(self.org_loading("org-chart-loading", "Loading the org chart…", t)).into_any_element();
        };
        let connector = || div().w(px(1.)).h(px(16.)).bg(t.border_strong);
        let mut column = v_flex().items_center().px(px(28.)).pb(px(8.));

        // The chain above: fold all but the nearest managers into a pill.
        let folded = if state.chain_expanded || org.chain.len() <= CHAIN_SHOWN { 0 } else { org.chain.len() - CHAIN_SHOWN };
        if folded > 0 {
            let mut faces = h_flex().items_center();
            for (i, p) in org.chain[..folded].iter().take(3).enumerate() {
                faces = faces.child(
                    div()
                        .when(i > 0, |d| d.ml(px(-6.)))
                        .rounded_full()
                        .border_2()
                        .border_color(t.inset)
                        .child(self.look().avatar_el(&self.shown_name(&p.name), &p.id, Some(&p.id), 22.)),
                );
            }
            if folded > 3 {
                faces = faces.child(
                    div()
                        .ml(px(-6.))
                        .size(px(26.))
                        .rounded_full()
                        .bg(t.overlay_strong)
                        .border_2()
                        .border_color(t.inset)
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(10.))
                        .text_color(t.text_secondary)
                        .child(format!("+{}", folded - 3)),
                );
            }
            column = column
                .child(
                    h_flex()
                        .id("org-chain-more")
                        .px(px(10.))
                        .py(px(6.))
                        .gap(px(10.))
                        .items_center()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(t.border)
                        .bg(t.inset)
                        .cursor_pointer()
                        .hover(move |d| d.bg(hover_bg))
                        .child(faces)
                        .child(div().text_size(px(13.)).text_color(t.text).child(format!("Show {folded} more")))
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(m) = this.org_modal.as_mut() {
                                m.chain_expanded = true;
                            }
                            cx.notify();
                        })),
                )
                .child(connector());
        }
        for (i, p) in org.chain[folded..].iter().enumerate() {
            if i > 0 {
                column = column.child(connector());
            }
            column = column.child(self.org_card(p, false, t, cx));
        }
        if !org.chain.is_empty() {
            column = column.child(connector());
        }
        column = column.child(self.org_card(&org.person, true, t, cx));
        for p in &org.directs {
            column = column.child(connector()).child(self.org_card(p, false, t, cx));
        }

        // Who they work with, four at a time.
        let mut works = v_flex();
        if !org.works_with.is_empty() {
            let rule = || div().flex_1().h(px(1.)).bg(t.border);
            works = works.child(
                h_flex()
                    .px(px(28.))
                    .pt(px(22.))
                    .pb(px(14.))
                    .gap(px(12.))
                    .items_center()
                    .child(rule())
                    .child(
                        h_flex()
                            .gap(px(6.))
                            .items_center()
                            .child(div().text_size(px(13.)).text_color(t.text_secondary).child("You work with"))
                            .child(icon("info", 13., t.text_tertiary)),
                    )
                    .child(rule()),
            );
            let pages = org.works_with.len().div_ceil(WORKS_PER_PAGE);
            let page = state.works_page.min(pages.saturating_sub(1));
            let pager = |id: &'static str, glyph: &'static str, enabled: bool| {
                div()
                    .id(id)
                    .flex_none()
                    .size(px(30.))
                    .rounded_full()
                    .border_1()
                    .border_color(if enabled { t.border_strong } else { gpui::transparent_black() })
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(enabled, |d| d.cursor_pointer().hover(move |d| d.bg(hover_bg)))
                    .child(icon(glyph, 14., if enabled { t.text_secondary } else { gpui::transparent_black() }))
            };
            let mut row = h_flex().px(px(28.)).pb(px(24.)).gap(px(10.)).items_center();
            row = row.child(pager("org-works-prev", "chevron-left", page > 0).when(page > 0, |d| {
                d.on_click(cx.listener(|this, _, _, cx| {
                    if let Some(m) = this.org_modal.as_mut() {
                        m.works_page = m.works_page.saturating_sub(1);
                    }
                    cx.notify();
                }))
            }));
            let mut cards = h_flex().flex_1().gap(px(10.)).justify_center();
            for p in org.works_with.iter().skip(page * WORKS_PER_PAGE).take(WORKS_PER_PAGE) {
                cards = cards.child(self.org_works_card(p, t, cx));
            }
            row = row.child(cards);
            let more = page + 1 < pages;
            row = row.child(pager("org-works-next", "chevron-right", more).when(more, |d| {
                d.on_click(cx.listener(|this, _, _, cx| {
                    if let Some(m) = this.org_modal.as_mut() {
                        m.works_page += 1;
                    }
                    cx.notify();
                }))
            }));
            works = works.child(row);
        }
        v_flex().child(nav_row).child(column).child(works).into_any_element()
    }

    /// One person in the chain: a click moves the view to them. The person
    /// in focus gets their office and a way to their profile instead.
    fn org_card(&self, p: &OrgPerson, focus: bool, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let hover_bg = t.overlay;
        let (pid, pname) = (p.id.clone(), p.name.clone());
        let presence = self.presence_by_id.get(&p.id).map(|s| s.as_str());
        let mut lines = v_flex()
            .flex_1()
            .min_w_0()
            .gap(px(1.))
            .child(div().min_w_0().truncate().text_size(px(14.5)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child(self.name_el(&p.name)))
            .when(!p.title.is_empty(), |d| d.child(div().min_w_0().truncate().text_size(px(12.5)).text_color(t.text_secondary).child(p.title.clone())))
            .when(!p.department.is_empty(), |d| d.child(div().min_w_0().truncate().text_size(px(12.)).text_color(t.text_tertiary).child(p.department.clone())));
        if focus && !p.location.is_empty() {
            lines = lines.child(div().min_w_0().truncate().text_size(px(12.)).text_color(t.text_tertiary).child(p.location.clone()));
        }
        let top = h_flex()
            .gap(px(14.))
            .items_center()
            .child(self.org_avatar(&p.name, &p.id, presence, 52., t))
            .child(lines)
            .when(p.reports > 0, |d| {
                d.child(
                    h_flex()
                        .flex_none()
                        .self_end()
                        .gap(px(4.))
                        .items_center()
                        .child(icon("users", 13., t.text_tertiary))
                        .child(div().text_size(px(12.)).text_color(t.text_tertiary).child(format!("{}", p.reports))),
                )
            });
        let mut card = v_flex()
            .id(SharedString::from(format!("org-card-{}", p.id)))
            .w(px(CARD_W))
            .px(px(16.))
            .py(px(12.))
            .gap(px(10.))
            .rounded(px(8.))
            .border_1()
            .border_color(if focus { t.accent } else { t.border })
            .bg(t.surface)
            .child(top);
        if focus {
            card = card.child(div().h(px(1.)).bg(t.border)).child(
                div()
                    .id("org-view-profile")
                    .self_start()
                    .px(px(12.))
                    .py(px(5.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(t.border_strong)
                    .text_size(px(12.5))
                    .text_color(t.text)
                    .cursor_pointer()
                    .hover(move |d| d.bg(hover_bg))
                    .child("View profile")
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(m) = this.org_modal.as_mut() {
                            m.tab = OrgTab::Overview;
                        }
                        cx.notify();
                    })),
            );
        } else {
            card = card
                .cursor_pointer()
                .hover(move |d| d.bg(hover_bg))
                .on_click(cx.listener(move |this, _, _, cx| this.org_go(&pid, &pname, cx)));
        }
        card.into_any_element()
    }

    /// A "You work with" card: face, name, title, office.
    fn org_works_card(&self, p: &OrgPerson, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let hover_bg = t.overlay;
        let (pid, pname) = (p.id.clone(), p.name.clone());
        let presence = self.presence_by_id.get(&p.id).map(|s| s.as_str());
        v_flex()
            .id(SharedString::from(format!("org-works-{}", p.id)))
            .w(px(158.))
            .px(px(10.))
            .py(px(14.))
            .gap(px(3.))
            .items_center()
            .rounded(px(8.))
            .border_1()
            .border_color(t.border)
            .bg(t.surface)
            .cursor_pointer()
            .hover(move |d| d.bg(hover_bg))
            .child(div().pb(px(6.)).child(self.org_avatar(&p.name, &p.id, presence, 48., t)))
            .child(div().max_w_full().truncate().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child(self.name_el(&p.name)))
            .when(!p.title.is_empty(), |d| d.child(div().max_w_full().truncate().text_size(px(11.5)).text_color(t.text_secondary).child(p.title.clone())))
            .when(!p.location.is_empty(), |d| d.child(div().max_w_full().truncate().text_size(px(11.5)).text_color(t.text_tertiary).child(p.location.clone())))
            .on_click(cx.listener(move |this, _, _, cx| this.org_go(&pid, &pname, cx)))
            .into_any_element()
    }
}

/// Avatars for the chart's people, once the chart is in hand.
pub(super) fn org_people_ids(org: &OrgChart) -> Vec<String> {
    org.chain.iter().chain(org.directs.iter()).chain(org.works_with.iter()).map(|p| p.id.clone()).collect()
}
