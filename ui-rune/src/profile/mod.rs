//! A person's card (the GPUI app's `profile.rs`), opened when the pointer
//! rests on their avatar beside a message, and closed once it has left
//! the avatar and the card: who they are, their presence and hours, how
//! to reach them, and Chat and Org, the way into the organization view
//! (`org`). Its facts come from the People Cards service (a read), asked
//! for as the pointer arrives and once a minute per person at most, the
//! old card standing in while a new one comes.

mod hover;
pub mod org;

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use rune::{Align, El, Side, Tx, col, el, row, text};
use anomaly_rune_ui::{Button, ButtonSize, ButtonTone};
use rune_kit::{Card, ControlSize, CopyButton, Skeleton};
use teams_core::api::models::{Person, Profile};
use teams_core::api::{OrgChart, PeopleCard};

use crate::chrome;
use crate::layers::Layer;
use crate::look::{self, Look};
use crate::state::Teams;
use crate::timers::Timer;

pub use hover::ProfileHover;
pub use org::{OrgModal, OrgTab};

/// A card's answer is asked for again once it is this old.
const FRESH: Duration = Duration::from_secs(60);
pub use hover::{GRACE, INSTANT_WINDOW, OPEN_AFTER, in_instant_window};
/// How long the copy button shows its tick.
const COPIED_FOR: f64 = 1.5;

/// A line of the card: the kit's `text_xsmall`, and its medium weight.
const LINE: rune::TextStyle = look::SMALL;
const STRONG: rune::TextStyle = look::SECTION;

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
    /// Whose automatic reply is shown whole on their card (their
    /// address), past the two lines it starts as.
    pub reply_open: Option<String>,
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

