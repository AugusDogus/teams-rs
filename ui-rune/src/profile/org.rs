//! The organization view the official client opens from a card's Org
//! button (the GPUI app's `org.rs`): a dialog with the person's chain of
//! managers, their direct reports and who they work with. A press on
//! anyone moves the view to them, with back, forward and home as a
//! browser's; the Overview tab is the card's facts at full width. The
//! chart is a read (`org_chart`), asked for once per person.

use rune::{El, ScrollSpec, TextStyle, col, el, icon, row, text};
use anomaly_rune_ui::Segmented;
use rune_kit::{Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, ListRow};
use teams_core::api::{OrgChart, OrgPerson, PersonRef};

use crate::chrome;
use crate::layers::Layer;
use crate::look::Look;
use crate::state::Teams;

/// Managers shown above the person before the rest fold into "Show more".
const CHAIN_SHOWN: usize = 2;
/// "You work with" cards per page.
const WORKS_PER_PAGE: usize = 4;
const CARD_W: f32 = 520.0;

const NAME: TextStyle = TextStyle::new(22.0, 600.0).lh(30.0);
const LINE: TextStyle = TextStyle::new(12.5, 400.0).lh(19.0);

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

/// The view: a dialog over the window `height` points high, as the kit
/// draws one (`chrome::Dialog`, its title "Organization" and its Close),
/// the person over the Overview and Organization tabs (a kit
/// `Segmented`) and what they show, which scrolls (the kit's
/// Dialog has no height cap: gap G14).
pub fn view(s: &Teams, m: &OrgModal, height: f32) -> El {
    let model = s.m.read();
    let t = Look::current();
    let k = &t.kit;
    let (uid, uname) = m.person.clone();
    let card = model.cards.cards.get(&uid);
    let name = card.map(|c| c.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| uname.clone());
    let availability = model.people.of(&uid);
    let subtitle = card.map(|c| [c.title.as_str(), c.department.as_str()].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" • ")).filter(|x| !x.is_empty());
    let (chat_id, chat_name) = (uid.clone(), uname.clone());
    let chat = Button::new("Chat").icon(&crate::icons::REPLY).variant(ButtonVariant::GhostMuted).control_size(ControlSize::Regular).on_press(move |s: &mut Teams, tx: &mut rune::Tx| s.message_person(&chat_id, &chat_name, tx)).build(k).key("org-modal-chat");
    let org = Button::new("Organization").icon(&crate::icons::USERS).variant(ButtonVariant::GhostMuted).control_size(ControlSize::Regular).on_press(|s: &mut Teams| set_tab(s, OrgTab::Organization)).build(k).key("org-modal-org");
    let header = row()
        .w_full()
        .px(16.0)
        .gap(18.0)
        .items_center()
        .child(super::avatar(s, &name, &uid, availability, 84.0, &t))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(t.name(&name).key("org-name").font(NAME).color(k.c.text_base).truncate())
                .children(subtitle.map(|x| text(x).key("org-subtitle").font(LINE).color(k.c.text_muted).truncate()))
                .child(row().key("org-actions").pt(6.0).gap(4.0).child(chat).child(org)),
        );
    let on = [OrgTab::Overview, OrgTab::Organization].iter().position(|&tab| tab == m.tab);
    let tabs = Segmented::new("org-tabs", &["Overview", "Organization"], on).label("Profile view").fit().on_pick(|s: &mut Teams, i: usize, tx: &mut rune::Tx| {
        tx.instant();
        set_tab(s, if i == 0 { OrgTab::Overview } else { OrgTab::Organization });
    });
    let tabs = row().w_full().px(16.0).pt(16.0).pb(8.0).child(tabs.build(t.paint()));
    let body = match (m.tab, card) {
        (OrgTab::Organization, _) => chart(s, m, &t),
        (OrgTab::Overview, Some(c)) => col().px(2.0).py(10.0).child(super::card_body(s, &uid, c, &t)),
        (OrgTab::Overview, None) => loading(s, model.cards.loading.contains(&uid), "Looking them up…", "Their card didn't load.", &t),
    };
    // The room the window leaves under the dialog's head, the person and
    // the tabs.
    let room = (height - 48.0 - 230.0).max(160.0);
    let body = col().key("org-modal-body").w_full().max_h(room).shrink().min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(body);
    let body = crate::scrollbar::watch(s, crate::scrollbar::Surface::Plain(crate::scrollbar::Plain::Org), body);
    chrome::Dialog::new("org-modal", "Organization", Teams::dismiss_top_layer)
        .width(780.0)
        .child(header)
        .child(tabs)
        .child(rune_kit::Divider::horizontal().build(k))
        .child(body)
        .build(&t)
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
        r.child(crate::sidebar::loader(s, "org-spinner", 13.0, t)).child(text(note).font(LINE).color(t.tertiary))
    } else {
        r.child(text(failed).font(LINE).color(t.tertiary))
    }
}

