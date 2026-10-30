//! A person's card (the GPUI app's `profile.rs`), opened when the pointer
//! rests on their avatar beside a message, and closed once it has left
//! the avatar and the card: who they are, their presence and hours, how
//! to reach them, and Chat and Org, the way into the organization view
//! (`org`). Its facts come from the People Cards service (a read), asked
//! for as the pointer arrives and once a minute per person at most, the
//! old card standing in while a new one comes.

pub mod org;

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use rune::{Align, Cursor, El, Side, TextStyle, Tx, col, el, icon, row, text};
use teams_core::api::models::{Person, Profile};
use teams_core::api::{OrgChart, PeopleCard, PersonRef};

use crate::layers::Layer;
use crate::look::Look;
use crate::menu;
use crate::state::Teams;
use crate::timers::Timer;

pub use org::{OrgModal, OrgTab};

/// A card's answer is asked for again once it is this old.
const FRESH: Duration = Duration::from_secs(60);
/// The pointer rests this long on an avatar before its card opens (the
/// GPUI app's `OPEN_DELAY`).
pub const OPEN_AFTER: Duration = Duration::from_millis(550);
/// The card stays this long once the pointer has left it and its avatar
/// (the GPUI app's hover intent's grace).
pub const GRACE: Duration = Duration::from_millis(250);
/// How long the copy button shows its tick.
const COPIED_FOR: f64 = 1.5;

const NAME: TextStyle = TextStyle::new(15.0, 600.0).lh(24.3);
const LINE: TextStyle = TextStyle::new(12.0, 400.0).lh(19.4);
const STRONG: TextStyle = TextStyle::new(12.0, 600.0).lh(19.4);
const SMALL: TextStyle = TextStyle::new(10.5, 400.0).lh(17.0);

/// What the service said of people: their cards and org charts, by object
/// id.
#[derive(Default)]
pub struct Cards {
    pub cards: HashMap<String, PeopleCard>,
    /// When each card came.
    pub at: HashMap<String, Instant>,
    pub orgs: HashMap<String, OrgChart>,
    /// The cards (by id) and charts (`org:<id>`) on their way.
    pub loading: HashSet<String>,
    /// The address just copied from a card, which shows a tick, until when
    /// on the poll clock.
    pub copied: Option<(String, f64)>,
    /// The directory's profiles of the sidebar's people (`resolve_profiles`):
    /// a card's title and department until its own answer comes.
    pub directory: HashMap<String, Profile>,
    /// Those of people from another organisation (an address or an
    /// organisation known), which their card takes in place of asking
    /// the federated lookup again.
    pub externals: HashMap<String, Profile>,
}

impl Cards {
    /// `id`'s directory profile came.
    pub fn note_profile(&mut self, id: &str, profile: Profile) {
        if profile.email.is_some() || profile.organisation.is_some() {
            self.externals.insert(id.to_owned(), profile.clone());
        }
        self.directory.insert(id.to_owned(), profile);
    }

    /// What a card says of `id` (`from_card`), else the directory
    /// (`from_directory`), when either says anything.
    pub fn known(&self, id: &str, from_card: fn(&PeopleCard) -> &str, from_directory: fn(&Profile) -> &str) -> Option<String> {
        let card = self.cards.get(id).map(from_card).filter(|x| !x.is_empty());
        card.or_else(|| self.directory.get(id).map(from_directory).filter(|x| !x.is_empty())).map(str::to_owned)
    }
}

/// The card while open: whose, and the element it hangs from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileCard {
    pub user_id: String,
    pub name: String,
    pub anchor: String,
}

/// Whether the pointer is on the open card's avatar, or on the card: the
/// card goes once it is on neither.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProfileHover {
    pub avatar: bool,
    pub card: bool,
}

impl Teams {
    /// `user_id`'s card under the element keyed `anchor` (their avatar).
    /// My own avatar opens none, as in the GPUI app.
    pub fn open_profile(&mut self, user_id: &str, name: &str, anchor: &str) {
        if user_id.is_empty() || user_id == self.m.read().me.id {
            return;
        }
        self.ui.layers.profile_card = Some(ProfileCard { user_id: user_id.to_owned(), name: name.to_owned(), anchor: anchor.to_owned() });
        self.ensure_people_card(user_id, name);
    }

    /// The pointer has rested on (`inside`), or stayed off, the avatar
    /// keyed `anchor` of `user_id` (the GPUI app's `person_anchor_hover`
    /// and `tick_profile_hover`, the delays rune's): their card opens, in
    /// place of another's; it closes once the pointer is off the avatar
    /// and the card.
    pub fn note_avatar_hover(&mut self, user_id: &str, name: &str, anchor: &str, inside: bool) {
        let open_here = self.ui.layers.profile_card.as_ref().is_some_and(|c| c.anchor == anchor);
        if inside && !open_here {
            self.open_profile(user_id, name, anchor);
            self.ui.menus.profile_hover = ProfileHover { avatar: true, card: false };
        } else if open_here {
            self.ui.menus.profile_hover.avatar = inside;
            self.close_card_once_left();
        }
    }

