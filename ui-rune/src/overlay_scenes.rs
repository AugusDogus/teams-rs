//! Scenes of the menus, dialogs, cards and the palette (`--scene`), over
//! the synthetic fixtures with the design review open: each opens one, as
//! a press or a shortcut would. Their people, cards and charts are
//! invented.

use teams_core::api::models::{MessageHit, Person};
use teams_core::api::{OrgChart, OrgPerson, PeopleCard};

use crate::menus::{DurationDraft, MenuTarget, PresenceDuration, PresenceMenu, PresenceSub, SubMenu};
use crate::palette::SearchMode;
use crate::profile::OrgTab;
use crate::scenes::DESIGN_REVIEW;
use crate::state::{Pane, Teams};

/// The design review's last message, from Clara: a card hangs off her
/// avatar beside it.
const LENA_LAST: &str = "1793185380031";

/// The fixtures signed in, the design review open, its people named and
/// a few of them present.
fn base() -> Teams {
    let mut s = crate::scenes::fixtures();
    s.m.write().me = crate::testing::fixture_me();
    for (id, name) in [("fx-lena", "Clara Whitmore"), ("fx-sam", "Felix Calder"), ("fx-mira", "Sloane Avery")] {
        s.m.write().sidebar.names.insert(id.to_owned(), name.to_owned());
    }
    for (id, availability) in [("fx-lena", "Available"), ("fx-sam", "Busy"), ("fx-mira", "Away")] {
        s.m.write().people.presence.insert(id.to_owned(), availability.to_owned());
    }
    s.m.write().people.mine = Some("Available".to_owned());
    s.open(Pane::Main, DESIGN_REVIEW, None);
    s
}

/// A chat row's menu, its sections submenu out.
pub fn sidebar_menu(s: &mut Teams) {
    *s = base();
    s.open_sidebar_menu(DESIGN_REVIEW, MenuTarget::Chat, false, (150.0, 214.0));
    if let Some(m) = s.ui.layers.sidebar_menu.as_mut() {
        m.open = Some(SubMenu::Sections);
    }
}

/// A channel row's menu, its notifications submenu out.
pub fn channel_menu(s: &mut Teams) {
    *s = base();
    s.open_sidebar_menu("19:fx-eng-builds@thread.tacv2", MenuTarget::Channel, false, (120.0, 420.0));
    if let Some(m) = s.ui.layers.sidebar_menu.as_mut() {
        m.open = Some(SubMenu::Notify);
    }
}

/// Our message's menu, with text selected.
pub fn msg_menu(s: &mut Teams) {
    *s = base();
    s.open_msg_menu(Pane::Main, "1793184720027", (760.0, 380.0), Some("Let's keep it".to_owned()));
}

/// A link's menu.
pub fn link_menu(s: &mut Teams) {
    *s = base();
    s.open_link_menu("https://example.com/design/spacing", (520.0, 420.0));
}

/// The design review's members, Felix's row hovered.
pub fn members(s: &mut Teams) {
    *s = base();
    s.open_members_menu(Pane::Main);
    if let Some(m) = s.ui.layers.members_menu.as_mut() {
        m.hovered = Some("fx-sam".to_owned());
    }
}

/// My presence's menu, its status submenu out.
pub fn presence_menu(s: &mut Teams) {
    *s = base();
    s.m.write().people.my_note = Some("Heads down on the spacing tokens".to_owned());
    s.m.write().people.my_location = Some("Remote".to_owned());
    s.ui.layers.presence_menu = Some(PresenceMenu { sub: Some(PresenceSub::Status), ..PresenceMenu::default() });
}

/// Multi-account profile menu with Switch accounts submenu open.
pub fn accounts_menu(s: &mut Teams) {
    *s = base();
    s.m.write().people.my_note = Some("Reviewing release checklist".to_owned());
    s.m.write().people.my_location = Some("Remote".to_owned());
    s.seed_demo_accounts();
    s.ui.layers.presence_menu = Some(PresenceMenu { sub: Some(PresenceSub::Accounts), ..PresenceMenu::default() });
}

/// Multi-account Manage accounts modal dialog.
pub fn accounts_manage(s: &mut Teams) {
    *s = base();
    s.seed_demo_accounts();
    s.open_manage_accounts();
}

