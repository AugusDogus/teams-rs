//! The search palette and the window's shortcuts, over the synthetic
//! fixtures, offline: Ctrl+K and Ctrl+N open it, typing narrows it, Up and
//! Down move the highlight and Return runs it, Backspace steps a submenu
//! back, Escape closes it; a search's late answer is dropped. Ctrl+1, 2
//! and 4 show their views.

use rune::{Key, Mods, Runtime};
use teams_core::api::models::{MessageHit, Person, Profile};
use teams_model::AppView;
use teams_rune::testing::{self, fixture_me, fixtures, press, settle};
use teams_rune::{Escape, Held, Pane, SearchMode, Teams};

const DESIGN_REVIEW: &str = "19:fx-design-review@thread.v2";

fn shown() -> Runtime<Teams> {
    let mut s = fixtures();
    s.m.write().me = fixture_me();
    s.open(Pane::Main, DESIGN_REVIEW, None);
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    rt
}

fn ctrl(rt: &mut Runtime<Teams>, c: char) {
    press(rt, Key::Command(c), super::PRIMARY);
    settle(rt);
}

fn key(rt: &mut Runtime<Teams>, key: Key) {
    press(rt, key, Mods::default());
    settle(rt);
}

fn typed(rt: &mut Runtime<Teams>, text: &str) {
    key(rt, Key::Text(text.to_owned()));
}

/// The palette's rows' keys, in order.
fn rows(rt: &Runtime<Teams>) -> Vec<String> {
    rt.state.palette_groups().into_iter().flat_map(|g| g.items).map(|i| i.key).collect()
}

fn labels(rt: &Runtime<Teams>) -> Vec<&'static str> {
    rt.state.palette_groups().into_iter().filter(|g| !g.items.is_empty()).map(|g| g.label).collect()
}

/// The highlighted row is the one drawn lit.
fn lit(rt: &Runtime<Teams>) -> String {
    let key = rows(rt)[rt.state.ui.palette.ix].clone();
    let row = testing::element(rt, &key);
    assert!(row.fill.a > 0.0, "{key} is lit");
    key
}

#[test]
fn ctrl_k_opens_the_palette_on_actions_and_recent_chats() {
    let mut rt = shown();
    ctrl(&mut rt, 'k');
    assert!(rt.state.search_open() && rt.find("palette").is_some());
    assert_eq!(rt.state.ui.palette.mode, SearchMode::All);
    assert_eq!(testing::element(&rt, "palette-field").role, "combobox");
    // The kit field's own input, inside the box keyed `palette-field`.
    assert!(rt.elements().iter().any(|e| e.path.ends_with("palette-field/value/input") && e.focused), "typing goes to its field");
    assert_eq!(labels(&rt), ["Actions", "Recent chats"]);
    let keys = rows(&rt);
    assert_eq!(&keys[..8], ["pal-act-new", "pal-act-new-group", "pal-act-calendar", "pal-act-activity", "pal-act-meeting", "pal-act-status", "pal-act-theme", "pal-act-settings"]);
    assert_eq!(keys.len(), 8 + 12, "twelve recent chats");
    assert_eq!(lit(&rt), "pal-act-new");
    // Its shortcuts beside the actions.
    let new_chat = rt.state.palette_groups().remove(0).items.remove(0);
    assert_eq!(new_chat.trailing.as_deref(), Some(super::shortcut("Ctrl+N", "⌘N")));
    // What is under it takes no input.
    assert!(testing::element(&rt, &format!("c-{DESIGN_REVIEW}")).inert);
}

