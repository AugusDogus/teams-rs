//! Local candidates can never become composer text, usage or Teams reactions.

use rune::{Key, Mods, Runtime};
use teams_rune::testing::{self, art, element, press, settle, tap};
use teams_rune::{Pane, PickerFor, Place, Teams};

const PLAIN: &str = "1761750900000";
const LIKED: &str = "1761750000000";
const REPLY: &str = "1761740300000";

fn choose(rt: &mut Runtime<Teams>) {
    let folder = tempfile::tempdir().unwrap();
    for i in 0..15 {
        std::fs::write(folder.path().join(format!("face-{i:02}.PNG")), art::emoji(24)).unwrap();
    }
    std::fs::write(folder.path().join("peek.gif"), art::animated_gif("peek", 32, 32, 5, 80)).unwrap();
    tap(rt, "local-emoji-folder");
    assert!(matches!(rt.file_dialog(), Some((rune::FileDialogKind::Folder, _))));
    rt.resolve_file_dialog(Some(folder.path().to_owned())).unwrap();
    settle(rt);
    for i in 0..16 {
        let cell = element(rt, &format!("local-emoji-{i}"));
        assert!(cell.focusable);
        assert!(cell.rect[0] >= 0.0 && cell.rect[0] + cell.rect[2] <= 560.0);
    }
    assert!(rt.find("local-emoji-16").is_none());
    assert!(rt.find("emoji-like").is_none());
}

fn open(rt: &mut Runtime<Teams>, pane: Pane, id: &'static str) {
    rt.update(move |_, tx| tx.focus_next_in(format!("m-{id}"), true));
    settle(rt);
    press(rt, Key::Function(10), Mods { shift: true, ..Mods::default() });
    settle(rt);
    assert_eq!(rt.state.ui.layers.msg_menu.as_ref().map(|m| m.pane), Some(pane));
    for _ in 0..14 {
        if element(rt, "msg-menu-preview").focused {
            break;
        }
        press(rt, Key::Down, Mods::default());
    }
    assert!(element(rt, "msg-menu-preview").focused);
    press(rt, Key::Enter, Mods::default());
    settle(rt);
    choose(rt);
}

fn show_local(rt: &mut Runtime<Teams>) {
    rt.update(|s, _| s.open_msg_menu(Pane::Main, PLAIN, (280.0, 670.0), None));
    settle(rt);
    tap(rt, "msg-menu-preview");
    settle(rt);
}

#[test]
fn local_emoji_toggle_shares_the_search_row_and_returns_typing_to_search() {
    let mut rt = testing::runtime_sized(testing::notes(), (560.0, 800.0));
    rt.update(|s, _| s.open_reaction_picker_at(Pane::Main, PickerFor::Message(PLAIN.to_owned()), &Place::At(200.0, 200.0)));
    settle(&mut rt);
    for local in [false, true] {
        let button = element(&rt, "emoji-source");
        let search = element(&rt, "emoji-search").rect;
        assert!(button.focusable && button.label.as_deref() == Some("Local emoji"));
        assert_eq!(button.rect[2..], [24.0, 24.0]);
        assert!(search[0] + search[2] <= button.rect[0]);
        assert_eq!(search[1] + search[3] / 2.0, button.rect[1] + button.rect[3] / 2.0);
        assert_eq!(button.fill.a > 0.0, local);
        assert_eq!(rt.find("local-emoji-folder").is_some(), local);
        tap(&mut rt, "emoji-source");
        settle(&mut rt);
    }
    press(&mut rt, Key::Text("laugh".to_owned()), Mods::default());
    settle(&mut rt);
    assert!(rt.find("emoji-laugh").is_some() && rt.find("emoji-like").is_none());
}

