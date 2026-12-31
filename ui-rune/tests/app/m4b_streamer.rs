//! Streamer mode, offline on the synthetic fixtures: every scene drawn
//! with it on holds none of the fixtures' people's names as text, label,
//! tooltip or key (a field's text aside: what the user typed), the names drawn are
//! blurred and the pictures blurred inside their frames, turning it on
//! redraws rows already drawn, and a copy of the transcript holds the
//! scrambled names only.

use rune::{Key, KeyEvent, Mods, Runtime};
use teams_model::streamer::scramble;
use teams_rune::testing::{self, element, runtime, showcase};
use teams_rune::{Pane, Teams};

/// Everyone the fixtures and the scenes name.
const PEOPLE: &[&str] = &[
    "Clara Whitmore",
    "Larkspur Studio",
    "Felix Calder",
    "Sloane Avery",
    "Theo Hartley",
    "Harper Lane",
    "Owen Hale",
    "Camille Durand",
    "Oliver Sterling",
    "Tobias Lindgren",
    "Rhys Whitfield",
    "Vivian Rhodes",
    "August Grant",
    "Eloise Hart",
    "Celeste Monroe",
    "Imogen Blake",
    "Silas Thorne",
    "Elise Fairfax",
    "Leo Carrow",
    "Remy Moreau",
];

/// A few frames, for what comes after the first (anchored layers, a
/// list's rows); some scenes never settle (a spinner turns).
fn frames(rt: &mut Runtime<Teams>) {
    for _ in 0..6 {
        rt.frame(1.0 / 60.0);
    }
}

/// Every text, label, tooltip and key drawn, by path, but a field's text:
/// all of them are in what `--tree` prints (a key in every path under
/// it).
fn words(rt: &Runtime<Teams>) -> Vec<(String, String)> {
    rt.elements()
        .into_iter()
        .flat_map(|e| {
            let text = (e.role != "textbox").then(|| e.text.clone()).flatten();
            [text, e.label.clone(), e.help.clone(), e.key.clone(), e.accessible_name.clone(), e.description.clone()].into_iter().flatten().map(move |w| (e.path.clone(), w))
        })
        .collect()
}

/// The people named in `rt`'s texts and labels, with where.
fn named(rt: &Runtime<Teams>) -> Vec<String> {
    words(rt).into_iter().filter_map(|(path, w)| PEOPLE.iter().find(|p| w.contains(**p)).map(|p| format!("{p} in {path}: {w:?}"))).collect()
}

#[test]
fn no_scene_in_streamer_mode_holds_a_name() {
    let mut leaks = Vec::new();
    for (name, scene) in testing::scenes() {
        let mut s = testing::fixtures();
        scene(&mut s);
        s.m.write().prefs.streamer_mode = true;
        let mut rt = runtime(s);
        frames(&mut rt);
        leaks.extend(named(&rt).into_iter().map(|leak| format!("{name}: {leak}")));
    }
    // The meeting window's, in that window.
    for (name, scene) in testing::meeting_scenes() {
        let mut s = testing::fixtures();
        scene(&mut s);
        s.m.write().prefs.streamer_mode = true;
        let mut rt = testing::meeting_runtime(s);
        frames(&mut rt);
        leaks.extend(named(&rt).into_iter().map(|leak| format!("meeting window {name}: {leak}")));
    }
    assert!(leaks.is_empty(), "{} names drawn:\n{}", leaks.len(), leaks.join("\n"));
}

#[test]
fn the_scenes_do_name_their_people_with_streamer_mode_off() {
    // Else the test above would pass on scenes that name nobody.
    for scene in ["showcase", "pictures", "event-modal", "profile", "members", "search-query"] {
        let (_, f) = testing::scenes().iter().find(|(n, _)| *n == scene).unwrap_or_else(|| panic!("no scene {scene}"));
        let mut s = testing::fixtures();
        f(&mut s);
        let mut rt = runtime(s);
        frames(&mut rt);
        assert!(!named(&rt).is_empty(), "{scene} names somebody");
    }
}

