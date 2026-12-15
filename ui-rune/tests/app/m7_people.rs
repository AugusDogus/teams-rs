//! People over the synthetic fixtures, offline: a group's members from
//! its member count, my presence's menu from the footer, a person's card
//! from their avatar and the organization view from it, and the dialogs
//! they open. Every write is held with its notice.

use rune::{Key, Mods, Runtime};
use teams_core::api::{OrgChart, OrgPerson, PeopleCard};
use teams_rune::testing::{self, element, fixture_me, fixtures, press, settle, tap, tap_label};
use teams_rune::{Held, HistoryShare, Layer, OrgTab, Pane, PresenceDuration, PresenceSub, SearchMode, Teams};

const DESIGN_REVIEW: &str = "19:fx-design-review@thread.v2";
/// Clara's last message in the design review.
const LENA_LAST: &str = "1793185380031";

fn shown() -> Runtime<Teams> {
    let mut s = fixtures();
    s.m.write().me = fixture_me();
    for (id, name) in [("fx-lena", "Clara Whitmore"), ("fx-sam", "Felix Calder"), ("fx-mira", "Sloane Avery")] {
        s.m.write().sidebar.names.insert(id.to_owned(), name.to_owned());
    }
    s.m.write().people.presence.insert("fx-sam".to_owned(), "Busy".to_owned());
    s.open(Pane::Main, DESIGN_REVIEW, None);
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    rt
}

fn notice(rt: &Runtime<Teams>) -> String {
    element(rt, "notice-text").text.unwrap_or_default()
}

fn hover(rt: &mut Runtime<Teams>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no element keyed {key}"));
    rt.pointer_move(x, y);
    settle(rt);
}

/// A tap on the element keyed `key` once it is scrolled into view.
fn tap_shown(rt: &mut Runtime<Teams>, key: &str) {
    let k = key.to_owned();
    rt.update(move |_, tx| tx.scroll_into_view(k.clone()));
    settle(rt);
    tap(rt, key);
    settle(rt);
}

fn texts_in(rt: &Runtime<Teams>, key: &str) -> Vec<String> {
    let at = element(rt, key).path;
    rt.elements().into_iter().filter(|e| e.path.starts_with(&format!("{at}/"))).filter_map(|e| e.text).collect()
}

/// The kit field keyed `key` has the keyboard: its own input inside it.
fn field_focused(rt: &Runtime<Teams>, key: &str) -> bool {
    let input = format!("{key}/value/input");
    rt.elements().iter().any(|e| e.path.ends_with(&input) && e.focused)
}

/// The members menu, as the header reaches it: the count opens the list
/// beside the messages (the window has room for it), whose own button
/// opens the menu, as the GPUI app's does.
fn members_menu(rt: &mut Runtime<Teams>) {
    if rt.find("members-panel-menu").is_none() {
        tap(rt, "members-count");
        settle(rt);
    }
    tap(rt, "members-panel-menu");
}

#[test]
fn the_members_menu_opens_below_the_button_in_the_panel() {
    let mut rt = shown();
    members_menu(&mut rt);
    settle(&mut rt);
    let [x, y, w, h] = element(&rt, "members-panel-menu").rect;
    let [left, top, width, _] = element(&rt, "members-menu").rect;
    assert!((top - (y + h)).abs() <= 6.0 && (left + width - (x + w)).abs() <= 1.0,
        "menu at {left} {top} width {width} should hang from {x} {y} {w} {h}");
}

#[test]
fn the_members_panel_has_its_own_scrollbar() {
    let mut rt = shown();
    rt.update(|s, _| {
        let sidebar = &mut s.m.write().sidebar;
        let group = sidebar.recent.iter_mut().chain(sidebar.folders.iter_mut().flat_map(|f| f.chats.iter_mut()))
            .find(|c| c.id == DESIGN_REVIEW).expect("the group");
        group.member_ids.extend((0..60).map(|i| format!("fx-member-{i}")));
    });
    tap(&mut rt, "members-count");
    settle(&mut rt);
    let track = rt.elements().into_iter().find(|e| e.path.ends_with("/members-panel-list-scroll-area/scroll-bar"))
        .expect("the members panel's track");
    let [x, y, w, h] = track.rect;
    assert!(h > 0.0);
    let initial = element(&rt, "person-anchor-panel-fx-me").rect[1];
    rt.pointer_move(x + w / 2.0, y + h * 0.8);
    rt.pointer_down(x + w / 2.0, y + h * 0.8);
    rt.pointer_up(x + w / 2.0, y + h * 0.8);
    settle(&mut rt);
    assert!(element(&rt, "person-anchor-panel-fx-me").rect[1] < initial - 500.0);
}