impl Teams {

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
        let known = self.m.read().cards.externals.get(id).cloned();
        let went = self.svc.spawn(
            move |client| async move {
                let mri = format!("8:orgid:{uid}");
                let profile = match known {
                    Some(profile) => profile,
                    None => client.fetch_profile_details(std::slice::from_ref(&mri)).await.ok().and_then(|mut profiles| profiles.remove(&mri))
                        .unwrap_or_else(|| Profile { name: uname, ..Profile::default() }),
                };
                client.people_card(&uid, &profile).await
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
                log::warn!("Profile lookup failed: {e:#}");
                true
            }
        }
    }

    /// Open (or start) the 1:1 chat with `person` in the main pane.
    pub fn open_person_chat(&mut self, person: &Person, tx: &mut Tx) {
        let id = teams_model::vm::one_on_one_thread_id(&self.m.read().me.id, &person.object_id);
        #[cfg(target_arch = "wasm32")]
        let id = self.sample_chat_for(&person.object_id).unwrap_or(id);
        self.show_chat_titled(&id, Some(person.display_name.clone()), tx);
    }

    /// The chat view on conversation `id` in the main pane, titled `title`
    /// when the sidebar doesn't list it.
    pub fn show_chat_titled(&mut self, id: &str, title: Option<String>, tx: &mut Tx) {
        self.ui.cal.notice = None;
        let show_full_sidebar = self.ui.shell.view == teams_model::AppView::Activity;
        self.ui.shell.view = teams_model::AppView::Chat;
        if show_full_sidebar {
            self.refresh_sidebar();
        }
        self.select_titled(crate::state::Pane::Main, id, title, tx);
    }

    /// Open (or start) the 1:1 chat with the card's person.
    pub fn message_person(&mut self, id: &str, name: &str, tx: &mut Tx) {
        self.close_layer(Layer::ProfileCard);
        self.close_layer(Layer::OrgModal);
        let person = Person { object_id: id.to_owned(), display_name: name.to_owned(), email: None };
        self.open_person_chat(&person, tx);
    }

    /// Cards share the copied value and expiry across windows.
    fn contact_copied(&mut self, value: &str, tx: &mut Tx) {
        let until = self.ui.clock.now() + COPIED_FOR;
        self.m.write().cards.copied = Some((value.to_owned(), until));
        self.ui.timers.arm(until, Timer::CopiedOver);
        self.wake_for_timers(tx);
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

/// The card, under the avatar it was opened from.
pub fn view(s: &Teams, p: &ProfileCard) -> El {
    let model = s.m.read();
    let t = Look::current();
    let card = model.cards.cards.get(&p.user_id);
    let name = card.map(|c| c.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| p.name.clone());
    let availability = model.people.of(&p.user_id);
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
                .child(t.name(&name).key("profile-name").font(t.kit.ty.body_medium).color(t.text).truncate())
                .children(title.map(|x| text(x).key("profile-title").font(LINE).color(t.secondary).truncate()))
                .children(department.map(|x| text(x).font(LINE).color(t.tertiary).truncate())),
        );
    let (chat_id, chat_name, org_id, org_name) = (p.user_id.clone(), name.clone(), p.user_id.clone(), name.clone());
    let chat = action("Chat", &crate::icons::REPLY).on_press(move |s: &mut Teams, tx: &mut Tx| s.message_person(&chat_id, &chat_name, tx)).build(t.paint()).key("profile-chat");
    let org = action("Org", &crate::icons::USERS).on_press(move |s: &mut Teams| s.open_org_modal(&org_id, &org_name, OrgTab::Organization)).build(t.paint()).key("profile-org");
    let actions = row().px(10.0).pt(8.0).gap(4.0).child(chat).child(org);
    let body = match card {
        Some(c) => card_body(s, &p.user_id, c, &t),
        None if model.cards.loading.contains(&p.user_id) => skeleton(&t),
        None => unavailable(s, &p.user_id, &name, OrgTab::Overview, &t),
    };
    // No backdrop: the pointer is free to leave it, which closes it. A
    // press on its padding is its own. On glass while it is on, else the
    // kit's raised surface (a HoverCard's, which can't anchor to an avatar
    // it doesn't wrap: gap G6), arriving as the kit's overlays do.
    let k = &t.kit;
    let card = col().w(340.0).pb(12.0);
    let card = if t.glass { chrome::floating(&t, card.radius(k.radius.xl)) } else { rune_kit::popover::raised(k, card, k.radius.xl) };
    let card = card
        .key("profile-card")
        .child(header)
        .child(actions)
        .child(body.max_h(rune::memo::layout_with("root", |r| (r[3] - 164.0).max(96.0)).unwrap_or(520.0))
            .scroll(rune::ScrollSpec { stick_bottom: false }).key("profile-scroll"))
        .on_press(|_: &mut Teams| {}).cursor(rune::Cursor::Default)
        .on_hover_change(|s: &mut Teams, inside, tx| {
            s.note_card_hover(inside);
            s.wake_for_timers(tx);
        });
    let side = if p.anchor.starts_with("person-anchor-") { Side::Right } else { Side::Bottom };
    chrome::raised_in(k, card, &p.anchor, side, Align::Start, 6.0)
}

/// A person's avatar with their presence dot when it is known.
pub fn avatar(s: &Teams, name: &str, id: &str, availability: Option<&str>, size: f32, t: &Look) -> El {
    let picture = s.m.read().media.picture(&crate::media::Pic::Avatar(id.to_owned()));
    let dot = (size * 0.28).max(10.0);
    el().size(size, size).child(crate::avatar::person(name, id, picture.as_ref(), size)).children(availability.map(|a| {
        crate::people::badge(Some(a), dot, t.kit.c.surface_raised, t).key("profile-presence").pin(None, None, Some(-1.0), Some(-1.0))
    }))
}

fn action(label: &str, glyph: &'static rune::Icon) -> Button {
    Button::new(label).icon(glyph).tone(ButtonTone::GhostMuted).size(ButtonSize::Small)
}

// Service errors can include directory details and request URLs. Keep them
// out of both the visible message and the accessibility tree.
fn unavailable(s: &Teams, id: &str, name: &str, tab: OrgTab, t: &Look) -> El {
    let (id, name) = (id.to_owned(), name.to_owned());
    let (key, title) = match tab {
        OrgTab::Overview => ("profile-retry", "Their card didn't load."),
        OrgTab::Organization => ("org-retry", "The org chart didn't load."),
    };
    let retry = Button::new("Try again").on_press(move |s: &mut Teams| match tab {
        OrgTab::Overview => s.ensure_people_card(&id, &name),
        OrgTab::Organization => s.ensure_org_chart(&id, &name),
    }).build(t.paint()).key(key);
    let note = if s.svc.online() { "Check your connection and try again." } else { "Directory details are unavailable offline." };
    anomaly_rune_ui::EmptyState::new("lookup-error", &crate::icons::USERS, title)
        .description(note).action(retry).build(t.paint()).py(14.0)
}