    /// The pointer came onto the open card, or has stayed off it.
    pub fn note_card_hover(&mut self, inside: bool) {
        self.ui.menus.profile_hover.card = inside;
        self.close_card_once_left();
    }

    fn close_card_once_left(&mut self) {
        let h = self.ui.menus.profile_hover;
        if !h.avatar && !h.card && self.ui.layers.profile_card.is_some() {
            self.close_layer(Layer::ProfileCard);
        }
    }

    /// Ask for `id`'s card unless one came within the minute or one is on
    /// its way. Someone from another organisation has an empty card; the
    /// federated profile gives their address and organisation.
    pub fn ensure_people_card(&mut self, id: &str, name: &str) {
        {
            let cards = &mut self.m.write().cards;
            let fresh = cards.at.get(id).is_some_and(|at| at.elapsed() < FRESH);
            if fresh || !cards.loading.insert(id.to_owned()) {
                return;
            }
        }
        let (uid, uname, key) = (id.to_owned(), name.to_owned(), id.to_owned());
        // Someone from another organisation whose profile the sidebar's
        // resolution already has: theirs is reused, not asked for again.
        let known = self.m.cards.externals.get(id).cloned();
        let went = self.svc.spawn(
            move |client| async move {
                let mut card = client.people_card(PersonRef { id: &uid, name: &uname, email: None }).await?;
                if card.email.is_empty() {
                    let mri = format!("8:orgid:{uid}");
                    let ext = match known {
                        Some(known) => Some(known),
                        None => client.fetch_profile_details(std::slice::from_ref(&mri)).await.ok().and_then(|mut m| m.remove(&mri)),
                    };
                    if let Some(ext) = ext {
                        card.email = ext.email.unwrap_or_default();
                        if card.department.is_empty() {
                            card.department = ext.organisation.unwrap_or_default();
                        }
                    }
                }
                anyhow::Ok(card)
            },
            move |s: &mut Teams, result, _| s.on_people_card(&key, result),
        );
        if !went {
            self.m.write().cards.loading.remove(id);
        }
    }

    /// `id`'s card came, or didn't. Whether the view changed.
    pub fn on_people_card(&mut self, id: &str, result: anyhow::Result<PeopleCard>) -> bool {
        let cards = &mut self.m.write().cards;
        cards.loading.remove(id);
        match result {
            Ok(card) => {
                cards.at.insert(id.to_owned(), Instant::now());
                cards.cards.insert(id.to_owned(), card);
                true
            }
            Err(e) => {
                log::warn!("profile card for {id}: {e:#}");
                false
            }
        }
    }

    /// Open (or start) the 1:1 chat with `person` in the main pane.
    pub fn open_person_chat(&mut self, person: &Person, tx: &mut Tx) {
        let id = teams_model::vm::one_on_one_thread_id(&self.m.read().me.id, &person.object_id);
        self.show_chat_titled(&id, Some(person.display_name.clone()), tx);
    }

    /// The chat view on conversation `id` in the main pane, titled `title`
    /// when the sidebar doesn't list it.
    pub fn show_chat_titled(&mut self, id: &str, title: Option<String>, tx: &mut Tx) {
        self.ui.shell.view = teams_model::AppView::Chat;
        self.select_titled(crate::state::Pane::Main, id, title, tx);
    }

    /// Open (or start) the 1:1 chat with the card's person.
    pub fn message_person(&mut self, id: &str, name: &str, tx: &mut Tx) {
        self.close_layer(Layer::ProfileCard);
        self.close_layer(Layer::OrgModal);
        let person = Person { object_id: id.to_owned(), display_name: name.to_owned(), email: None };
        self.open_person_chat(&person, tx);
    }

    /// Put `email` on the clipboard, the button showing a tick a moment.
    fn copy_email(&mut self, email: &str, tx: &mut Tx) {
        tx.copy(email.to_owned());
        let until = self.ui.clock.now() + COPIED_FOR;
        self.m.write().cards.copied = Some((email.to_owned(), until));
        self.ui.timers.arm(until, Timer::CopiedOver);
    }

    /// The copy button's tick has shown long enough (its timer, which
    /// fires within the millisecond the clock rounds to).
    pub(crate) fn copied_over(&mut self, now: f64) -> bool {
        let over = self.m.read().cards.copied.as_ref().is_some_and(|(_, until)| *until <= now + 0.001);
        if over {
            self.m.write().cards.copied = None;
        }
        over
    }

}