#[test]
fn the_member_count_lists_the_group_and_its_changes_are_held() {
    let mut rt = shown();
    members_menu(&mut rt);
    settle(&mut rt);
    let menu = rt.state.ui.layers.members_menu.clone().expect("the members");
    assert_eq!(menu.conv, DESIGN_REVIEW);
    let members: Vec<String> = testing::keys(&rt, "member-fx").into_iter().collect();
    assert_eq!(members, ["member-fx-me", "member-fx-lena", "member-fx-sam", "member-fx-mira"], "me first, then by name");
    let names = texts_in(&rt, "members-list");
    for name in ["Theo Hartley (you)", "Clara Whitmore", "Sloane Avery", "Felix Calder"] {
        assert!(names.contains(&name.to_owned()), "{name} in {names:?}");
    }
    assert!(rt.find("members-menu").is_some() && texts_in(&rt, "members-menu").contains(&"4 members".to_owned()));
    for row in ["members-add", "members-rename", "members-leave"] {
        assert!(rt.find(row).is_some(), "{row}");
    }
    // Asked for the members' presence as it opened.
    assert!(rt.state.m.read().people.visible.iter().any(|id| id == "fx-lena"));

    // Hovering a member shows the way to take them out; it is a write.
    assert!(rt.find("member-remove-fx-sam").is_none());
    hover(&mut rt, "member-fx-sam");
    tap(&mut rt, "member-remove-fx-sam");
    settle(&mut rt);
    assert!(rt.state.ui.layers.members_menu.is_none());
    assert_eq!(notice(&rt), Held::Offline.notice("Removing someone from a chat"));

    // Leave asks twice.
    members_menu(&mut rt);
    tap(&mut rt, "members-leave");
    settle(&mut rt);
    assert_eq!(texts_in(&rt, "members-leave"), ["Leave the chat? Click again"]);
    tap(&mut rt, "members-leave");
    settle(&mut rt);
    assert_eq!(notice(&rt), Held::Offline.notice("Leaving a chat"));

    // Add people: the palette on people for this group.
    members_menu(&mut rt);
    tap(&mut rt, "members-add");
    settle(&mut rt);
    assert_eq!(rt.state.ui.palette.mode, SearchMode::AddMember(DESIGN_REVIEW.to_owned()));
    assert!(rt.state.ui.layers.members_menu.is_none());
}