/// The card's body before its answer is in: the facts box and the
/// contact lines as bars where the text will be.
fn skeleton(t: &Look) -> El {
    // The default surface colour disappears against the glass card.
    let placeholder = || Skeleton::new().color(t.kit.c.border_strong);
    let bar = |w: f32| row().gap(8.0).items_center().h(16.0)
        .child(placeholder().circle(13.0).build(&t.kit))
        .child(placeholder().size(w, 10.0).build(&t.kit));
    let facts = col().key("profile-skeleton").mx(14.0).mt(10.0).px(12.0).py(8.0).gap(6.0).radius(8.0).fill(t.inset).child(bar(150.0)).child(bar(120.0));
    let contact = col().px(14.0).pt(10.0).gap(6.0).child(text("Contact").font(STRONG).color(t.text)).child(bar(180.0)).child(bar(110.0)).child(bar(140.0));
    col().child(facts).child(contact)
}

/// The card's facts: presence and hours, then how to reach them (the
/// org view's Overview too).
pub fn card_body(s: &Teams, id: &str, c: &PeopleCard, t: &Look) -> El {
    let now = chrono::Utc::now();
    let mut p = t.paint();
    p.m.row_py = 1.0;
    p.m.row_h_described = 40.0;
    let fact = |label: &str, value: String| {
        anomaly_rune_ui::FactRow::new(format!("profile-{label}"), label, value)
            .wrap(true).selectable(!t.streamer)
    };
    // "Last seen 53 m ago · Free"
    let seen = s.m.read().people.last_active.get(id).and_then(|time| chrono::DateTime::parse_from_rfc3339(time).ok()).map(|at| match now.signed_duration_since(at.with_timezone(&chrono::Utc)).num_minutes() {
        m if m < 1 => "Active now".to_owned(),
        m if m < 60 => format!("Last seen {m} m ago"),
        m if m < 60 * 24 => format!("Last seen {} h ago", m / 60),
        m => format!("Last seen {} d ago", m / (60 * 24)),
    });
    // While their automatic replies are on, that and when they end, as
    // the official client's card says it: "Out of office until 7:00 PM".
    // Out of office by their calendar alone (no replies on), it says
    // "Out of office" in place of when they are next free.
    let status = match &c.out_of_office {
        Some(away) => Some(out_of_office_until(away.until.map(|until| until.with_timezone(&chrono::Local)), chrono::Local::now().date_naive())),
        None if s.m.read().people.of(id) == Some("OutOfOffice") => Some("Out of office".to_owned()),
        None => c.next_availability(now, *chrono::Local::now().offset()),
    };
    let note = c.out_of_office.as_ref().map(|away| away.note.as_str()).filter(|note| !note.is_empty()).map(|note| reply(s, c, note, t));
    let availability = match (seen, status) {
        (Some(a), Some(b)) => Some(format!("{a} · {b}")),
        (one, other) => one.or(other),
    };
    let hours = |x: &str| chrono::NaiveTime::parse_from_str(x, "%H:%M:%S%.f").ok().map(|t| t.format(teams_core::clock::time()).to_string());
    let work = hours(&c.work_start).zip(hours(&c.work_end)).map(|(a, b)| format!("{a} - {b}"));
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
        format!("{} · {rel}", theirs.format(teams_core::clock::time()))
    });
    let mut facts = col().role("description-list").label("Availability");
    let mut has_facts = false;
    for (label, value) in [("Status", availability), ("Work hours", work), ("Local time", clock)] {
        if let Some(value) = value {
            facts = facts.child(fact(label, value).build(p));
            has_facts = true;
        }
    }
    let facts = has_facts.then(|| col().key("profile-facts").mx(14.0).mt(10.0)
        .py(4.0).radius(8.0).fill(t.inset).child(facts));
    let mut contact = col().role("description-list").label("Contact");
    for (label, value, help, key) in [
        ("Email", &c.email, "Copy email address", "profile-copy-email"),
        ("Phone", &c.phone, "Copy phone number", "profile-copy-phone"),
    ] {
        if value.is_empty() { continue }
        let copied = s.m.read().cards.copied.as_ref().is_some_and(|(e, _)| e == value);
        let original = value.clone();
        let button = CopyButton::new(value)
            .control_size(ControlSize::Small)
            .label(help).help(help).copied(copied).copied_help("Copied")
            .on_copy(move |s: &mut Teams, tx| s.contact_copied(&original, tx))
            .build(&t.kit).key(key);
        contact = contact.child(fact(label, t.shown(value).into_owned()).trailing(button).build(p));
    }
    for (label, value) in [("Office", &c.office), ("Reports to", &c.manager_name)] {
        if !value.is_empty() {
            contact = contact.child(fact(label, t.shown(value).into_owned()).build(p));
        }
    }
    let contact = col().key("profile-contact").px(14.0).pt(10.0).gap(6.0)
        .child(text("Contact").font(STRONG).color(t.text)).child(contact);
    col().children(note).children(facts).child(contact)
}