/// The presence a card shows: the card's, else what the window knows.
fn shown_presence<'a>(m: &'a crate::state::Model, card: Option<&'a PeopleCard>, id: &str) -> Option<&'a str> {
    card.map(|c| c.availability.as_str()).filter(|a| !a.is_empty()).or_else(|| m.people.of(id))
}

/// The card, under the avatar it was opened from.
pub fn view(s: &Teams, p: &ProfileCard) -> El {
    let model = s.m.read();
    let t = Look::current();
    let card = model.cards.cards.get(&p.user_id);
    let name = card.map(|c| c.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| p.name.clone());
    let availability = shown_presence(&model, card, &p.user_id);
    // The directory's title and department stand in until the card's
    // own answer comes.
    let title = model.cards.known(&p.user_id, |c| &c.title, |d| &d.title);
    let department = model.cards.known(&p.user_id, |c| &c.department, |d| &d.department);
    let header = row()
        .px(14.0)
        .pt(14.0)
        .gap(12.0)
        .items_center()
        .child(avatar(s, &name, &p.user_id, availability, 56.0, &t))
        .child(
            col()
                .min_w(0.0)
                .shrink()
                .gap(1.0)
                .child(t.name(&name).key("profile-name").font(NAME).color(t.text).truncate())
                .children(title.map(|x| text(x).key("profile-title").font(LINE).color(t.secondary).truncate()))
                .children(department.map(|x| text(x).font(LINE).color(t.tertiary).truncate())),
        );
    let (chat_id, chat_name, org_id, org_name) = (p.user_id.clone(), name.clone(), p.user_id.clone(), name.clone());
    let actions = row()
        .px(14.0)
        .pt(8.0)
        .gap(2.0)
        .child(action(&t, "profile-chat", &crate::icons::REPLY, "Chat").on_press_tx(move |s: &mut Teams, tx: &mut Tx| s.message_person(&chat_id, &chat_name, tx)))
        .child(action(&t, "profile-org", &crate::icons::USERS, "Org").on_press(move |s: &mut Teams| s.open_org_modal(&org_id, &org_name, OrgTab::Organization)));
    let body = match card {
        Some(c) => card_body(s, c, &t),
        None => skeleton(&t),
    };
    // No backdrop: the pointer is free to leave it, which closes it. A
    // press on its padding is its own.
    menu::glass(&t, col().w(340.0).pb(12.0).radius(12.0))
        .key("profile-card")
        .child(header)
        .child(actions)
        .child(body)
        .on_press(|_: &mut Teams| {})
        .on_hover_change(|s: &mut Teams, inside, _| s.note_card_hover(inside))
        .hover_delays(Duration::ZERO, GRACE)
        .anchored_fit(p.anchor.clone(), Side::Bottom, Align::Start, 6.0)
}

/// A person's avatar with their presence dot when it is known.
pub fn avatar(s: &Teams, name: &str, id: &str, availability: Option<&str>, size: f32, t: &Look) -> El {
    let picture = s.m.read().media.picture(&crate::media::Pic::Avatar(id.to_owned()));
    let dot = (size * 0.28).max(10.0);
    el().size(size, size).child(crate::avatar::person(name, id, picture.as_ref(), size)).children(availability.map(|a| {
        col()
            .key("profile-presence")
            .size(dot, dot)
            .radius(dot / 2.0)
            .fill(crate::people::color(Some(a), t))
            .border(2.0, t.raised)
            .pin(None, None, Some(-1.0), Some(-1.0))
    }))
}

/// One of the card's two actions: a glyph over its word.
fn action(t: &Look, key: &str, glyph: &'static rune::Icon, label: &str) -> El {
    col()
        .key(key)
        .w(56.0)
        .py(6.0)
        .gap(3.0)
        .items_center()
        .radius(7.0)
        .hover(t.overlay)
        .press(t.overlay_strong)
        .cursor(Cursor::Pointer)
        .child(icon(glyph, 16.0).color(t.secondary))
        .child(text(label).font(SMALL).color(t.tertiary))
}

/// The card's body before its answer is in: the facts box and the
/// contact lines as bars where the text will be.
fn skeleton(t: &Look) -> El {
    let bar = |w: f32| row().gap(8.0).items_center().h(16.0).child(col().size(13.0, 13.0).radius(6.5).fill(t.overlay)).child(col().w(w).h(10.0).radius(5.0).fill(t.overlay));
    let facts = col().key("profile-skeleton").mx(14.0).mt(10.0).px(12.0).py(8.0).gap(6.0).radius(8.0).fill(t.inset).child(bar(150.0)).child(bar(120.0));
    let contact = col().px(14.0).pt(10.0).gap(6.0).child(text("Contact").font(STRONG).color(t.text)).child(bar(180.0)).child(bar(110.0)).child(bar(140.0));
    col().child(facts).child(contact)
}