#[test]
fn typing_narrows_it_and_the_keys_move_the_highlight_and_open_it() {
    let mut rt = shown();
    ctrl(&mut rt, 'k');
    typed(&mut rt, "re");
    assert_eq!(rt.state.ui.palette.field.text, "re");
    assert_eq!(labels(&rt), ["Chats"], "no action has it; chats by title, eight at most");
    let keys = rows(&rt);
    assert!(keys.len() <= 8 && keys.contains(&format!("sr-c-{DESIGN_REVIEW}")) && keys.contains(&"sr-c-19:fx-release-train@thread.v2".to_owned()), "{keys:?}");
    assert_eq!(rt.state.ui.palette.ix, 0);
    key(&mut rt, Key::Down);
    key(&mut rt, Key::Down);
    assert_eq!(rt.state.ui.palette.ix, 2);
    assert_eq!(lit(&rt), keys[2]);
    key(&mut rt, Key::Up);
    assert_eq!(lit(&rt), keys[1]);
    // Down stops at the last row, Up at the first.
    for _ in 0..20 {
        key(&mut rt, Key::Down);
    }
    assert_eq!(rt.state.ui.palette.ix, keys.len() - 1);
    for _ in 0..20 {
        key(&mut rt, Key::Up);
    }
    assert_eq!(rt.state.ui.palette.ix, 0);
    key(&mut rt, Key::Down);
    let chosen = keys[1].trim_start_matches("sr-c-").to_owned();
    key(&mut rt, Key::Enter);
    assert!(!rt.state.search_open() && rt.find("palette").is_none(), "Return runs it and closes the palette");
    assert_eq!(rt.state.open_id(Pane::Main).as_deref(), Some(chosen.as_str()));
    assert_eq!(rt.state.ui.palette.field.text, "", "closed, it starts empty next time");
}

#[test]
fn a_group_never_written_to_is_not_one_you_share() {
    let mut s = fixtures();
    let people = ["fx-lena", "fx-sam"].map(|id| Person { object_id: id.into(), display_name: id.into(), email: None });
    let mut group = s.m.read().sidebar.find(DESIGN_REVIEW).cloned().expect("a group");
    group.titled = false;
    group.member_ids = people.iter().map(|p| p.object_id.clone()).collect();
    group.id = "draft:fx-lena,fx-sam".into();
    s.m.write().sidebar.recent.insert(0, group.clone());
    assert_eq!(s.existing_group_of(&people), None);
    group.id = "19:fx-pair@thread.v2".into();
    s.m.write().sidebar.recent.insert(0, group);
    assert!(s.existing_group_of(&people).is_some());
}

#[test]
fn a_leading_angle_keeps_to_actions_and_a_press_runs_a_row() {
    let mut rt = shown();
    ctrl(&mut rt, 'k');
    typed(&mut rt, ">cal");
    assert_eq!(labels(&rt), ["Actions"]);
    assert_eq!(rows(&rt), ["pal-act-calendar"]);
    testing::tap(&mut rt, "pal-act-calendar");
    settle(&mut rt);
    assert!(!rt.state.search_open());
    assert!(rt.state.ui.shell.view == AppView::Calendar);
}

#[test]
fn command_search_matches_abbreviations_and_the_current_shortcut() {
    for (query, first) in [(">clndr", "pal-act-calendar"), (super::shortcut(">Ctrl+N", ">⌘N"), "pal-act-new")] {
        let mut rt = shown();
        ctrl(&mut rt, 'k');
        typed(&mut rt, query);
        assert_eq!(labels(&rt), ["Actions"]);
        assert_eq!(lit(&rt), first);
    }
}

#[test]
fn submenus_narrow_it_and_backspace_steps_back() {
    let mut rt = shown();
    ctrl(&mut rt, 'k');
    // "Set status…" is the sixth action.
    for _ in 0..5 {
        key(&mut rt, Key::Down);
    }
    key(&mut rt, Key::Enter);
    assert_eq!(rt.state.ui.palette.mode, SearchMode::Status);
    assert!(rt.find("palette-crumb").is_some());
    assert_eq!(rows(&rt), ["sr-s-Available", "sr-s-Busy", "sr-s-DoNotDisturb", "sr-s-BeRightBack", "sr-s-Away", "sr-s-Offline"]);
    key(&mut rt, Key::Backspace);
    assert_eq!(rt.state.ui.palette.mode, SearchMode::All, "Backspace in the empty field: back to the root");
    // A status is a write: held, with its notice.
    for _ in 0..5 {
        key(&mut rt, Key::Down);
    }
    key(&mut rt, Key::Enter);
    key(&mut rt, Key::Down);
    key(&mut rt, Key::Enter);
    assert!(!rt.state.search_open());
    assert_eq!(testing::element(&rt, "notice-text").text.unwrap_or_default(), Held::Offline.notice("Setting your status"));
}