#[test]
fn naming_a_group_and_adding_someone_are_dialogs_whose_last_step_is_held() {
    let mut rt = shown();
    members_menu(&mut rt);
    tap(&mut rt, "members-rename");
    settle(&mut rt);
    assert!(rt.state.ui.layers.rename_dialog.is_some() && rt.state.ui.layers.members_menu.is_none());
    assert_eq!(rt.state.ui.menus.rename.text, "Design review", "the group's name to start from");
    assert!(field_focused(&rt, "rename-field"));
    press(&mut rt, Key::Text(" 2".to_owned()), Mods::default());
    press(&mut rt, Key::Enter, Mods::default());
    settle(&mut rt);
    assert!(rt.state.ui.layers.rename_dialog.is_none());
    assert_eq!(notice(&rt), Held::Offline.notice("Naming a group"));

    let ruth = teams_core::api::models::Person { object_id: "fx-ruth".into(), display_name: "Vivian Rhodes".into(), email: None };
    rt.update(move |s, _| s.open_add_member_dialog(DESIGN_REVIEW.to_owned(), ruth.clone()));
    settle(&mut rt);
    assert_eq!(element(&rt, "add-member-dialog").label.as_deref(), Some("Add Vivian Rhodes to the chat"));
    tap(&mut rt, "hist-count/value/input");
    assert_eq!(rt.state.ui.layers.add_member_dialog.as_ref().map(|d| d.history), Some(HistoryShare::None));
    tap(&mut rt, "hist-count/stepper/increment");
    settle(&mut rt);
    assert_eq!(rt.state.ui.layers.add_member_dialog.as_ref().map(|d| d.history), Some(HistoryShare::Days(8)));
    tap_label(&mut rt, "radio", "Include all chat history");
    press(&mut rt, Key::Tab, Mods::default());
    assert_eq!(rt.state.ui.layers.add_member_dialog.as_ref().map(|d| d.history), Some(HistoryShare::All));
    press(&mut rt, Key::Text("14".to_owned()), Mods::default());
    assert_eq!(rt.state.ui.layers.add_member_dialog.as_ref().map(|d| d.history), Some(HistoryShare::Days(14)));
    let select_all = Mods { cmd: true, ctrl: !cfg!(target_os = "macos"), logo: cfg!(target_os = "macos"), ..Mods::default() };
    press(&mut rt, Key::Command('a'), select_all);
    press(&mut rt, Key::Text("400".to_owned()), Mods::default());
    press(&mut rt, Key::Enter, Mods::default());
    settle(&mut rt);
    assert_eq!(rt.state.ui.layers.add_member_dialog.as_ref().map(|d| d.history), Some(HistoryShare::Days(365)));
    tap_label(&mut rt, "radio", "Don't include chat history");
    tap_label(&mut rt, "radio", "Include recent history");
    assert_eq!(rt.state.ui.layers.add_member_dialog.as_ref().map(|d| d.history), Some(HistoryShare::Days(7)));
    tap_label(&mut rt, "radio", "Include all chat history");
    assert_eq!(rt.state.ui.layers.add_member_dialog.as_ref().map(|d| d.history), Some(HistoryShare::All));
    tap(&mut rt, "add-member-add");
    settle(&mut rt);
    assert!(rt.state.ui.layers.add_member_dialog.is_none());
    assert_eq!(notice(&rt), Held::Offline.notice("Adding someone to a chat"));
}

#[test]
fn my_avatar_opens_my_presence_and_each_choice_is_held() {
    let mut rt = shown();
    tap(&mut rt, "me-avatar");
    settle(&mut rt);
    assert!(rt.state.ui.layers.presence_menu.is_some());
    for row in ["presence-status", "presence-note", "presence-location", "presence-sign-out"] {
        assert!(rt.find(row).is_some(), "{row}");
    }
    // Over the footer, the avatar under it.
    let (panel, avatar) = (element(&rt, "presence-menu").rect, element(&rt, "me-avatar").rect);
    assert!(panel[1] + panel[3] <= avatar[1], "above the avatar: {panel:?} {avatar:?}");
    hover(&mut rt, "presence-status");
    assert_eq!(rt.state.ui.layers.presence_menu.as_ref().and_then(|m| m.sub), Some(PresenceSub::Status));
    tap(&mut rt, "presence-choice-Busy");
    settle(&mut rt);
    assert!(rt.state.ui.layers.presence_menu.is_none());
    assert_eq!(notice(&rt), Held::Offline.notice("Setting your status"));

    // Duration: the dialog, its Done held.
    tap(&mut rt, "me-avatar");
    hover(&mut rt, "presence-status");
    tap(&mut rt, "presence-duration");
    settle(&mut rt);
    let draft = rt.state.ui.layers.duration_dialog.expect("the duration dialog");
    assert_eq!(draft.availability, "Busy", "the current status, else Busy");
    for (key, label) in teams_rune::menus::AVAILABILITIES {
        let [x, y, w, h] = testing::find_label(&rt, "radio", label).unwrap().rect;
        let dot = format!("duration-dot-{key}");
        let (cx, cy) = rt.find(&dot).unwrap_or_else(|| panic!("missing dot for {label}"));
        assert!(cx > x && cx < x + w && (cy - (y + h * 0.5)).abs() < 1.0, "{label}");
        tap(&mut rt, &dot);
        assert_eq!(rt.state.ui.layers.duration_dialog.map(|d| d.availability), Some(key));
    }
    press(&mut rt, Key::Down, Mods::default());
    assert_eq!(rt.state.ui.layers.duration_dialog.map(|d| d.availability), Some("Available"));
    tap_label(&mut rt, "radio", "Do not disturb");
    tap_label(&mut rt, "radio", "Today");
    press(&mut rt, Key::Down, Mods::default());
    assert_eq!(rt.state.ui.layers.duration_dialog.map(|d| d.reset_after), Some(PresenceDuration::ThisWeek));
    assert_eq!(rt.state.ui.layers.duration_dialog.map(|d| d.availability), Some("DoNotDisturb"));
    tap(&mut rt, "duration-done");
    settle(&mut rt);
    assert!(rt.state.ui.layers.duration_dialog.is_none());

    // The status message is typed in the menu; Return saves (held).
    tap(&mut rt, "me-avatar");
    tap(&mut rt, "presence-note");
    settle(&mut rt);
    assert!(field_focused(&rt, "presence-note-field"));
    press(&mut rt, Key::Text("Lunch".to_owned()), Mods::default());
    press(&mut rt, Key::Enter, Mods::default());
    settle(&mut rt);
    assert_eq!(notice(&rt), Held::Offline.notice("Setting your status message"));
    assert_eq!(rt.state.ui.layers.presence_menu.as_ref().map(|m| m.editing), Some(false));
    // Escape in the field closes the menu, as the GPUI app's does.
    tap(&mut rt, "presence-note");
    press(&mut rt, Key::Escape, Mods::default());
    settle(&mut rt);
    assert!(rt.state.ui.layers.presence_menu.is_none());

    // Signing out is never this copy's to do here.
    tap(&mut rt, "me-avatar");
    tap(&mut rt, "presence-sign-out");
    settle(&mut rt);
    assert_eq!(notice(&rt), Held::Offline.notice("Signing out"));
}