/// The chart: the chain above (the nearest two, the rest behind "Show
/// more"), the person, their directs, then who they work with.
fn chart(s: &Teams, m: &OrgModal, t: &Look) -> El {
    let model = s.m.read();
    let nav = |key: &str, glyph: &'static rune::Icon, label: &str, enabled: bool| {
        IconButton::new(glyph).variant(IconButtonVariant::GhostMuted).control_size(ControlSize::Large).label(label).help(label).disabled(!enabled).build(&t.kit).key(key.to_owned())
    };
    let at_home = m.person.0 == m.home.0;
    let mut home = nav("org-nav-home", &crate::icons::HOUSE, "Back to them", !at_home);
    if !at_home {
        home = home.on_press(|s: &mut Teams| s.org_home());
    }
    let mut back = nav("org-nav-back", &crate::icons::ARROW_LEFT, "Back", !m.back.is_empty());
    if !m.back.is_empty() {
        back = back.on_press(|s: &mut Teams| s.org_step(true));
    }
    let mut forward = nav("org-nav-forward", &crate::icons::ARROW_RIGHT, "Forward", !m.forward.is_empty());
    if !m.forward.is_empty() {
        forward = forward.on_press(|s: &mut Teams| s.org_step(false));
    }
    let nav_row = row().px(16.0).py(10.0).gap(4.0).child(home).child(back).child(forward);
    let Some(org) = model.cards.orgs.get(&m.person.0) else {
        let waiting = model.cards.loading.contains(&format!("org:{}", m.person.0));
        return col().w_full().child(nav_row).child(loading(s, waiting, "Loading the org chart…", "The org chart didn't load.", t));
    };
    let connector = || el().w(1.0).h(16.0).fill(t.border_strong);
    let mut column = col().w_full().items_center().px(16.0).pb(8.0);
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
        let more = Button::new(format!("Show {folded} more"))
            .variant(ButtonVariant::Outline)
            .control_size(ControlSize::Large)
            .leading(faces)
            .on_press(|s: &mut Teams| {
                if let Some(m) = s.org_mut() {
                    m.chain_expanded = true;
                }
            })
            .build(&t.kit).key("org-chain-more");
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
                .px(16.0)
                .pt(22.0)
                .pb(14.0)
                .gap(12.0)
                .items_center()
                .child(rule())
                .child(row().gap(6.0).items_center().child(text("You work with").font(t.kit.ty.ui_compact).color(t.secondary)).child(icon(&crate::icons::INFO, 13.0).color(t.tertiary)))
                .child(rule()),
        );
        let pages = org.works_with.len().div_ceil(WORKS_PER_PAGE);
        let page = m.works_page.min(pages.saturating_sub(1));
        // Out of the way while there is nothing that way, as the GPUI
        // app's.
        let pager = |key: &str, glyph: &'static rune::Icon, label: &str, enabled: bool| {
            let b = IconButton::new(glyph).variant(IconButtonVariant::Neutral).control_size(ControlSize::Large).label(label).help(label).build(&t.kit).key(key.to_owned());
            if enabled { b } else { b.opacity(0.0).inert() }
        };
        let mut prev = pager("org-works-prev", &crate::icons::CHEVRON_LEFT, "Earlier", page > 0);
        if page > 0 {
            prev = prev.on_press(|s: &mut Teams| {
                if let Some(m) = s.org_mut() {
                    m.works_page = m.works_page.saturating_sub(1);
                }
            });
        }
        let more = page + 1 < pages;
        let mut next = pager("org-works-next", &crate::icons::CHEVRON_RIGHT, "More", more);
        if more {
            next = next.on_press(|s: &mut Teams| {
                if let Some(m) = s.org_mut() {
                    m.works_page += 1;
                }
            });
        }
        let mut cards = row().grow(1.0).shrink().min_w(0.0).gap(10.0).justify_center();
        for p in org.works_with.iter().skip(page * WORKS_PER_PAGE).take(WORKS_PER_PAGE) {
            cards = cards.child(works_card(s, p, t));
        }
        out = out.child(row().w_full().px(16.0).pb(24.0).gap(10.0).items_center().child(prev).child(cards).child(next));
    }
    out
}