/// The card's facts: presence and hours, then how to reach them (the
/// org view's Overview too).
pub fn card_body(s: &Teams, c: &PeopleCard, t: &Look) -> El {
    let now = chrono::Utc::now();
    let mut lines: Vec<String> = Vec::new();
    // "Last seen 53 m ago · Free"
    let seen = chrono::DateTime::parse_from_rfc3339(&c.last_active).ok().map(|at| match now.signed_duration_since(at.with_timezone(&chrono::Utc)).num_minutes() {
        m if m < 1 => "Active now".to_owned(),
        m if m < 60 => format!("Last seen {m} m ago"),
        m if m < 60 * 24 => format!("Last seen {} h ago", m / 60),
        m => format!("Last seen {} d ago", m / (60 * 24)),
    });
    let status = c.next_availability(now, *chrono::Local::now().offset());
    if c.out_of_office {
        lines.push("Out of office".to_owned());
    }
    match (seen, status) {
        (Some(a), Some(b)) => lines.push(format!("{a} · {b}")),
        (Some(a), None) | (None, Some(a)) => lines.push(a),
        (None, None) => {}
    }
    let hours = |x: &str| chrono::NaiveTime::parse_from_str(x, "%H:%M:%S%.f").ok().map(|t| t.format("%-I:%M %p").to_string());
    if let (Some(a), Some(b)) = (hours(&c.work_start), hours(&c.work_end)) {
        lines.push(format!("Work hours: {a} - {b}"));
    }
    // Their local time, and how it relates to ours.
    let clock = c.tz_offset_hours.map(|offset| {
        let theirs = now + chrono::Duration::minutes((offset * 60.0) as i64);
        let ours = chrono::Local::now().offset().local_minus_utc() as f32 / 3600.0;
        let diff = offset - ours;
        let rel = if diff.abs() < 0.01 {
            "Same time zone as you".to_owned()
        } else {
            let h = diff.abs();
            let n = if h.fract() == 0.0 { format!("{}", h as i64) } else { format!("{h:.1}") };
            format!("{n} h {}", if diff > 0.0 { "ahead of you" } else { "behind you" })
        };
        format!("{} · {rel}", theirs.format("%-I:%M %p"))
    });
    let fact = |glyph: &'static rune::Icon, line: String, quiet: bool| {
        row().gap(8.0).items_center().child(icon(glyph, 13.0).color(t.tertiary)).child(text(line).font(LINE).color(if quiet { t.secondary } else { t.text }).truncate().shrink())
    };
    let has_facts = !lines.is_empty() || clock.is_some();
    let mut facts = col().key("profile-facts").mx(14.0).mt(10.0).px(12.0).py(8.0).gap(6.0).radius(8.0).fill(t.inset);
    for line in lines {
        facts = facts.child(fact(&crate::icons::CLOCK, line, false));
    }
    if let Some(clock) = clock {
        facts = facts.child(fact(&crate::icons::CLOCK, clock, true));
    }
    let mut contact = col().key("profile-contact").px(14.0).pt(10.0).gap(6.0).child(text("Contact").font(STRONG).color(t.text));
    if !c.email.is_empty() {
        // The address, with a button that copies it (a tick a moment after).
        let copied = s.m.read().cards.copied.as_ref().is_some_and(|(e, _)| *e == c.email);
        let email = c.email.clone();
        let button = col()
            .key("profile-copy-email")
            .padding(3.0)
            .radius(5.0)
            .hover(t.overlay)
            .cursor(Cursor::Pointer)
            .child(if copied { icon(&crate::icons::CHECK, 13.0).color(t.success) } else { icon(&crate::icons::COPY, 13.0).color(t.tertiary) })
            .on_press_tx(move |s: &mut Teams, tx: &mut Tx| s.copy_email(&email, tx));
        // Scrambled in streamer mode, as the name it spells; the button
        // copies it as it is.
        contact = contact.child(fact(&crate::icons::SEND, t.shown(&c.email).into_owned(), false).child(button));
    }
    if !c.phone.is_empty() {
        contact = contact.child(fact(&crate::icons::PHONE, c.phone.clone(), false));
    }
    if !c.office.is_empty() {
        contact = contact.child(fact(&crate::icons::MAP_PIN, c.office.clone(), false));
    }
    if !c.manager_name.is_empty() {
        contact = contact.child(fact(&crate::icons::USERS, format!("Reports to {}", t.shown(&c.manager_name)), true));
    }
    // Nothing known of their presence or hours (someone from another
    // organisation): no empty box for it.
    col().children(has_facts.then_some(facts)).child(contact)
}