fn lena_card() -> PeopleCard {
    PeopleCard {
        name: "Clara Whitmore".into(),
        title: "Senior Product Designer".into(),
        department: "Design Systems".into(),
        email: "lena@example.com".into(),
        phone: "+1 555 0100".into(),
        manager_name: "Vivian Rhodes".into(),
        work_start: "09:00:00.0000000".into(),
        work_end: "17:30:00.0000000".into(),
        ..PeopleCard::default()
    }
}

fn person(id: &str, name: &str) -> OrgPerson {
    OrgPerson { id: id.into(), name: name.into(), title: "Designer".into(), ..OrgPerson::default() }
}

/// Frames for `seconds` of the runtime's clock.
fn wait(rt: &mut Runtime<Teams>, seconds: f64) {
    for _ in 0..(seconds * 60.0).round() as usize {
        rt.frame(1.0 / 60.0);
    }
}

#[test]
fn the_pointer_resting_on_an_avatar_opens_its_card_and_leaving_both_closes_it() {
    let mut rt = shown();
    let avatar = format!("pa-{LENA_LAST}");
    // A press opens nothing; a pass shorter than the rest opens nothing.
    tap(&mut rt, &avatar);
    rt.pointer_move(5.0, 5.0);
    wait(&mut rt, 0.1);
    assert!(rt.state.ui.layers.profile_card.is_none());
    let (x, y) = rt.find(&avatar).unwrap_or_else(|| panic!("no avatar"));
    rt.pointer_move(x, y);
    wait(&mut rt, 0.3);
    assert!(rt.state.ui.layers.profile_card.is_none(), "not before 550 ms");
    wait(&mut rt, 0.4);
    assert!(rt.state.ui.layers.profile_card.is_some(), "after resting");
    // Onto the card it stays, past the grace.
    let (cx, cy) = rt.find("profile-name").unwrap_or_else(|| panic!("no card"));
    rt.pointer_move(cx, cy);
    wait(&mut rt, 0.6);
    assert!(rt.state.ui.layers.profile_card.is_some(), "on the card it stays");
    // Off both, it goes once the grace is over.
    rt.pointer_move(5.0, 5.0);
    wait(&mut rt, 0.1);
    assert!(rt.state.ui.layers.profile_card.is_some(), "within the grace");
    wait(&mut rt, 0.3);
    assert!(rt.state.ui.layers.profile_card.is_none(), "gone");
}

