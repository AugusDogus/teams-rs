//! The shell's controls by what they say (kit-plan §8.2, Lane A): each is
//! found by its role and accessible label, as assistive tech and the tests
//! reach a kit control, and the kit buttons' tooltips name their
//! shortcuts from the one map (`shortcuts.rs`).

use teams_rune::shortcuts::{self, Act};
use teams_rune::testing::{self, DESIGN_REVIEW, find_label, fixtures, settle, tap};

const MIRA: &str = "19:fx-me_fx-mira@unq.gbl.spaces";
const BUILDS: &str = "19:fx-eng-builds@thread.tacv2";

#[test]
fn the_sidebars_controls_say_what_they_are() {
    let rt = testing::runtime(fixtures());
    for (role, label) in [
        ("textbox", "Search chats"),
        ("button", "Hide sidebar"),
        ("listitem", "Calendar"),
        ("listitem", "Recordings"),
        ("button", "Activity"),
        ("button", "New chat"),
        ("button", "Settings"),
        ("button", "Your status"),
        ("separator", "Resize sidebar"),
    ] {
        assert!(find_label(&rt, role, label).is_some(), "a {role} labelled {label:?}");
    }
    for (label, act) in [("New chat", Act::NewChat), ("Activity", Act::Activity), ("Settings", Act::Settings), ("Hide sidebar", Act::Sidebar)] {
        let help = find_label(&rt, "button", label).and_then(|e| e.help).unwrap_or_default();
        assert!(help.starts_with(label) && help.ends_with(&shortcuts::label(act)), "{label}'s tooltip names its shortcut: {help:?}");
    }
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
    tap(&mut rt, &format!("c-{DESIGN_REVIEW}"));
    settle(&mut rt);
    assert!(find_label(&rt, "button", "4 members").is_some(), "a group's member count says what it counts");
    rt.update(|s, tx| s.open_from_sidebar(BUILDS, tx));
    settle(&mut rt);
    assert!(find_label(&rt, "button", "Files").is_some(), "a channel's Files");
}