#[test]
fn local_emoji_reopen_from_memory_after_a_selection_and_tab_switch() {
    let mut rt = testing::runtime_sized(testing::notes(), (560.0, 800.0));
    settle(&mut rt);
    show_local(&mut rt);
    let picker = element(&rt, "reaction-picker").rect;
    choose(&mut rt); // Drops the temporary folder, so a second read would fail.
    assert_eq!(element(&rt, "reaction-picker").rect, picker);
    tap(&mut rt, "local-emoji-15");
    settle(&mut rt);
    assert!(rt.find("local-preview").is_some());
    show_local(&mut rt);
    for _ in 0..2 {
        press(&mut rt, Key::Tab, Mods { ctrl: true, ..Mods::default() });
        settle(&mut rt);
    }
    assert_eq!(element(&rt, "local-emoji-15").label.as_deref(), Some("peek.gif"));
    press(&mut rt, Key::Text("peek".to_owned()), Mods::default());
    settle(&mut rt);
    assert_eq!(element(&rt, "reaction-picker").rect, picker);
    press(&mut rt, Key::Enter, Mods::default());
    settle(&mut rt);
    assert!(rt.find("clear-local-preview").is_some());
}

#[test]
fn local_emoji_refresh_reads_folder_changes_without_moving_the_picker() {
    let mut rt = testing::runtime_sized(testing::notes(), (560.0, 800.0));
    settle(&mut rt);
    show_local(&mut rt);
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("one.png");
    std::fs::write(&file, art::emoji(24)).unwrap();
    tap(&mut rt, "local-emoji-folder");
    rt.resolve_file_dialog(Some(folder.path().to_owned())).unwrap();
    settle(&mut rt);
    let picker = element(&rt, "reaction-picker").rect;
    std::fs::rename(file, folder.path().join("two.png")).unwrap();
    for i in 0..17 {
        std::fs::write(folder.path().join(format!("z{i}.png")), art::emoji(24)).unwrap();
    }
    assert_eq!(element(&rt, "local-emoji-0").label.as_deref(), Some("one.png"));
    tap(&mut rt, "local-emoji-refresh");
    settle(&mut rt);
    assert_eq!(element(&rt, "local-emoji-0").label.as_deref(), Some("two.png"));
    assert_eq!(element(&rt, "reaction-picker").rect, picker);
    assert!(rt.find("local-emoji-17").is_some());
    drop(folder);
    tap(&mut rt, "local-emoji-refresh");
    settle(&mut rt);
    assert!(rt.find("local-emoji-17").is_some(), "keep the last good snapshot on read failure");
    assert!(rt.find("local-emoji-note").is_some());
}

#[test]
fn local_emoji_by_keyboard_on_a_chat_and_a_channel_reply_do_not_touch_the_message_or_usage() {
    for (state, pane, id) in [(testing::notes(), Pane::Main, PLAIN), (testing::thread(), Pane::Thread, REPLY)] {
        let mut rt = testing::runtime_sized(state, (560.0, 800.0));
        settle(&mut rt);
        let message = || format!("m-{id}");
        let before = element(&rt, &message()).rect;
        let saved = |s: &Teams| {
            let model = s.m.read();
            (
                serde_json::to_value(s.message_in(pane, id).unwrap()).unwrap(),
                model.panes[pane.ix()].rev,
                model.emoji.recent.clone(),
                model.emoji.usage.clone(),
            )
        };
        let original = saved(&rt.state);
        open(&mut rt, pane, id);
        press(&mut rt, Key::Text("pEeK".to_owned()), Mods::default());
        settle(&mut rt);
        assert!(rt.find("local-emoji-0").is_none());
        assert_eq!(element(&rt, "local-emoji-15").label.as_deref(), Some("peek.gif"));
        press(&mut rt, Key::Enter, Mods::default());
        settle(&mut rt);
        assert!(rt.state.ui.layers.reaction_picker.is_none());
        let chip = element(&rt, "local-preview");
        assert!(chip.path.contains(&format!("/{}/", message())));
        assert_eq!(chip.rect[3], 22.0);
        let change = element(&rt, "change-local-preview");
        let clear = element(&rt, "clear-local-preview");
        assert!(change.focusable && clear.focused);
        assert_eq!(change.rect[0], chip.rect[0]);
        assert_eq!(clear.rect[0] + clear.rect[2], chip.rect[0] + chip.rect[2]);
        let labels: Vec<_> = rt.elements().iter().filter(|e| e.path.contains("/local-preview/")).filter_map(|e| e.text.clone()).collect();
        assert_eq!(labels, ["Local"]);
        assert_eq!(element(&rt, "local-preview-art").rect[2..], [15.0, 15.0]);
        assert!(rt.find("upload-local-preview").is_none());
        assert_eq!(saved(&rt.state), original);
        press(&mut rt, Key::Tab, Mods { shift: true, ..Mods::default() });
        settle(&mut rt);
        assert!(element(&rt, "change-local-preview").focused);
        press(&mut rt, Key::Enter, Mods::default());
        settle(&mut rt);
        let picker = rt.state.ui.layers.reaction_picker.as_ref().unwrap();
        assert_eq!(picker.pane, pane);
        assert!(matches!(&picker.target, PickerFor::Message(msg) if msg == id));
        assert!(rt.find("upload-local-preview").is_none());
        assert!(element(&rt, "local-emoji-15").fill.a > element(&rt, "local-emoji-0").fill.a, "highlight the previewed file");
        press(&mut rt, Key::Text("face-02".to_owned()), Mods::default());
        settle(&mut rt);
        assert!(rt.find("local-emoji-2").is_some() && rt.find("local-emoji-15").is_none());
        press(&mut rt, Key::Enter, Mods::default());
        settle(&mut rt);
        assert!(element(&rt, "clear-local-preview").focused);
        press(&mut rt, if pane == Pane::Main { Key::Enter } else { Key::Escape }, Mods::default());
        settle(&mut rt);
        assert!(rt.find("clear-local-preview").is_none());
        assert_eq!(saved(&rt.state), original);
        assert_eq!(element(&rt, &message()).rect, before);
    }
}

