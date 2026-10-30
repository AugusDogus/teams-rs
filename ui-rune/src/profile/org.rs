//! The organization view the official client opens from a card's Org
//! button (the GPUI app's `org.rs`): a dialog with the person's chain of
//! managers, their direct reports and who they work with. A press on
//! anyone moves the view to them, with back, forward and home as a
//! browser's; the Overview tab is the card's facts at full width. The
//! chart is a read (`org_chart`), asked for once per person.

use rune::{Cursor, El, ScrollSpec, TextStyle, col, el, icon, row, text};
use teams_core::api::{OrgChart, OrgPerson, PersonRef};

use crate::layers::Layer;
use crate::look::Look;
use crate::menu;
use crate::state::Teams;

/// Managers shown above the person before the rest fold into "Show more".
const CHAIN_SHOWN: usize = 2;
/// "You work with" cards per page.
const WORKS_PER_PAGE: usize = 4;
const CARD_W: f32 = 520.0;

const NAME: TextStyle = TextStyle::new(22.0, 600.0).lh(30.0);
const CARD_NAME: TextStyle = TextStyle::new(14.5, 600.0).lh(21.0);
const LINE: TextStyle = TextStyle::new(12.5, 400.0).lh(19.0);
const TAB: TextStyle = TextStyle::new(14.0, 400.0).lh(22.0);
const TAB_ON: TextStyle = TextStyle::new(14.0, 600.0).lh(22.0);

/// The view's tabs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrgTab {
    Overview,
    Organization,
}

/// The view while open: whom it opened on, whom it shows, and the way
/// back.
#[derive(Clone, Debug, PartialEq)]
pub struct OrgModal {
    /// Whom the view opened on (id, name): where Home goes.
    pub home: (String, String),
    /// Whom it shows now.
    pub person: (String, String),
    pub back: Vec<(String, String)>,
    pub forward: Vec<(String, String)>,
    pub tab: OrgTab,
    /// The whole chain of managers, not only the two nearest.
    pub chain_expanded: bool,
    /// Which page of "You work with" shows.
    pub works_page: usize,
}

impl Teams {
    /// The view on a person, over whatever was showing (their card goes).
    pub fn open_org_modal(&mut self, id: &str, name: &str, tab: OrgTab) {
        self.close_layer(Layer::ProfileCard);
        let who = (id.to_owned(), name.to_owned());
        self.ui.layers.org_modal = Some(OrgModal { home: who.clone(), person: who, back: Vec::new(), forward: Vec::new(), tab, chain_expanded: false, works_page: 0 });
        self.ensure_people_card(id, name);
        self.ensure_org_chart(id, name);
    }

    /// Ask for `id`'s org chart, once.
    pub fn ensure_org_chart(&mut self, id: &str, name: &str) {
        let key = format!("org:{id}");
        if self.m.read().cards.orgs.contains_key(id) || !self.m.write().cards.loading.insert(key.clone()) {
            return;
        }
        let (uid, uname, back) = (id.to_owned(), name.to_owned(), id.to_owned());
        let went = self.svc.spawn(
            move |client| async move { client.org_chart(PersonRef { id: &uid, name: &uname, email: None }).await },
            move |s: &mut Teams, result, _| s.on_org_chart(&back, result),
        );
        if !went {
            self.m.write().cards.loading.remove(&key);
        }
    }

    /// `id`'s org chart came, or didn't: its people's pictures are asked
    /// for, as the GPUI app's `ensure_org_chart` asks for them. Whether
    /// the view changed.
    pub fn on_org_chart(&mut self, id: &str, result: anyhow::Result<OrgChart>) -> bool {
        self.m.write().cards.loading.remove(&format!("org:{id}"));
        match result {
            Ok(org) => {
                for person in org_people_ids(&org) {
                    self.want_picture(&crate::media::Pic::Avatar(person));
                }
                self.m.write().cards.orgs.insert(id.to_owned(), org);
                true
            }
            Err(e) => {
                log::warn!("org chart for {id}: {e:#}");
                false
            }
        }
    }

