//! What the calendar's, the New event form's and the settings' kit
//! controls say in the window's tree (`--tree`): each has its role and a
//! label of what it does, the icon-only ones included, so they are
//! reached by what they say, as rune-kit keys its parts by place
//! (kit-plan §8.2, Lane D's `labels_forms`). Offline on the invented
//! fixtures.

use rune::Runtime;
use teams_model::calendar::CalView;
use teams_rune::testing::{self, calendar as fx, find_label, settle};
use teams_rune::{SettingsPage, Teams, Toggle};

fn has(rt: &Runtime<Teams>, role: &str, label: &str) -> bool {
    find_label(rt, role, label).is_some()
}

#[test]
fn the_calendars_toolbar_says_what_each_control_does() {
    let mut rt = testing::runtime(fx::shown(CalView::WorkWeek));
    settle(&mut rt);
    for label in ["Today", "Previous", "Next", "New event", "Calendar agenda", "Calendars", "Previous month", "Next month"] {
        assert!(has(&rt, "button", label), "a button saying {label}");
    }
    // The icon-only ones show their label as a tooltip, as the Calendars
    // button beside them does.
    for label in ["Previous", "Next", "Calendars", "Previous month", "Next month"] {
        assert_eq!(find_label(&rt, "button", label).and_then(|e| e.help).as_deref(), Some(label), "{label}'s tooltip");
    }
    for view in ["Day", "Work week", "Week", "Month"] {
        assert!(has(&rt, "radio", view), "the {view} segment");
    }
}

#[test]
fn the_new_event_forms_controls_say_what_they_do() {
    let mut s = fx::shown(CalView::WorkWeek);
    fx::new_event(&mut s);
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    assert!(has(&rt, "dialog", "New event - Calendar"), "the dialog by its title");
    // The icon-only menu buttons by name; the others by what they show,
    // Send with someone invited (as the fixture's form has), else Save.
    let primary = if rt.state.new_event_draft().is_some_and(|d| d.invites()) { "Send" } else { "Save" };
    for label in ["Previous day", "Next day", "Close"] {
        assert_eq!(find_label(&rt, "button", label).and_then(|e| e.help).as_deref(), Some(label), "{label}'s tooltip");
    }
    for label in ["Reminder", "Category", "Sensitivity", "Attendance options", "Previous day", "Next day", "Scheduler", primary, "Close"] {
        assert!(has(&rt, "button", label), "a button saying {label}");
    }
    for kind in ["Event", "Series"] {
        assert!(has(&rt, "radio", kind), "the {kind} segment");
    }
    assert!(has(&rt, "switch", "Teams meeting"), "the Teams meeting switch");
    for field in ["Add title", "Invite required attendees", "Add a room or location", "Type details for this new meeting"] {
        assert!(has(&rt, "textbox", field), "a field for {field}");
    }
}

#[test]
fn every_settings_switch_says_what_it_turns_on() {
    let mut rt = testing::runtime(testing::fixtures());
    for page in [SettingsPage::General, SettingsPage::Appearance, SettingsPage::Calls, SettingsPage::Agents] {
        rt.update(move |s, _| s.open_settings_at(page));
        settle(&mut rt);
        let switches: Vec<_> = rt.elements().into_iter().filter(|e| e.role == "switch").collect();
        let toggles = Toggle::ALL.iter().filter(|t| t.page() == page).count();
        let glass = usize::from(page == SettingsPage::Appearance);
        assert_eq!(switches.len(), toggles + glass, "{page:?}'s switches");
        for s in switches {
            assert!(s.label.as_deref().is_some_and(|l| !l.is_empty()), "{:?} is labelled", s.key);
        }
    }
    // The pages, the search and Close.
    for page in ["General", "Appearance", "Calls", "Agents"] {
        assert!(has(&rt, "button", page), "the {page} page");
    }
    assert!(has(&rt, "textbox", "Search settings") && has(&rt, "button", "Close settings"));
    assert!(["System", "Light", "Dark"].iter().all(|a| !has(&rt, "radio", a)), "the appearance only on Appearance");
    rt.update(|s, _| s.open_settings_at(SettingsPage::Appearance));
    settle(&mut rt);
    for a in ["System", "Light", "Dark"] {
        assert!(has(&rt, "radio", a), "the {a} preview");
    }
    assert!(has(&rt, "button", "Add theme") && has(&rt, "radio", "OpenCode dark"), "Add theme and OpenCode's dark preview");
    for font in ["Interface font", "Monospace font"] {
        assert!(has(&rt, "combobox", font), "{font} has an accessible name");
    }
}
