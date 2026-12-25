//! The shell's controls by what they say (kit-plan §8.2, Lane A): each is
//! found by its role and accessible label, as assistive tech and the tests
//! reach a kit control, and the kit buttons' tooltips name their
//! shortcuts from the shared keymap.

use teams_model::keymap::{Command, Keymap};
use teams_rune::testing::{self, DESIGN_REVIEW, find_label, fixtures, settle, tap};

const MIRA: &str = "19:fx-me_fx-mira@unq.gbl.spaces";
const BUILDS: &str = "19:fx-eng-builds@thread.tacv2";

#[test]
fn the_sidebars_controls_say_what_they_are() {
    let rt = testing::runtime(fixtures());
    for (role, label) in [
        ("textbox", "Search chats"),
        ("button", "Hide sidebar"),
        ("button", "Calendar"),
        ("button", "Recordings"),
        ("button", "Activity"),
        ("button", "New chat"),
        ("button", "Settings"),
        ("separator", "Resize sidebar"),
    ] {
        assert!(find_label(&rt, role, label).is_some(), "a {role} labelled {label:?}");
    }
    assert!(rt.elements().iter().any(|e| e.role == "button" && e.help.as_deref() == Some("Your status")));
    let keymap = Keymap::default();
    for (label, command) in [("New chat", Command::ChatNew), ("Activity", Command::ViewActivity), ("Settings", Command::SettingsOpen)] {
        let help = find_label(&rt, "button", label).and_then(|e| e.help).unwrap_or_default();
        let shortcut = keymap.label(command).expect("default shortcut");
        assert!(help.starts_with(label) && help.ends_with(&shortcut), "{label}'s tooltip names its shortcut: {help:?}");
    }
    let help = find_label(&rt, "button", "Hide sidebar").and_then(|e| e.help).unwrap_or_default();
    let shortcut = if cfg!(target_os = "macos") { "⇧⌘B" } else { "Ctrl+Shift+B" };
    assert!(help.ends_with(shortcut), "the sidebar toggle's shortcut: {help:?}");
}

#[test]
fn the_top_bars_controls_say_what_they_are() {
    let mut s = fixtures();
    for c in s.m.write().sidebar.teams.iter_mut().flat_map(|t| t.channels.iter_mut()) {
        c.group_id = Some("fx-engineering-group".to_owned());
    }
    let mut rt = testing::runtime(s);
    tap(&mut rt, &format!("c-{MIRA}"));
    settle(&mut rt);
    for label in ["Call", "Add people"] {
        let help = find_label(&rt, "button", label).and_then(|e| e.help);
        assert_eq!(help.as_deref(), Some(label), "a 1:1's {label}, its tooltip its name");
    }
    assert!(rt.find("dm-presence").is_some() && rt.find("members-count").is_none());
    tap(&mut rt, &format!("c-{DESIGN_REVIEW}"));
    settle(&mut rt);
    assert!(find_label(&rt, "button", "4 members").is_some(), "a group's member count says what it counts");
    assert!(rt.find("dm-presence").is_none());
    rt.update(|s, tx| s.open_from_sidebar(BUILDS, tx));
    settle(&mut rt);
    assert!(find_label(&rt, "button", "Files").is_some(), "a channel's Files");
}