    fn org_mut(&mut self) -> Option<&mut OrgModal> {
        self.ui.layers.org_modal.as_mut()
    }

    /// Move the view to another person.
    fn org_go(&mut self, id: &str, name: &str) {
        let Some(m) = self.org_mut() else { return };
        if m.person.0 == id {
            return;
        }
        let prev = std::mem::replace(&mut m.person, (id.to_owned(), name.to_owned()));
        m.back.push(prev);
        m.forward.clear();
        m.chain_expanded = false;
        m.works_page = 0;
        self.ensure_people_card(id, name);
        self.ensure_org_chart(id, name);
    }

    fn org_step(&mut self, back: bool) {
        let Some(m) = self.org_mut() else { return };
        let Some(next) = (if back { m.back.pop() } else { m.forward.pop() }) else { return };
        let prev = std::mem::replace(&mut m.person, next.clone());
        if back {
            m.forward.push(prev);
        } else {
            m.back.push(prev);
        }
        m.chain_expanded = false;
        m.works_page = 0;
        self.ensure_people_card(&next.0, &next.1);
        self.ensure_org_chart(&next.0, &next.1);
    }

    fn org_home(&mut self) {
        if let Some((id, name)) = self.ui.layers.org_modal.as_ref().map(|m| m.home.clone()) {
            self.org_go(&id, &name);
        }
    }
}

/// The view, centred over the window `height` points high.
pub fn view(s: &Teams, m: &OrgModal, height: f32) -> El {
    let model = s.m.read();
    let t = Look::current();
    let (uid, uname) = m.person.clone();
    let card = model.cards.cards.get(&uid);
    let name = card.map(|c| c.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| uname.clone());
    let availability = card.map(|c| c.availability.as_str()).filter(|a| !a.is_empty()).or_else(|| model.people.of(&uid));
    let subtitle = card.map(|c| [c.title.as_str(), c.department.as_str()].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" • ")).filter(|x| !x.is_empty());
    let glyph_button =
        |key: &str, glyph: &'static rune::Icon| col().key(key).padding(7.0).radius(7.0).hover(t.overlay).press(t.overlay_strong).cursor(Cursor::Pointer).child(icon(glyph, 17.0).color(t.secondary));
    let (chat_id, chat_name) = (uid.clone(), uname.clone());
    let header = row()
        .w_full()
        .px(28.0)
        .pt(24.0)
        .gap(18.0)
        .items_center()
        .child(super::avatar(s, &name, &uid, availability, 84.0, &t))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(t.name(&name).key("org-name").font(NAME).color(t.text).truncate())
                .children(subtitle.map(|x| text(x).font(LINE).color(t.secondary).truncate()))
                .child(
                    row()
                        .pt(6.0)
                        .gap(6.0)
                        .child(glyph_button("org-modal-chat", &crate::icons::REPLY).on_press_tx(move |s: &mut Teams, tx| s.message_person(&chat_id, &chat_name, tx)))
                        .child(glyph_button("org-modal-org", &crate::icons::USERS).on_press(|s: &mut Teams| set_tab(s, OrgTab::Organization))),
                ),
        )
        .child(glyph_button("org-modal-close", &crate::icons::X).self_start().on_press(|s: &mut Teams| s.close_layer(Layer::OrgModal)));
    let tab = |key: &str, label: &str, which: OrgTab| {
        let on = m.tab == which;
        col()
            .key(key)
            .cursor(Cursor::Pointer)
            .child(text(label).font(if on { TAB_ON } else { TAB }).color(if on { t.text } else { t.secondary }))
            .child(el().mt(8.0).w_full().h(2.0).fill(if on { t.accent } else { rune::Color::TRANSPARENT }))
            .on_press(move |s: &mut Teams| set_tab(s, which))
    };
    let tabs = col()
        .w_full()
        .child(row().px(28.0).pt(18.0).gap(24.0).child(tab("org-tab-overview", "Overview", OrgTab::Overview)).child(tab("org-tab-organization", "Organization", OrgTab::Organization)))
        .child(el().w_full().h(1.0).fill(t.border));
    let body = match (m.tab, card) {
        (OrgTab::Organization, _) => chart(s, m, &t),
        (OrgTab::Overview, Some(c)) => col().px(14.0).py(10.0).child(super::card_body(s, c, &t)),
        (OrgTab::Overview, None) => loading(s, model.cards.loading.contains(&uid), "Looking them up…", "Their card didn't load.", &t),
    };
    let body = col().key("org-modal-body").w_full().shrink().min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(body);
    let panel = menu::dialog_glass(&t, col().role("dialog").label("Organization").w(780.0).max_w(780.0).max_h(height - 48.0).radius(12.0))
        .border(1.0, t.border_strong)
        .clip_rounded(12.0)
        .child(header)
        .child(tabs)
        .child(body);
    menu::modal("org-modal", panel, false)
}