#[test]
fn ctrl_n_finds_people_and_a_new_group_is_picked_into() {
    let mut rt = shown();
    ctrl(&mut rt, 'n');
    assert_eq!(rt.state.ui.palette.mode, SearchMode::People);
    assert_eq!(labels(&rt), ["Recent people"]);
    let people = rows(&rt);
    assert_eq!(people.len(), 12, "{people:?}");
    assert_eq!(people[0], "sr-p-fx-mira", "newest first, from the recent 1:1s");
    // Returning a person opens their 1:1 here.
    key(&mut rt, Key::Enter);
    assert_eq!(rt.state.open_id(Pane::Main).as_deref(), Some("19:fx-me_fx-mira@unq.gbl.spaces"));

    rt.update(|s, _| s.open_palette(SearchMode::NewGroup));
    settle(&mut rt);
    key(&mut rt, Key::Enter);
    key(&mut rt, Key::Enter);
    let picked: Vec<String> = rt.state.ui.palette.group_draft.iter().map(|p| p.object_id.clone()).collect();
    assert_eq!(picked, ["fx-mira", "fx-tomas"]);
    assert!(rt.find("group-pick-fx-mira").is_some(), "the picked show as chips");
    assert_eq!(labels(&rt), ["New group", "Recent people"]);
    assert_eq!(rows(&rt)[0], "new-group-create");
    assert!(!rows(&rt).contains(&"sr-p-fx-mira".to_owned()), "the picked are left out");
    key(&mut rt, Key::Backspace);
    assert_eq!(rt.state.ui.palette.group_draft.len(), 1, "Backspace in the empty field takes back the last one picked");
    assert_eq!(rt.state.ui.palette.mode, SearchMode::NewGroup);

    // Picked while the searches for the name typed are still on their way:
    // they are let go with it, and nothing turns on for good.
    rt.update(|s, _| s.ui.palette.in_flight = 2);
    key(&mut rt, Key::Enter);
    assert_eq!(rt.state.ui.palette.group_draft.len(), 2);
    assert_eq!(rt.state.ui.palette.in_flight, 0);
    settle(&mut rt);
    assert!(!rt.elements().iter().any(|e| e.loop_phase.is_some()), "no spinner turning");
}

#[test]
fn offline_new_chat_opens_the_federated_account_even_when_the_guest_has_the_same_address() {
    let mut rt = shown();
    let address = "rowan.vance@partner.example";
    ctrl(&mut rt, 'n');
    typed(&mut rt, address);
    rt.update(|s, _| {
        let guest = Person { object_id: "fx-guest".into(), display_name: "Rowan Vance (Guest)".into(), email: Some(address.into()) };
        let duplicate = Person { object_id: "fx-rowan".into(), ..guest.clone() };
        let own = Profile { name: "Rowan Vance".into(), email: Some(address.into()), organisation: Some("Partner Ltd".into()), ..Default::default() };
        assert!(s.on_people_answer(address, Ok((vec![guest, duplicate], vec![("fx-rowan".into(), own)]))));
    });
    settle(&mut rt);
    assert_eq!(rows(&rt), ["sr-p-fx-rowan", "sr-p-fx-guest"]);
    assert_eq!(lit(&rt), "sr-p-fx-rowan");
    key(&mut rt, Key::Enter);
    assert_eq!(rt.state.open_id(Pane::Main).as_deref(), Some("19:fx-me_fx-rowan@unq.gbl.spaces"));
    assert_eq!(testing::element(&rt, "chat-title").text.as_deref(), Some("Rowan Vance"));

    // A later search by name has no service answer. Only the partner's own account is known.
    ctrl(&mut rt, 'n');
    typed(&mut rt, "Vance Rowan");
    assert_eq!(rows(&rt), ["sr-p-fx-rowan"]);
    assert_eq!(rt.state.palette_groups()[0].items[0].subtitle.as_deref(), Some("rowan.vance@partner.example · Partner Ltd"));
}