/// The presence menu writing a status message, its field empty.
pub fn presence_status(s: &mut Teams) {
    *s = base();
    s.ui.layers.presence_menu = Some(PresenceMenu { editing: true, ..PresenceMenu::default() });
    s.ui.menus.status_note = rune::TextEdit::new("");
    s.ui.menus.status_note.focused = true;
}

/// A new group of Felix and Clara, a draft until its first message.
pub fn draft_group(s: &mut Teams) {
    *s = base();
    let people = vec![person("fx-sam", "Felix Calder", "sam@example.com"), person("fx-lena", "Clara Whitmore", "lena@example.com")];
    s.start_group_draft(people, &mut rune::Tx::default());
}

/// The design review loading past the delay: the top bar's spinner.
pub fn header_loading(s: &mut Teams) {
    *s = base();
    if let Some(conv) = s.m.write().conv_mut(Pane::Main) {
        conv.net.loading_since = Some(-1.0);
    }
}

/// The status duration dialog.
pub fn duration(s: &mut Teams) {
    *s = base();
    s.ui.layers.duration_dialog = Some(DurationDraft { availability: "Busy", reset_after: PresenceDuration::Minutes(60) });
}

/// Clara's card, open under her avatar.
pub fn profile(s: &mut Teams) {
    *s = base();
    s.on_people_card("fx-lena", Ok(lena_card()));
    s.open_profile("fx-lena", "Clara Whitmore", &format!("pa-{LENA_LAST}"));
}

/// Clara's card while her automatic replies are on, until a day ahead:
/// the reply over the facts, long enough to offer the rest, and her
/// presence the out-of-office ring.
pub fn profile_away(s: &mut Teams) {
    *s = base();
    let mut card = lena_card();
    // (The type isn't named outside teams-core: made by its default.)
    let away = card.out_of_office.insert(Default::default());
    away.until = chrono::Utc::now().checked_add_signed(chrono::Duration::days(3));
    away.note = "I am out of the office until Monday with limited access to email.\nFor anything about the spacing tokens, please write to Vivian Rhodes; for the release train, Sloane Avery has the notes.".to_owned();
    s.on_people_card("fx-lena", Ok(card));
    s.m.write().people.presence.insert("fx-lena".to_owned(), "OutOfOffice".to_owned());
    s.open_profile("fx-lena", "Clara Whitmore", &format!("pa-{LENA_LAST}"));
}

/// Clara's card before its answer is in.
pub fn profile_loading(s: &mut Teams) {
    *s = base();
    s.m.write().cards.loading.insert("fx-lena".to_owned());
    s.open_profile("fx-lena", "Clara Whitmore", &format!("pa-{LENA_LAST}"));
}

/// The organization view on Clara.
pub fn org(s: &mut Teams) {
    *s = base();
    s.on_people_card("fx-lena", Ok(lena_card()));
    s.m.write().cards.orgs.insert("fx-lena".to_owned(), lena_org());
    s.open_org_modal("fx-lena", "Clara Whitmore", OrgTab::Organization);
}

/// The palette at its root.
pub fn palette(s: &mut Teams) {
    *s = base();
    s.open_search();
}

/// The palette on a query, with people and a message found.
pub fn palette_query(s: &mut Teams) {
    *s = base();
    show_query(s);
}

pub(crate) fn show_query(s: &mut Teams) {
    s.open_search();
    s.ui.palette.field = rune::TextEdit::new("re");
    s.ui.palette.field.focused = true;
    s.ui.palette.people = vec![person("fx-ruth", "Vivian Rhodes", "vivian.rhodes@example.com")];
    s.ui.palette.hits = vec![MessageHit {
        conversation_id: "19:fx-release-train@thread.v2".to_owned(),
        message_id: "1793184000001".to_owned(),
        parent_id: None,
        sender: "Camille Durand".to_owned(),
        sender_id: Some("fx-priya".to_owned()),
        to: "Release train".to_owned(),
        preview: "The release notes are ready for review".to_owned(),
        time: Some("2026-10-28T09:00:00.000Z".to_owned()),
    }];
    s.ui.palette.ix = 2;
}

/// New chat (Ctrl+N): the palette on people.
pub fn new_chat(s: &mut Teams) {
    *s = base();
    s.open_new_chat();
}