fn set_tab(s: &mut Teams, tab: OrgTab) {
    if let Some(m) = s.ui.layers.org_modal.as_mut() {
        m.tab = tab;
    }
}

/// What shows where the chart or card will be: the GPUI app's spinner
/// while it is on its way; once nothing is (offline, or it failed, which
/// the log has), that it didn't load.
fn loading(s: &Teams, waiting: bool, note: &str, failed: &str, t: &Look) -> El {
    let r = row().key("org-loading").px(28.0).py(28.0).gap(8.0).items_center();
    if waiting {
        r.child(crate::motion::spinner(s, "org-spinner", 13.0, t.tertiary)).child(text(note).font(LINE).color(t.tertiary))
    } else {
        r.child(text(failed).font(LINE).color(t.tertiary))
    }
}

/// The chart: the chain above (the nearest two, the rest behind "Show
/// more"), the person, their directs, then who they work with.
fn chart(s: &Teams, m: &OrgModal, t: &Look) -> El {
    let model = s.m.read();
    let nav = |key: &str, glyph: &'static rune::Icon, enabled: bool| {
        let b = col().key(key).padding(6.0).radius(7.0).child(icon(glyph, 16.0).color(if enabled { t.secondary } else { t.ghost }));
        if enabled { b.hover(t.overlay).cursor(Cursor::Pointer) } else { b }
    };
    let at_home = m.person.0 == m.home.0;
    let mut home = nav("org-nav-home", &crate::icons::HOUSE, !at_home);
    if !at_home {
        home = home.on_press(|s: &mut Teams| s.org_home());
    }
    let mut back = nav("org-nav-back", &crate::icons::ARROW_LEFT, !m.back.is_empty());
    if !m.back.is_empty() {
        back = back.on_press(|s: &mut Teams| s.org_step(true));
    }
    let mut forward = nav("org-nav-forward", &crate::icons::ARROW_RIGHT, !m.forward.is_empty());
    if !m.forward.is_empty() {
        forward = forward.on_press(|s: &mut Teams| s.org_step(false));
    }
    let nav_row = row().px(28.0).py(10.0).gap(4.0).child(home).child(back).child(forward);
    let Some(org) = model.cards.orgs.get(&m.person.0) else {
        let waiting = model.cards.loading.contains(&format!("org:{}", m.person.0));
        return col().w_full().child(nav_row).child(loading(s, waiting, "Loading the org chart…", "The org chart didn't load.", t));
    };
    let connector = || el().w(1.0).h(16.0).fill(t.border_strong);
    let mut column = col().w_full().items_center().px(28.0).pb(8.0);
    // The chain above: all but the nearest managers fold into a pill.
    let folded = if m.chain_expanded || org.chain.len() <= CHAIN_SHOWN { 0 } else { org.chain.len() - CHAIN_SHOWN };
    if folded > 0 {
        let mut faces = row().items_center();
        for (i, p) in org.chain[..folded].iter().take(3).enumerate() {
            let picture = model.media.picture(&crate::media::Pic::Avatar(p.id.clone()));
            let face = col().radius(13.0).border(2.0, t.inset).child(crate::avatar::person(&p.name, &p.id, picture.as_ref(), 22.0));
            faces = faces.child(if i > 0 { face.ml(-6.0) } else { face });
        }
        if folded > 3 {
            faces = faces.child(col().ml(-6.0).size(26.0, 26.0).radius(13.0).fill(t.overlay_strong).border(2.0, t.inset).center().child(text(format!("+{}", folded - 3)).font(TextStyle::new(10.0, 400.0)).color(t.secondary)));
        }
        let more = row()
            .key("org-chain-more")
            .px(10.0)
            .py(6.0)
            .gap(10.0)
            .items_center()
            .radius(8.0)
            .border(1.0, t.border)
            .fill(t.inset)
            .hover(t.overlay)
            .cursor(Cursor::Pointer)
            .child(faces)
            .child(text(format!("Show {folded} more")).font(menu::ROW).color(t.text))
            .on_press(|s: &mut Teams| {
                if let Some(m) = s.org_mut() {
                    m.chain_expanded = true;
                }
            });
        column = column.child(more).child(connector());
    }
    for (i, p) in org.chain[folded..].iter().enumerate() {
        if i > 0 {
            column = column.child(connector());
        }
        column = column.child(org_card(s, p, false, t));
    }
    if !org.chain.is_empty() {
        column = column.child(connector());
    }
    column = column.child(org_card(s, &org.person, true, t));
    for p in &org.directs {
        column = column.child(connector()).child(org_card(s, p, false, t));
    }
    let mut out = col().w_full().child(nav_row).child(column);
    if !org.works_with.is_empty() {
        let rule = || el().grow(1.0).h(1.0).fill(t.border);
        out = out.child(
            row()
                .w_full()
                .px(28.0)
                .pt(22.0)
                .pb(14.0)
                .gap(12.0)
                .items_center()
                .child(rule())
                .child(row().gap(6.0).items_center().child(text("You work with").font(menu::ROW).color(t.secondary)).child(icon(&crate::icons::INFO, 13.0).color(t.tertiary)))
                .child(rule()),
        );
        let pages = org.works_with.len().div_ceil(WORKS_PER_PAGE);
        let page = m.works_page.min(pages.saturating_sub(1));
        let pager = |key: &str, glyph: &'static rune::Icon, enabled: bool| {
            let b = col().key(key).size(30.0, 30.0).radius(15.0).center();
            if enabled { b.border(1.0, t.border_strong).hover(t.overlay).cursor(Cursor::Pointer).child(icon(glyph, 14.0).color(t.secondary)) } else { b }
        };
        let mut prev = pager("org-works-prev", &crate::icons::CHEVRON_LEFT, page > 0);
        if page > 0 {
            prev = prev.on_press(|s: &mut Teams| {
                if let Some(m) = s.org_mut() {
                    m.works_page = m.works_page.saturating_sub(1);
                }
            });
        }
        let more = page + 1 < pages;
        let mut next = pager("org-works-next", &crate::icons::CHEVRON_RIGHT, more);
        if more {
            next = next.on_press(|s: &mut Teams| {
                if let Some(m) = s.org_mut() {
                    m.works_page += 1;
                }
            });
        }
        let mut cards = row().grow(1.0).gap(10.0).justify_center();
        for p in org.works_with.iter().skip(page * WORKS_PER_PAGE).take(WORKS_PER_PAGE) {
            cards = cards.child(works_card(s, p, t));
        }
        out = out.child(row().w_full().px(28.0).pb(24.0).gap(10.0).items_center().child(prev).child(cards).child(next));
    }
    out
}