#[test]
fn an_avatar_opens_its_persons_card_and_the_card_the_org_view() {
    let mut rt = shown();
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    let (x, y) = rt.find(&format!("pa-{LENA_LAST}")).unwrap_or_else(|| panic!("no avatar"));
    rt.pointer_move(x, y);
    wait(&mut rt, 0.7);
    settle(&mut rt);
    let card = rt.state.ui.layers.profile_card.clone().expect("Clara's card");
    assert_eq!((card.user_id.as_str(), card.name.as_str()), ("fx-lena", "Clara Whitmore"));
    rt.update(|s, _| { s.m.write().cards.loading.insert("fx-lena".into()); });
    settle(&mut rt);
    assert!(rt.find("profile-skeleton").is_some());
    rt.update(|s, _| assert!(s.on_people_card("fx-lena", Err(anyhow::anyhow!("private directory response")))));
    settle(&mut rt);
    assert!(!texts_in(&rt, "profile-card").join(" ").contains("private directory response"));
    tap(&mut rt, "profile-retry");
    assert!(!rt.state.m.read().cards.loading.contains("fx-lena"));
    let (panel, avatar) = (element(&rt, "profile-card").rect, element(&rt, &format!("pa-{LENA_LAST}")).rect);
    assert!(panel[1] >= avatar[1] + avatar[3] || panel[1] + panel[3] <= avatar[1], "beside the avatar, not over it: {panel:?} {avatar:?}");

    rt.update(|s, _| {
        s.on_people_card("fx-lena", Ok(lena_card()));
    });
    settle(&mut rt);
    assert!(rt.find("profile-skeleton").is_none() && rt.find("profile-contact").is_some());
    assert_eq!(element(&rt, "profile-title").text.as_deref(), Some("Senior Product Designer"));
    let contact = texts_in(&rt, "profile-contact");
    for line in ["Contact", "lena@example.com", "+1 555 0100", "Reports to", "Vivian Rhodes"] {
        assert!(contact.contains(&line.to_owned()), "{line} in {contact:?}");
    }
    assert!(texts_in(&rt, "profile-facts").windows(2).any(|pair| pair == ["Work hours", "9:00 AM - 5:30 PM"]));
    assert!(rt.elements().iter().any(|e| e.role == "description-list" && e.label.as_deref() == Some("Contact")));
    tap(&mut rt, "profile-copy-phone");
    assert_eq!(clipboard.text().as_deref().map(String::as_str), Some("+1 555 0100"));
    tap(&mut rt, "profile-copy-email");
    assert_eq!(clipboard.text().as_deref().map(String::as_str), Some("lena@example.com"));
    assert!(rt.state.m.read().cards.copied.is_some(), "a tick for a moment");
    for _ in 0..120 {
        rt.frame(1.0 / 60.0);
    }
    assert!(rt.state.m.read().cards.copied.is_none(), "{:?} at {}", rt.state.m.read().cards.copied, rt.state.ui.clock.now());

    // Org: the view on her, over the window; her card goes. Offline the
    // chart never comes, and the view says so (no spinner turning).
    tap(&mut rt, "profile-org");
    settle(&mut rt);
    assert!(rt.state.ui.layers.profile_card.is_none());
    assert_eq!(rt.state.ui.layers.top(), Some(Layer::OrgModal));
    rt.update(|s, _| assert!(s.on_org_chart("fx-lena", Err(anyhow::anyhow!("private directory response")))));
    settle(&mut rt);
    let failure = texts_in(&rt, "org-modal-body").join(" ");
    assert!(failure.contains("The org chart didn't load.") && !failure.contains("private directory response"));
    tap_shown(&mut rt, "org-retry");
    assert!(rt.find("org-spinner").is_none());
    let chart = OrgChart {
        chain: vec![person("fx-ada", "Celeste Monroe"), person("fx-kenji", "Eloise Hart"), person("fx-ruth", "Vivian Rhodes")],
        person: person("fx-lena", "Clara Whitmore"),
        directs: vec![person("fx-theo", "August Grant")],
        works_with: (0..6).map(|i| person(&format!("fx-w{i}"), &format!("Worker {i}"))).collect(),
    };
    rt.update(move |s, _| {
        s.m.write().cards.orgs.insert("fx-lena".into(), chart);
    });
    settle(&mut rt);
    // The nearest two managers, the rest folded; her; her report.
    assert!(rt.find("org-chain-more").is_some() && rt.find("org-card-fx-ada").is_none());
    for card in ["org-card-fx-kenji", "org-card-fx-ruth", "org-card-fx-lena", "org-card-fx-theo", "org-works-fx-w0", "org-works-fx-w3"] {
        assert!(rt.find(card).is_some(), "{card}");
    }
    assert!(rt.find("org-works-fx-w4").is_none(), "four a page");
    tap_shown(&mut rt, "org-works-next");
    settle(&mut rt);
    assert!(rt.find("org-works-fx-w4").is_some());
    tap_shown(&mut rt, "org-chain-more");
    settle(&mut rt);
    assert!(rt.find("org-card-fx-ada").is_some());
    // A press on a manager moves the view to them; back and home return.
    tap_shown(&mut rt, "org-card-fx-ruth");
    settle(&mut rt);
    assert_eq!(rt.state.ui.layers.org_modal.as_ref().map(|m| m.person.0.as_str()), Some("fx-ruth"));
    tap_shown(&mut rt, "org-nav-back");
    assert_eq!(rt.state.ui.layers.org_modal.as_ref().map(|m| m.person.0.as_str()), Some("fx-lena"));
    tap_shown(&mut rt, "org-nav-forward");
    assert_eq!(rt.state.ui.layers.org_modal.as_ref().map(|m| m.person.0.as_str()), Some("fx-ruth"));
    tap_shown(&mut rt, "org-nav-home");
    assert_eq!(rt.state.ui.layers.org_modal.as_ref().map(|m| m.person.0.as_str()), Some("fx-lena"));
    // The kit's segments, keyed by place (gap G1).
    tap_shown(&mut rt, "org-tabs-0");
    settle(&mut rt);
    assert_eq!(rt.state.ui.layers.org_modal.as_ref().map(|m| m.tab), Some(OrgTab::Overview));
    assert!(rt.find("profile-contact").is_some(), "the card's facts at full width");

    // Chat: her 1:1, here, titled by her name.
    tap_shown(&mut rt, "org-modal-chat");
    settle(&mut rt);
    assert_eq!(rt.state.ui.layers.top(), None);
    assert_eq!(rt.state.open_id(Pane::Main).as_deref(), Some("19:fx-lena_fx-me@unq.gbl.spaces"));
    assert_eq!(rt.state.m.read().panes[0].conv.as_ref().map(|c| c.title.as_str()), Some("Clara Whitmore"));
}

#[test]
fn org_rows_and_coworker_tiles_open_from_the_keyboard() {
    for (key, id) in [("org-card-fx-ruth", "fx-ruth"), ("org-works-fx-sam", "fx-sam")] {
        let mut s = fixtures();
        let (_, org) = testing::scenes().iter().find(|(name, _)| *name == "org").unwrap();
        org(&mut s);
        let mut rt = testing::runtime_sized(s, (720.0, 480.0));
        settle(&mut rt);
        assert_eq!(element(&rt, key).role, "button");
        let [x, _, w, _] = element(&rt, "org-modal-body").rect;
        let next = element(&rt, "org-works-next").rect;
        assert!(next[0] + next[2] <= x + w, "the pager fits at the minimum width");
        assert_eq!(element(&rt, "org-works-fx-sam").rect[3], element(&rt, "org-works-fx-mira").rect[3]);
        rt.update(|_, tx| tx.focus(key, true));
        settle(&mut rt);
        assert!(element(&rt, key).focused);
        press(&mut rt, Key::Enter, Mods::default());
        assert_eq!(rt.state.ui.layers.org_modal.as_ref().map(|m| m.person.0.as_str()), Some(id));
    }
}