/// A new group with two picked.
pub fn new_group(s: &mut Teams) {
    *s = base();
    s.open_palette(SearchMode::NewGroup);
    s.ui.palette.group_draft = vec![person("fx-sam", "Felix Calder", "sam@example.com"), person("fx-lena", "Clara Whitmore", "lena@example.com")];
}

/// Naming the design review.
pub fn rename(s: &mut Teams) {
    *s = base();
    s.begin_rename(DESIGN_REVIEW, true);
}

/// Adding Vivian to the design review, a week of history chosen.
pub fn add_member(s: &mut Teams) {
    *s = base();
    s.open_add_member_dialog(DESIGN_REVIEW.to_owned(), person("fx-ruth", "Vivian Rhodes", "vivian.rhodes@example.com"));
    if let Some(d) = s.ui.layers.add_member_dialog.as_mut() {
        d.history = crate::menus::HistoryShare::Days(7);
    }
}

/// A new section for the design review.
pub fn new_section(s: &mut Teams) {
    *s = base();
    s.open_new_section_dialog(DESIGN_REVIEW);
}

/// A held write's notice, as a menu's Mute shows it offline.
pub fn notice(s: &mut Teams) {
    *s = base();
    s.toggle_chat_mute(DESIGN_REVIEW);
}

/// The composer's menu from a right-click on its box, a word of its draft
/// selected.
pub fn field_menu(s: &mut Teams) {
    *s = base();
    let edit = &mut s.composer_mut(Pane::Main).edit;
    edit.replace_text("See you at the review");
    edit.set_selection(15, 21);
    let (field, clipboard) = (crate::menus::field::Field::Composer(Pane::Main), crate::menus::field::Clipboard::Holds);
    s.ui.menus.field_menu = Some(crate::menus::field::FieldMenu { field, at: (560.0, 600.0), clipboard });
}

/// A notice over a call of four, above its controls.
pub fn call_notice(s: &mut Teams) {
    crate::call::scenes::call_4(s);
    s.notify("Saved /fx/Downloads/plan.txt");
}

fn person(id: &str, name: &str, email: &str) -> Person {
    Person { object_id: id.to_owned(), display_name: name.to_owned(), email: Some(email.to_owned()) }
}

pub(crate) fn lena_card() -> PeopleCard {
    PeopleCard {
        name: "Clara Whitmore".to_owned(),
        title: "Senior Product Designer".to_owned(),
        department: "Design Systems".to_owned(),
        office: "Building 4, Floor 2".to_owned(),
        email: "clara.whitmore@example.com".to_owned(),
        phone: "+1 555 0100".to_owned(),

        manager_name: "Vivian Rhodes".to_owned(),
        work_start: "09:00:00.0000000".to_owned(),
        work_end: "17:30:00.0000000".to_owned(),
        ..PeopleCard::default()
    }
}

fn org_person(id: &str, name: &str, title: &str, reports: usize) -> OrgPerson {
    OrgPerson { id: id.to_owned(), name: name.to_owned(), title: title.to_owned(), department: "Product".to_owned(), reports, ..OrgPerson::default() }
}

fn lena_org() -> OrgChart {
    OrgChart {
        chain: vec![
            org_person("fx-ada", "Celeste Monroe", "Chief Product Officer", 6),
            org_person("fx-kenji", "Eloise Hart", "VP, Design", 4),
            org_person("fx-ruth", "Vivian Rhodes", "Design Director", 5),
        ],
        person: OrgPerson { location: "Building 4".to_owned(), ..org_person("fx-lena", "Clara Whitmore", "Senior Product Designer", 1) },
        directs: vec![org_person("fx-theo", "August Grant", "Product Designer", 0)],
        works_with: vec![
            OrgPerson { location: "Building 7".to_owned(), ..org_person("fx-sam", "Felix Calder", "Engineer", 0) },
            org_person("fx-mira", "Sloane Avery", "Engineer", 0),
            org_person("fx-tomas", "Tobias Lindgren", "Researcher", 0),
            org_person("fx-priya", "Camille Durand", "Product Manager", 0),
            org_person("fx-jonah", "Rhys Whitfield", "Writer", 0),
        ],
    }
}