/// One person in the chain: a press moves the view to them. The person in
/// focus gets their office and a way to their profile instead.
fn org_card(s: &Teams, p: &OrgPerson, focus: bool, t: &Look) -> El {
    let mut lines = col().grow(1.0).min_w(0.0).gap(1.0).child(t.name(&p.name).font(CARD_NAME).color(t.text).truncate());
    if !p.title.is_empty() {
        lines = lines.child(text(p.title.clone()).font(LINE).color(t.secondary).truncate());
    }
    if !p.department.is_empty() {
        lines = lines.child(text(p.department.clone()).font(LINE).color(t.tertiary).truncate());
    }
    if focus && !p.location.is_empty() {
        lines = lines.child(text(p.location.clone()).font(LINE).color(t.tertiary).truncate());
    }
    let top = row()
        .w_full()
        .gap(14.0)
        .items_center()
        .child(super::avatar(s, &p.name, &p.id, s.m.read().people.of(&p.id), 52.0, t))
        .child(lines)
        .children((p.reports > 0).then(|| row().self_end().gap(4.0).items_center().child(icon(&crate::icons::USERS, 13.0).color(t.tertiary)).child(text(p.reports.to_string()).font(LINE).color(t.tertiary))));
    let card = col().key(format!("org-card-{}", p.id)).w(CARD_W).px(16.0).py(12.0).gap(10.0).radius(8.0).border(1.0, if focus { t.accent } else { t.border }).fill(t.canvas).child(top);
    if focus {
        let view_profile = row()
            .key("org-view-profile")
            .self_start()
            .px(12.0)
            .py(5.0)
            .radius(6.0)
            .border(1.0, t.border_strong)
            .hover(t.overlay)
            .cursor(Cursor::Pointer)
            .child(text("View profile").font(LINE).color(t.text))
            .on_press(|s: &mut Teams| set_tab(s, OrgTab::Overview));
        card.child(el().w_full().h(1.0).fill(t.border)).child(view_profile)
    } else {
        let (id, name) = (p.id.clone(), p.name.clone());
        card.hover(t.overlay).cursor(Cursor::Pointer).on_press(move |s: &mut Teams| s.org_go(&id, &name))
    }
}

