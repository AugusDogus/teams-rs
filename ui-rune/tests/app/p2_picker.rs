//! Attach and Import theme through Rune’s multi-file dialog.

use std::path::PathBuf;

use rune::Runtime;
use teams_rune::testing::{self, DESIGN_REVIEW, art, fixture_me, fixtures, settle};
use teams_rune::{Pane, Teams};

fn shown(state: Teams) -> Runtime<Teams> {
    let mut rt = testing::runtime(state);
    settle(&mut rt);
    rt
}

fn file(name: &str, bytes: &[u8]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("teams-rune-p2-picker-{}", std::process::id()));
    let made = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(dir.join(name), bytes));
    assert!(made.is_ok(), "{made:?}");
    dir.join(name)
}

fn assert_picker(rt: &Runtime<Teams>, label: &str) {
    let Some((rune::FileDialogKind::Open, options)) = rt.file_dialog() else { panic!("missing Open dialog") };
    assert!(rt.file_dialog_multiple());
    assert_eq!(options.title, "Open File");
    assert_eq!(options.confirm_label.as_deref(), Some(label));
}

fn composing() -> Runtime<Teams> {
    let mut s = fixtures();
    s.svc.offline_mode = teams_core::api::Mode::Live;
    s.m.write().me = fixture_me();
    s.open(Pane::Main, DESIGN_REVIEW, None);
    s.focus_composer(Pane::Main);
    shown(s)
}

#[test]
fn every_file_one_attach_picks_is_staged_in_order() {
    let mut rt = composing();
    let picture = file("pick.png", &art::landscape("fx-pick", 40, 20));
    let (a, b) = (file("a.txt", b"a"), file("b.pdf", b"%PDF"));
    rt.update(|s, tx| s.attach(Pane::Main, tx));
    settle(&mut rt);
    assert_picker(&rt, "Attach");
    rt.resolve_file_dialog_files(Some(vec![a, picture, b])).expect("answer Attach");
    settle(&mut rt);
    let c = rt.state.composer(Pane::Main);
    let names: Vec<&str> = c.staged.files.iter().map(|f| f.name.own.as_str()).collect();
    assert_eq!(names, ["a.txt", "b.pdf"]);
    assert_eq!(c.staged.images.len(), 1, "the picture on the strip");
    // A cancelled pick stages nothing.
    rt.update(|s, tx| s.attach(Pane::Main, tx));
    settle(&mut rt);
    rt.resolve_file_dialog_files(None).expect("cancel Attach");
    settle(&mut rt);
    assert_eq!(rt.state.composer(Pane::Main).staged.files.len(), 2);
}

#[test]
fn a_late_pick_does_not_attach_files_to_another_chat() {
    let mut rt = composing();
    rt.update(|s, tx| s.attach(Pane::Main, tx));
    settle(&mut rt);
    rt.update(|s, _| s.open(Pane::Main, testing::NOTES, None));
    rt.resolve_file_dialog_files(Some(vec![file("late.txt", b"private")])).expect("answer Attach");
    settle(&mut rt);
    assert_eq!(rt.state.open_id(Pane::Main).as_deref(), Some(testing::NOTES));
    assert!(rt.state.composer(Pane::Main).staged.files.is_empty());
}

/// A theme file named `name`, dark or light.
fn theme_file(name: &str, dark: bool) -> PathBuf {
    let kind = if dark { "dark" } else { "light" };
    let json = format!(r#"{{"name": "{name}", "type": "{kind}", "colors": {{"editor.background": "{}", "editor.foreground": "{}"}}}}"#, if dark { "#101010" } else { "#fafafa" }, if dark { "#eeeeee" } else { "#111111" });
    file(&format!("{name}.json"), json.as_bytes())
}

#[test]
fn every_theme_file_one_import_picks_is_added_or_none_is() {
    let mut s = fixtures();
    s.open_add_theme();
    let mut rt = shown(s);
    let before = rt.state.m.read().prefs.imported_themes.len();
    let (night, day) = (theme_file("P2 Night", true), theme_file("P2 Day", false));
    rt.update(|s, tx| s.import_theme_file(tx));
    settle(&mut rt);
    assert_picker(&rt, "Import");
    rt.resolve_file_dialog_files(Some(vec![night, day])).expect("answer Import");
    settle(&mut rt);
    let names: Vec<String> = rt.state.m.read().prefs.imported_themes.iter().skip(before).map(|t| t.name.clone()).collect();
    assert_eq!(names, ["P2 Night", "P2 Day"], "both added at once");
    // One that can't be read: named, and none of the pick is added.
    rt.update(|s, _| s.open_add_theme());
    let good = theme_file("P2 Dusk", true);
    let missing = std::env::temp_dir().join("teams-rune-p2-no-such-theme.json");
    rt.update(move |s, _| s.on_theme_files_picked(Ok(Some(vec![good, missing]))));
    settle(&mut rt);
    assert_eq!(rt.state.m.read().prefs.imported_themes.len(), before + 2, "nothing more added");
    let said = rt.state.ui.layers.add_theme_dialog.as_ref().and_then(|d| d.message.clone());
    assert!(matches!(&said, Some(Err(e)) if e.starts_with("teams-rune-p2-no-such-theme.json could not be read")), "{said:?}");
    // More than 40 at once, as the GPUI app refuses them.
    let many: Vec<PathBuf> = (0..41).map(|i| PathBuf::from(format!("/tmp/t{i}.json"))).collect();
    rt.update(move |s, _| s.on_theme_files_picked(Ok(Some(many))));
    let said = rt.state.ui.layers.add_theme_dialog.as_ref().and_then(|d| d.message.clone());
    assert_eq!(said, Some(Err("Import up to 40 theme files at a time.".to_owned())));
}