/// "Out of office until 7:00 PM" where the replies end today (`today`),
/// "until Dec 12" on another day, and "Out of office" where they were
/// switched on by hand (the GPUI app's `render_card_body`).
pub fn out_of_office_until(until: Option<chrono::DateTime<chrono::Local>>, today: chrono::NaiveDate) -> String {
    match until {
        Some(until) if until.date_naive() == today => format!("Out of office until {}", until.format(teams_core::clock::time())),
        Some(until) => format!("Out of office until {}", until.format("%b %d")),
        None => "Out of office".to_owned(),
    }
}

/// Whether an automatic reply is more than its two lines show, so that
/// the card offers the rest.
pub fn reply_is_long(note: &str) -> bool {
    note.chars().count() > 90 || note.contains('\n')
}

/// Their automatic reply, over the facts as the official client's card
/// has it: an edge in the out-of-office hue, two lines of the reply, and
/// the rest on a press (the GPUI app's `profile-reply`).
fn reply(s: &Teams, c: &PeopleCard, note: &str, t: &Look) -> El {
    let mark = crate::people::color(Some("OutOfOffice"), t);
    let open = s.m.read().cards.reply_open.as_deref() == Some(c.email.as_str());
    let long = reply_is_long(note);
    // The names it gives (who to write to meanwhile) are scrambled in
    // streamer mode, as a message's are.
    let known = s.known_names(crate::state::Pane::Main);
    let note = t.scrubbed(&known, note);
    let note = note.as_ref();
    // Closed, it is one run of words: a reply's own line breaks would
    // each count as a line, uncut.
    let words = if open {
        text(note.to_owned()).key("profile-reply-text").font(LINE).color(t.text).wrap().w_full()
    } else {
        text(note.split_whitespace().collect::<Vec<_>>().join(" ")).key("profile-reply-text").font(LINE).color(t.text).max_lines(2).w_full()
    };
    let mut card = Card::new().accent(mark).title("Out of office", Some(&crate::icons::CLOCK)).child(words);
    if long {
        card = card.child(text(if open { "See less" } else { "See more" }).key("profile-reply-more").font(LINE).color(t.accent_text));
    }
    let mut block = card.build(&t.kit).key("profile-reply");
    if long {
        // Collapsible has a fixed-height trigger. Here the entire reply
        // remains the trigger, including its paragraphs when expanded.
        let who = c.email.clone();
        block = t.kit.focus_ring(t.kit.interactive(block), 2.0, -2.0)
            .role("button").expanded(open).focusable(true).press_on_return()
            .label(if open { "See less of the reply" } else { "See more of the reply" })
            .on_press(move |s: &mut Teams| {
                s.m.write().cards.reply_open = (!open).then(|| who.clone());
            });
    }
    col().px(14.0).pt(10.0).child(block)
}