#[test]
fn streamer_mode_hides_short_senders_and_unstructured_previews_even_after_a_toggle() {
    let mut s = testing::with_activity();
    let snippet = "Ask Nora about the build";
    {
        let sidebar = &mut s.m.write().sidebar;
        for chat in sidebar.recent.iter_mut().chain(sidebar.folders.iter_mut().flat_map(|folder| &mut folder.chats)) {
            chat.preview = snippet.into();
        }
    }
    s.refresh_sidebar();
    let mut rt = testing::runtime_sized(s, (1100.0, 1450.0));
    let visible = |rt: &Runtime<Teams>, needle: &str| {
        words(rt).iter().any(|(path, text)| {
            (path.contains("/waiting-on-you/") || path.contains("/sidebar-rows/")) && text.contains(needle)
        })
    };
    for private in [false, true, false] {
        rt.update(|s, _| s.m.write().prefs.streamer_mode = private);
        frames(&mut rt);
        for needle in ["Clara:", "spacing tokens", snippet] {
            assert_eq!(visible(&rt, needle), !private, "{needle} with streamer mode {private}");
        }
    }
}

#[test]
fn participant_first_names_are_masked_in_prose_and_copies() {
    let mut s = testing::fixtures();
    s.open(Pane::Main, testing::DESIGN_REVIEW, None);
    let mut rt = runtime(s);
    for private in [false, true, false] {
        rt.update(|s, _| s.m.write().prefs.streamer_mode = private);
        frames(&mut rt);
        let drawn = words(&rt);
        let expected = if private { format!("Thanks {}!", scramble("Clara")) } else { "Thanks Clara!".to_owned() };
        assert!(drawn.iter().any(|(_, text)| text == &expected), "{expected}");
        assert_eq!(drawn.iter().any(|(_, text)| text.contains("Thanks Clara!")), !private);
        let model = rt.state.m.read();
        let Some(chat) = &model.panes[Pane::Main.ix()].conv else { panic!("missing chat") };
        let Some(message) = chat.messages().iter().find(|m| m.html.contains("Thanks Clara!")) else { panic!("missing fixture") };
        assert!(rt.state.message_copy_text(message).contains(&expected));
    }
}

#[test]
fn streamer_mode_omits_activity_snippets_from_text_and_labels() {
    let mut rt = runtime(testing::activity());
    for private in [false, true, false] {
        rt.update(|s, _| s.m.write().prefs.streamer_mode = private);
        frames(&mut rt);
        let drawn = words(&rt);
        assert_eq!(drawn.iter().any(|(_, text)| text.contains("can you check the spacing tokens?")), !private);
        assert!(drawn.iter().any(|(_, text)| text.contains("mentioned you")));
    }
}

#[test]
fn names_are_blurred_and_pictures_blurred_inside_their_frames() {
    let (_, streamer) = testing::scenes().iter().find(|(n, _)| *n == "streamer").unwrap_or_else(|| panic!("no streamer scene"));
    let mut s = testing::fixtures();
    streamer(&mut s);
    let mut rt = runtime(s);
    frames(&mut rt);
    let title = element(&rt, "chat-title");
    assert_eq!(title.text.as_deref(), Some(scramble("Showcase").as_str()), "the title scrambled");
    assert!(title.blur > 0.0, "and blurred: {title:?}");
    let in_sidebar = |path: &str| path.contains("/sidebar-rows/");
    let pictures: Vec<_> = rt.elements().into_iter().filter(|e| e.role == "image" && in_sidebar(&e.path)).collect();
    assert!(!pictures.is_empty(), "the sidebar's people have pictures");
    let blurred = rt.elements().into_iter().filter(|e| in_sidebar(&e.path) && e.blur >= teams_rune::streamer::PICTURE_BLUR).count();
    assert!(blurred >= pictures.len(), "each picture blurred: {blurred} of {}", pictures.len());
    for p in &pictures {
        assert!(p.label.as_deref().is_some_and(|l| !PEOPLE.iter().any(|n| l.contains(n))), "a picture's label is scrambled: {p:?}");
    }
}

#[test]
fn the_calendars_menu_blurs_each_calendars_name_and_its_owners() {
    // The GPUI app draws both through `name_el`: an owner is a person.
    let (_, scene) = testing::scenes().iter().find(|(n, _)| *n == "calendars-menu").unwrap_or_else(|| panic!("no calendars-menu scene"));
    let mut s = testing::fixtures();
    scene(&mut s);
    s.m.write().prefs.streamer_mode = true;
    let mut rt = runtime(s);
    frames(&mut rt);
    let menu = format!("{}/", element(&rt, "calendars-menu").path);
    let drawn: Vec<_> = rt.elements().into_iter().filter(|e| e.path.starts_with(&menu)).collect();
    for name in ["Calendar", "Theo Hartley", "Engineering", "Holidays"] {
        let words = scramble(name);
        let e = drawn.iter().find(|e| e.text.as_deref() == Some(words.as_str())).unwrap_or_else(|| panic!("{name} isn't drawn scrambled in the menu"));
        assert!(e.blur > 0.0, "{name} blurred: {e:?}");
    }
}