#[test]
fn offline_new_chat_treats_a_missing_first_conversation_as_empty_and_keeps_the_draft() {
    const CHAT: &str = "19:fx-me_fx-new@unq.gbl.spaces";
    // The observer's runtime never runs. Supply the search and history answers by hand.
    let (s, _net) = testing::as_observer(fixtures());
    let mut rt = testing::runtime(s);
    ctrl(&mut rt, 'n');
    press(&mut rt, Key::Text("Rowan".into()), Mods::default());
    rt.update_if(|s, _| s.on_people_found("Rowan", Ok(vec![Person { object_id: "fx-new".into(), display_name: "Rowan Vance".into(), email: None }])));
    key(&mut rt, Key::Enter);
    assert_eq!(rt.state.open_id(Pane::Main).as_deref(), Some(CHAT));
    assert!(rt.state.m.read().sidebar.find(CHAT).is_none());
    typed(&mut rt, "Hello Rowan");
    let missing = || anyhow::anyhow!("messages request returned 404 Not Found: {}", serde_json::json!({"errorCode":404, "message":"LocationLookupFailed"}));
    rt.update_if(|s, _| s.on_page(Pane::Main, CHAT, false, Err(missing())));
    settle(&mut rt);
    assert_eq!(rt.state.notice_text(), None);
    assert!(rt.find("transcript").is_some() && rt.find("transcript-note").is_none());
    assert_eq!(rt.state.composer(Pane::Main).text(), "Hello Rowan");

    // A group outside the sidebar and a known 1:1 still report a load failure.
    for id in ["19:fx-new-group@thread.v2", "19:fx-me_fx-mira@unq.gbl.spaces"] {
        rt.update(|s, tx| s.select(Pane::Main, id, tx));
        rt.update_if(|s, _| s.on_page(Pane::Main, id, false, Err(missing())));
        let m = rt.state.m.read();
        let failed = m.panes[Pane::Main.ix()].conv.as_ref().and_then(|c| c.net.failed.as_deref());
        assert!(failed.is_some_and(|text| text.contains("LocationLookupFailed")), "{id}");
        assert!(rt.state.notice_text().is_some_and(|text| text.contains("LocationLookupFailed")));
    }
}

#[test]
fn removing_a_group_recipient_keeps_the_search_field_ready_to_type() {
    let mut rt = shown();
    rt.update(|s, _| s.open_palette(SearchMode::NewGroup));
    settle(&mut rt);
    key(&mut rt, Key::Enter);
    key(&mut rt, Key::Enter);
    testing::tap_label(&mut rt, "button", "Remove Sloane Avery");
    settle(&mut rt);
    assert!(rt.find("group-pick-fx-mira").is_none());
    assert!(rt.find("group-pick-fx-tomas").is_some());
    assert!(rt.state.ui.palette.field.focused);
    key(&mut rt, Key::Backspace);
    assert!(rt.state.ui.palette.group_draft.is_empty());
}

#[test]
fn people_and_messages_found_join_the_list_and_a_late_answer_is_dropped() {
    let mut rt = shown();
    ctrl(&mut rt, 'k');
    typed(&mut rt, "release");
    assert_eq!(rt.state.ui.palette.in_flight, 0, "offline, nothing is asked");
    let ruth = Person { object_id: "fx-ruth".into(), display_name: "Vivian Rhodes".into(), email: Some("ruth@example.com".into()) };
    let hit = MessageHit {
        conversation_id: "19:fx-release-train@thread.v2".into(),
        message_id: "1793184000001".into(),
        parent_id: None,
        sender: "Camille Durand".into(),
        sender_id: Some("fx-priya".into()),
        to: "Release train".into(),
        preview: "The <b>release</b> notes".into(),
        time: None,
    };
    let (late, hit2) = (ruth.clone(), hit.clone());
    rt.update(move |s, _| {
        assert!(!s.on_people_found("rel", Ok(vec![late])), "an answer to an earlier query");
        assert!(s.on_people_found("release", Ok(vec![ruth])));
        assert!(s.on_messages_found("release", Ok(vec![hit2])));
    });
    settle(&mut rt);
    assert_eq!(labels(&rt), ["Chats", "People", "Messages"]);
    let found = rt.state.palette_groups().pop().map(|g| g.items).unwrap_or_default();
    assert_eq!(found[0].title, "Camille Durand");
    assert_eq!(found[0].title_rest.as_deref(), Some("in Release train"));
    assert_eq!(found[0].subtitle.as_deref(), Some("The release notes"));
    let option = testing::element(&rt, &found[0].key);
    assert_eq!(option.role, "option");
    assert!(!option.focusable);
    assert_eq!(option.label.as_deref(), Some("Camille Durand in Release train, The release notes"));
    assert!(rt.find("sr-p-fx-ruth").is_some() && rt.find("sr-m-19:fx-release-train@thread.v2-1793184000001").is_some());
    // The found message opens its chat.
    testing::tap(&mut rt, "sr-m-19:fx-release-train@thread.v2-1793184000001");
    settle(&mut rt);
    assert_eq!(rt.state.open_id(Pane::Main).as_deref(), Some("19:fx-release-train@thread.v2"));
}