#[test]
fn local_emoji_tab_switches_with_the_keyboard_and_leaves_existing_reactions_intact() {
    let mut rt = testing::runtime_sized(testing::notes(), (560.0, 900.0));
    rt.update(|s, _| s.open_reaction_picker_at(Pane::Main, PickerFor::Message(LIKED.to_owned()), &Place::At(200.0, 200.0)));
    settle(&mut rt);
    let toggle = Mods { ctrl: true, ..Mods::default() };
    press(&mut rt, Key::Tab, toggle);
    settle(&mut rt);
    choose(&mut rt);
    rt.update(|s, tx| s.pick_emoji("like", true, tx));
    tap(&mut rt, "local-emoji-0");
    settle(&mut rt);
    let real = format!("rx-{LIKED}-like");
    let like = element(&rt, &real);
    let preview = element(&rt, "clear-local-preview");
    assert_eq!(preview.rect[3], like.rect[3]);
    assert!(preview.rect[0] + preview.rect[2] <= 560.0);
    tap(&mut rt, "clear-local-preview");
    settle(&mut rt);
    assert!(rt.find(&real).is_some());
    rt.update(|s, _| s.open_reaction_picker_at(Pane::Main, PickerFor::Composer, &Place::At(200.0, 200.0)));
    settle(&mut rt);
    assert!(rt.find("emoji-source").is_none());
    assert!(rt.find("emoji-rows").is_some());
    press(&mut rt, Key::Text("like".to_owned()), Mods::default());
    settle(&mut rt);
    assert!(rt.find("emoji-like").is_some());
}

#[test]
fn local_emoji_hide_filenames_in_streamer_mode_and_never_fall_through_to_the_catalog() {
    let mut s = testing::notes();
    s.m.write().prefs.streamer_mode = true;
    let mut rt = testing::runtime_sized(s, (560.0, 800.0));
    open(&mut rt, Pane::Main, PLAIN);
    assert_eq!(element(&rt, "local-emoji-15").label.as_deref(), Some("Local emoji 16"));
    press(&mut rt, Key::Text("like".to_owned()), Mods::default());
    press(&mut rt, Key::Enter, Mods::default());
    settle(&mut rt);
    assert!(rt.state.ui.layers.reaction_picker.is_some());
    assert!(rt.state.message_in(Pane::Main, PLAIN).unwrap().reactions.is_empty());
    press(&mut rt, Key::Escape, Mods::default());
    settle(&mut rt);
    assert!(rt.find("reaction-picker").is_none());
}