#[test]
fn the_typing_line_draws_first_names_as_names() {
    // A typist may have sent nothing yet. Mask the name directly.
    let mut s = showcase();
    s.m.write().prefs.streamer_mode = true;
    let mut rt = runtime(s);
    frames(&mut rt);
    let path = element(&rt, "typing").path;
    let pieces: Vec<_> = rt.elements().into_iter().filter(|e| e.path.starts_with(&path) && e.text.is_some()).collect();
    let line: String = pieces.iter().filter_map(|e| e.text.clone()).collect();
    assert_eq!(line, format!("{} is typing…", scramble("Felix")));
    assert!(pieces.first().is_some_and(|e| e.blur > 0.0), "the name blurred: {:?}", pieces.first());
}

#[test]
fn removing_an_agent_masks_the_grant_in_the_row_and_tooltip() {
    let mut s = testing::fixtures();
    s.open_settings_at(teams_rune::SettingsPage::Agents);
    s.ui.settings.agents = teams_rune::Agents::Listed(vec![teams_rune::Agent {
        client_name: "Clara Whitmore".into(),
        linked_at: "2026-10-02T09:15:00Z".into(),
    }]);
    s.m.write().prefs.streamer_mode = true;
    let mut rt = runtime(s);
    frames(&mut rt);
    rt.click("agent-remove-0");
    frames(&mut rt);
    let remove = element(&rt, "agent-remove-0");
    assert_eq!(remove.label.as_deref(), Some("Confirm remove?"));
    assert_eq!(remove.help, Some(format!("Remove {}", scramble("Clara Whitmore"))));
    assert!(named(&rt).is_empty());
}

#[test]
fn turning_it_on_redraws_what_was_drawn() {
    let mut rt = runtime(showcase());
    frames(&mut rt);
    assert!(words(&rt).iter().any(|(_, w)| w == "Sloane Avery"), "the sidebar names Sloane");
    rt.update(|s, _| s.m.write().prefs.streamer_mode = true);
    frames(&mut rt);
    assert_eq!(named(&rt), Vec::<String>::new());
    assert!(words(&rt).iter().any(|(_, w)| *w == scramble("Sloane Avery")), "her row scrambled");
    rt.update(|s, _| s.m.write().prefs.streamer_mode = false);
    frames(&mut rt);
    assert!(words(&rt).iter().any(|(_, w)| w == "Sloane Avery"), "and back");
}

#[test]
fn a_copy_of_the_transcript_holds_only_scrambled_names() {
    let mut s = showcase();
    s.m.write().me = testing::fixture_me();
    s.m.write().prefs.streamer_mode = true;
    let mut rt = runtime(s);
    frames(&mut rt);
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    rt.update(|_, tx| tx.select_all_text("transcript"));
    rt.frame(1.0 / 60.0);
    rt.key(KeyEvent { key: Key::Command('c'), mods: Mods { cmd: true, ..Mods::default() } });
    rt.frame(1.0 / 60.0);
    let text = clipboard.text().map(|t| t.to_string()).unwrap_or_default();
    assert!(!text.is_empty(), "something was copied");
    let leaked: Vec<&&str> = PEOPLE.iter().filter(|p| text.contains(**p)).collect();
    assert!(leaked.is_empty(), "{leaked:?} in {text}");
    // Headed by the scrambled names, the quote's author and the mention
    // scrambled too.
    assert!(text.contains(&scramble("Clara Whitmore")), "{text}");
    assert!(text.contains(&format!("> ↩ Replying to **{}**", scramble("Felix Calder"))), "{text}");
    // Copy message, from its menu, likewise.
    let messages: Vec<teams_model::MessageVm> = rt.state.m.read().panes[Pane::Main.ix()].conv.as_ref().map(|c| c.messages().to_vec()).unwrap_or_default();
    for m in &messages {
        let copied = rt.state.message_copy_text(m);
        assert!(!PEOPLE.iter().any(|p| copied.contains(p)), "{copied}");
    }
}