#[test]
fn escape_closes_the_palette_after_the_layers_over_it() {
    let mut rt = shown();
    ctrl(&mut rt, 'k');
    typed(&mut rt, "de");
    rt.update(|s, _| s.open_link_menu("https://example.com", (400.0, 300.0)));
    settle(&mut rt);
    assert_eq!(rt.state.escape_target(), Some(Escape::Layer(teams_rune::Layer::LinkMenu)));
    key(&mut rt, Key::Escape);
    assert!(rt.state.search_open(), "the menu over it went first");
    assert_eq!(rt.state.escape_target(), Some(Escape::Search));
    key(&mut rt, Key::Escape);
    assert!(!rt.state.search_open() && rt.find("palette").is_none());
    // A press on its backdrop closes it too.
    ctrl(&mut rt, 'k');
    rt.pointer_move(60.0, 700.0);
    rt.pointer_down(60.0, 700.0);
    rt.pointer_up(60.0, 700.0);
    settle(&mut rt);
    assert!(!rt.state.search_open());
}

#[test]
fn the_shortcuts_show_their_views() {
    let mut rt = shown();
    ctrl(&mut rt, '4');
    assert!(rt.state.ui.shell.view == AppView::Calendar);
    ctrl(&mut rt, '1');
    assert!(rt.state.ui.shell.view == AppView::Activity);
    ctrl(&mut rt, '2');
    assert!(rt.state.ui.shell.view == AppView::Chat);
    ctrl(&mut rt, ',');
    assert!(rt.state.settings_open() && rt.state.ui.shell.view == AppView::Chat, "settings show over the view, changing none");
    // The page takes no shortcuts (as the GPUI app's); back from it, they work.
    ctrl(&mut rt, 'e');
    assert!(!rt.state.ui.shell.filter.focused);
    rt.update(|s, _| s.close_settings());
    ctrl(&mut rt, 'e');
    assert!(rt.state.ui.shell.filter.focused);
}

#[test]
fn the_palette_keeps_its_keys_and_last_result_in_a_short_window() {
    let mut rt = shown();
    ctrl(&mut rt, 'k');
    rt.set_viewport((720.0, 480.0), 1.25);
    settle(&mut rt);
    for _ in 1..rows(&rt).len() {
        key(&mut rt, Key::Down);
    }
    let [_, top, _, height] = testing::element(&rt, "palette-keys").rect;
    let [_, y, _, h] = testing::element(&rt, &lit(&rt)).rect;
    assert!(top + height <= 480.5, "footer at {top} + {height}");
    assert!(y + h <= top + 0.5, "last result at {y} + {h}, footer at {top}");
}

#[test]
fn enter_never_picks_a_person_found_for_another_name() {
    let (s, _net) = testing::as_observer(fixtures());
    let mut rt = testing::runtime(s);
    ctrl(&mut rt, 'n');
    press(&mut rt, Key::Text("Rowan".into()), Mods::default());
    let rowan = Person { object_id: "fx-new".into(), display_name: "Rowan Vance".into(), email: None };
    rt.update_if(|s, _| s.on_people_found("Rowan", Ok(vec![rowan])));
    rt.update(|s, tx| {
        s.ui.palette.field = rune::TextEdit::new("Imogen");
        s.ui.palette.field.focused = true;
        s.palette_changed(tx);
    });
    press(&mut rt, Key::Enter, Mods::default());
    assert_ne!(rt.state.open_id(Pane::Main).as_deref(), Some("19:fx-me_fx-new@unq.gbl.spaces"));
}