/// A "You work with" card: face, name, title, office.
fn works_card(s: &Teams, p: &OrgPerson, t: &Look) -> El {
    let (id, name) = (p.id.clone(), p.name.clone());
    let mut c = col()
        .key(format!("org-works-{}", p.id))
        .w(158.0)
        .px(10.0)
        .py(14.0)
        .gap(3.0)
        .items_center()
        .radius(8.0)
        .border(1.0, t.border)
        .fill(t.canvas)
        .hover(t.overlay)
        .cursor(Cursor::Pointer)
        .child(col().pb(6.0).child(super::avatar(s, &p.name, &p.id, s.m.read().people.of(&p.id), 48.0, t)))
        .child(t.name(&p.name).font(TextStyle::new(13.0, 600.0).lh(20.0)).color(t.text).truncate());
    if !p.title.is_empty() {
        c = c.child(text(p.title.clone()).font(LINE).color(t.secondary).truncate());
    }
    if !p.location.is_empty() {
        c = c.child(text(p.location.clone()).font(LINE).color(t.tertiary).truncate());
    }
    c.on_press(move |s: &mut Teams| s.org_go(&id, &name))
}

/// The chart's people, whose pictures it draws: the chain above, the
/// directs and who they work with (the GPUI app's `org_people_ids`).
pub fn org_people_ids(org: &OrgChart) -> Vec<String> {
    org.chain.iter().chain(org.directs.iter()).chain(org.works_with.iter()).map(|p| p.id.clone()).filter(|id| !id.is_empty()).collect()
}