#[test]
fn a_mention_is_its_scrambled_name_blurred_in_its_paragraphs_flow() {
    let mut s = showcase();
    s.m.write().prefs.streamer_mode = true;
    let mention = "1761663900000";
    s.jump_to_message(Pane::Main, mention);
    let mut rt = runtime(s);
    testing::settle(&mut rt);
    let row: Vec<_> = rt.elements().into_iter().filter(|e| e.path.contains(&format!("m-{mention}/"))).collect();
    let name = row.iter().find(|e| e.text.as_deref() == Some(scramble("Clara Whitmore").as_str())).unwrap_or_else(|| panic!("no scrambled mention in {row:?}"));
    assert!(name.blur > 0.0, "blurred: {name:?}");
    let thanks = row.iter().find(|e| e.text.as_deref() == Some("Thanks ")).unwrap_or_else(|| panic!("no word before it"));
    assert!(thanks.key.as_deref().is_some_and(|k| k.contains('~')), "the words keyed after their paragraph: {thanks:?}");
    assert!((thanks.rect[1] - name.rect[1]).abs() < 4.0, "on one line: {thanks:?} {name:?}");
}

#[test]
fn org_offices_are_masked_on_the_profile_and_coworker_tiles() {
    let mut s = testing::fixtures();
    let (_, org) = testing::scenes().iter().find(|(name, _)| *name == "org").unwrap();
    org(&mut s);
    let mut rt = runtime(s);
    frames(&mut rt);
    let offices = ["Building 4", "Building 7"];
    let visible = words(&rt);
    for office in offices {
        assert!(visible.iter().any(|(_, line)| line == office));
    }
    rt.update(|s, _| s.m.write().prefs.streamer_mode = true);
    frames(&mut rt);
    let masked = words(&rt);
    for office in offices {
        assert!(!masked.iter().any(|(_, line)| line.contains(office)), "{office} still present");
        assert!(masked.iter().any(|(_, line)| line == &scramble(office)));
    }
}

#[test]
fn streamer_mode_masks_the_preview_actions_as_well_as_the_file_headers() {
    for (scene, action, name) in [
        ("file-cards", "Open", "rollout-plan.md"),
        ("video-card", "Play", "fixture-clip.mp4"),
    ] {
        let mut s = testing::fixtures();
        let (_, make) = testing::scenes().iter().find(|(n, _)| *n == scene).unwrap();
        make(&mut s);
        let mut rt = runtime(s);
        frames(&mut rt);
        assert!(testing::find_label(&rt, "button", &format!("{action} {name}")).is_some());
        rt.update(|s, _| s.m.write().prefs.streamer_mode = true);
        frames(&mut rt);
        assert!(testing::find_label(&rt, "button", &format!("{action} {}", scramble(name))).is_some());
        assert!(!words(&rt).iter().any(|(_, w)| w.contains(name)), "{scene}");
    }
}

#[test]
fn streamer_mode_masks_filenames_in_open_viewers_and_download_notices() {
    let name = "Clara Whitmore - Notes";
    for scene in ["text-viewer", "sheet-viewer", "video-over"] {
        let mut s = testing::fixtures();
        let (_, make) = testing::scenes().iter().find(|(n, _)| *n == scene).unwrap();
        make(&mut s);
        match scene {
            "text-viewer" => s.ui.layers.text_viewer.as_mut().unwrap().title = name.into(),
            "sheet-viewer" => s.ui.layers.sheet_viewer.as_mut().unwrap().title = name.into(),
            _ => s.ui.layers.video_player.as_mut().unwrap().title = name.into(),
        }
        let mut rt = runtime(s);
        frames(&mut rt);
        assert_eq!(element(&rt, "dialog-title").text.as_deref(), Some(name));
        rt.update(|s, _| s.m.write().prefs.streamer_mode = true);
        frames(&mut rt);
        assert_eq!(element(&rt, "dialog-title").text, Some(scramble(name)));
        assert!(!words(&rt).iter().any(|(_, w)| w.contains(name)), "{scene}");
    }

    let mut rt = runtime(showcase());
    rt.update(|s, _| s.download_started(name));
    frames(&mut rt);
    assert!(element(&rt, "notice-text").text.unwrap().contains(name));
    rt.update(|s, _| s.m.write().prefs.streamer_mode = true);
    frames(&mut rt);
    assert_eq!(element(&rt, "notice-text").text.as_deref(), Some("Downloading file"));
    assert!(rt.find("notice-loading").is_some());
    rt.update_if(|s, _| s.download_finished(Ok(format!("/Downloads/{name}").into())));
    frames(&mut rt);
    assert_eq!(element(&rt, "notice-text").text.as_deref(), Some("Saved to Downloads"));
    assert!(!words(&rt).iter().any(|(_, w)| w.contains(name)));
}