/// One person in the chain: a press moves the view to them. The person in
/// focus gets their office and a way to their profile instead.
fn org_card(s: &Teams, p: &OrgPerson, focus: bool, t: &Look) -> El {
    let key = format!("org-card-{}", p.id);
    let mut label = t.shown(&p.name).into_owned();
    let mut lines = col().w_full().gap(1.0);
    for (part, ink) in [(&p.title, t.secondary), (&p.department, t.tertiary)] {
        if !part.is_empty() {
            label.push_str(&format!(", {part}"));
            lines = lines.child(text(part.clone()).font(LINE).color(ink).truncate());
        }
    }
    if focus && !p.location.is_empty() {
        label.push_str(&format!(", {}", t.shown(&p.location)));
        lines = lines.child(t.name(&p.location).font(LINE).color(t.tertiary).truncate());
    }
    if p.reports > 0 {
        label.push_str(&format!(", direct reports: {}", p.reports));
    }
    let name = t.name(&p.name);
    let mut person = ListRow::new(label)
        .control_size(ControlSize::Large)
        .leading(super::avatar(s, &p.name, &p.id, s.m.read().people.of(&p.id), 52.0, t))
        .title_with(move |font, ink| col().w_full().child(name.font(font).color(ink).truncate()).child(lines));
    if p.reports > 0 {
        person = person.trailing_accessory(row().gap(4.0).items_center()
            .child(icon(&crate::icons::USERS, 13.0).color(t.tertiary))
            .child(text(p.reports.to_string()).font(LINE).color(t.tertiary)));
    }
    if focus {
        let view_profile = Button::new("View profile").variant(ButtonVariant::Outline)
            .on_press(|s: &mut Teams| set_tab(s, OrgTab::Overview)).build(&t.kit).key("org-view-profile");
        col().key(key).w_full().max_w(CARD_W).radius(t.kit.radius.lg).border(1.0, t.accent_edge).fill(t.canvas)
            .child(person.build(&t.kit))
            .child(rune_kit::Divider::horizontal().build(&t.kit))
            .child(row().px(12.0).py(8.0).child(view_profile))
    } else {
        let (id, name) = (p.id.clone(), p.name.clone());
        person.key(key).on_press(move |s: &mut Teams| s.org_go(&id, &name))
            .build(&t.kit).role("button").max_w(CARD_W).border(1.0, t.border)
    }
}

/// A "You work with" card: face, name, title, office.
fn works_card(s: &Teams, p: &OrgPerson, t: &Look) -> El {
    let (id, name) = (p.id.clone(), p.name.clone());
    let mut label = t.shown(&name).into_owned();
    let body = col().w_full().gap(3.0).items_center()
        .child(col().pb(6.0).child(super::avatar(s, &name, &id, s.m.read().people.of(&id), 48.0, t)))
        .child(t.name(&name).font(t.kit.ty.ui_medium).color(t.text).truncate());
    // Reserve both detail lines so tiles align when only some offices are known.
    let mut details = col().w_full().items_center().gap(3.0).min_h(2.0 * LINE.line_height + 3.0);
    if !p.title.is_empty() {
        label.push_str(&format!(", {}", p.title));
        details = details.child(text(p.title.clone()).font(LINE).color(t.secondary).truncate());
    }
    if !p.location.is_empty() {
        label.push_str(&format!(", {}", t.shown(&p.location)));
        details = details.child(t.name(&p.location).font(LINE).color(t.tertiary).truncate());
    }
    Button::new(label).variant(ButtonVariant::Outline).press_on_return(true)
        .label_with(move |_, _| body.child(details))
        .on_press(move |s: &mut Teams| s.org_go(&id, &name))
        .build(&t.kit).key(format!("org-works-{}", p.id)).w(158.0).h_fit().py(14.0).shrink().min_w(0.0)
}

/// The chart's people, whose pictures it draws: the chain above, the
/// directs and who they work with (the GPUI app's `org_people_ids`).
pub fn org_people_ids(org: &OrgChart) -> Vec<String> {
    org.chain.iter().chain(org.directs.iter()).chain(org.works_with.iter()).map(|p| p.id.clone()).filter(|id| !id.is_empty()).collect()
}
