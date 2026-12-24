//! The 2026-12-10 parity pass over the menus, dialogs, settings, profile
//! card, recordings and palette, then the calendar and the call screens:
//! each test holds the Rune window to what the GPUI app does in a state
//! the resting render doesn't show (a setting held, a row that does
//! nothing, a long reply, the pointer over a control).

use rune::{Key, Mods, Runtime};
use teams_rune::testing::{self, element, press, settle, tap};
use teams_rune::{SettingsPage, Teams};

/// Scene `name`'s window, some frames in.
fn scene(name: &str) -> Runtime<Teams> {
    let make = testing::scenes().iter().find(|(n, _)| *n == name).map(|(_, f)| *f).unwrap_or_else(|| panic!("no {name} scene"));
    let mut s = testing::fixtures();
    make(&mut s);
    let mut rt = testing::runtime(s);
    // Not `settle`: a scene that is loading something never does.
    for _ in 0..40 {
        rt.frame(1.0 / 60.0);
    }
    rt
}

/// `key` scrolled into view.
fn reveal(rt: &mut Runtime<Teams>, key: &str) {
    let k = key.to_owned();
    rt.update(move |_, tx| {
        tx.instant();
        tx.scroll_into_view(k);
    });
    settle(rt);
}

/// The pointer in the middle of the element keyed `key`, and a frame.
fn over(rt: &mut Runtime<Teams>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no element keyed {key}"));
    rt.pointer_move(x, y);
    rt.frame(1.0 / 60.0);
}

/// Every text under the element keyed `key`.
fn texts_in(rt: &Runtime<Teams>, key: &str) -> Vec<String> {
    let all = rt.elements();
    let Some(root) = all.iter().find(|e| e.key.as_deref() == Some(key)) else { return Vec::new() };
    let prefix = format!("{}/", root.path);
    all.iter().filter(|e| e.path.starts_with(&prefix)).filter_map(|e| e.text.clone()).collect()
}

#[test]
fn m15_glass_opacity_is_held_while_glass_is_off() {
    let mut rt = scene("settings-appearance");
    reveal(&mut rt, "glass-opacity");
    // Off its default, so its reset arrow shows while glass is on.
    rt.update(|s, _| s.set_dial(teams_rune::Dial::GlassOpacity, 60));
    settle(&mut rt);
    assert!(teams_rune::look::Look::current().glass, "glass starts on");
    assert!(element(&rt, "glass-opacity").focusable);
    assert!(rt.find("glass-opacity-reset").is_some());

    reveal(&mut rt, "glass-toggle");
    tap(&mut rt, "glass-toggle");
    settle(&mut rt);
    assert!(!teams_rune::look::Look::current().glass);
    reveal(&mut rt, "glass-opacity");
    let rail = element(&rt, "glass-opacity");
    assert!(!rail.focusable, "the held slider is no stop of the keyboard's");
    assert!(rt.find("glass-opacity-reset").is_none(), "nothing to reset while it does nothing");
    assert!(texts_in(&rt, "row-glass-opacity").iter().any(|t| t.starts_with("Off while Glass is off")), "the row says why");
    // The setting is kept, and a key on the rail changes nothing.
    rt.update(|_, tx| tx.focus("glass-opacity", true));
    press(&mut rt, Key::Right, Mods::default());
    settle(&mut rt);
    assert_eq!(rt.state.m.read().prefs.glass_opacity, 60);
    // A drag along it changes nothing either.
    let r = element(&rt, "glass-opacity").rect;
    let y = r[1] + r[3] / 2.0;
    rt.pointer_move(r[0] + 4.0, y);
    rt.pointer_down(r[0] + 4.0, y);
    rt.pointer_move(r[0] + r[2] - 4.0, y);
    rt.pointer_up(r[0] + r[2] - 4.0, y);
    settle(&mut rt);
    assert_eq!(rt.state.m.read().prefs.glass_opacity, 60);
}

#[test]
fn m21_a_member_who_cant_be_removed_is_no_lit_row() {
    let mut rt = scene("chat");
    // The header's count opens the members panel where there is room, and
    // the panel's button the menu.
    tap(&mut rt, "members-count");
    settle(&mut rt);
    if rt.find("members-menu").is_none() {
        tap(&mut rt, "members-panel-menu");
        settle(&mut rt);
    }
    // My own row does nothing: not a stop, not lit, the arrow over it.
    let me = element(&rt, "member-fx-me");
    assert!(!me.focusable);
    over(&mut rt, "member-fx-me");
    let me = element(&rt, "member-fx-me");
    assert!(me.hover == 0.0 && !me.focused, "my own row stays unlit under the pointer");
    assert_eq!(rt.cursor(), rune::Cursor::Default);
    // Someone who can be removed is the menu's row, and shows the remove
    // button under the pointer.
    assert!(element(&rt, "member-fx-sam").focusable);
    over(&mut rt, "member-fx-sam");
    assert!(rt.find("member-remove-fx-sam").is_some());
    assert_eq!(rt.cursor(), rune::Cursor::Default, "the row's press is its own");
    over(&mut rt, "member-remove-fx-sam");
    assert_eq!(rt.cursor(), rune::Cursor::Pointer, "the remove button under the hand");
}

/// The elements under the one keyed `key`.
fn under(rt: &Runtime<Teams>, key: &str) -> Vec<rune::ElementInfo> {
    let all = rt.elements();
    let Some(root) = all.iter().find(|e| e.key.as_deref() == Some(key)) else { return Vec::new() };
    let prefix = format!("{}/", root.path);
    all.into_iter().filter(|e| e.path.starts_with(&prefix)).collect()
}

#[cfg(feature = "calls")]
#[test]
fn m19_m8_a_recordings_row_and_card_say_and_show_what_the_gpui_apps_do() {
    use teams_rune::recordings::card_key;
    const DESIGN: &str = "2026-10-28 09.30 Design sync";
    const STANDUP: &str = "2026-10-27 14.00 Standup";
    let mut rt = testing::runtime(teams_rune::rec_scenes::recordings());
    settle(&mut rt);
    // The list: a length in words, and the faces overlapped.
    assert!(texts_in(&rt, &card_key(DESIGN)).iter().any(|line| line == "6 sec · With Harper, Owen"));
    let faces: Vec<[f32; 4]> = under(&rt, &card_key(DESIGN)).into_iter().filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("rec-face-"))).map(|e| e.rect).collect();
    assert_eq!(faces.len(), 2);
    assert!((faces[1][0] - (faces[0][0] + faces[0][2] - 7.0)).abs() < 0.5, "the second face overlaps the first by 7: {faces:?}");
    assert!((faces[0][2] - 28.0).abs() < 0.5, "a 24 pt face in a 2 pt ring");

    // The cards: who was in a call nobody shared a screen in, as faces.
    testing::tap_label(&mut rt, "radio", "Grid");
    settle(&mut rt);
    // (A face with no picture is its initials on a disc, unlabelled.)
    let standup = under(&rt, &card_key(STANDUP));
    let picture = standup.iter().find(|e| e.key.as_deref() == Some("rec-picture")).unwrap_or_else(|| panic!("the card's picture"));
    let faces: Vec<&rune::ElementInfo> = standup.iter().filter(|e| e.path.starts_with(&format!("{}/", picture.path)) && e.text.is_some()).collect();
    assert_eq!(faces.iter().filter_map(|e| e.text.as_deref()).collect::<Vec<_>>(), ["HL"], "Harper, and not our own face");
    let disc = standup.iter().find(|e| e.path.starts_with(&format!("{}/", picture.path)) && (e.rect[2] - 48.0).abs() < 0.5 && (e.rect[3] - 48.0).abs() < 0.5);
    assert!(disc.is_some(), "48 pt, as the GPUI app's");
    let design = under(&rt, &card_key(DESIGN));
    assert!(!design.iter().any(|e| e.text.as_deref() == Some("HL")), "a shared screen's picture stands alone");
}

#[test]
fn m6_a_card_shows_the_automatic_reply_in_two_lines_and_the_rest_on_a_press() {
    let mut rt = scene("profile-away");
    // The facts say until when, not the reply.
    let facts = texts_in(&rt, "profile-facts");
    assert!(facts.iter().any(|line| line.starts_with("Out of office until ")), "{facts:?}");
    assert!(!facts.iter().any(|line| line.contains("limited access")), "the reply isn't a fact's line: {facts:?}");
    // The reply over them: headed, two lines of one run, and See more.
    let reply = texts_in(&rt, "profile-reply");
    assert_eq!(reply.first().map(String::as_str), Some("Out of office"));
    let closed = element(&rt, "profile-reply-text");
    assert!(!closed.text.clone().unwrap_or_default().contains('\n'), "closed, one run of words");
    assert!(closed.rect[3] <= 2.0 * 18.0 + 0.5, "two lines at most: {:?}", closed.rect);
    assert_eq!(element(&rt, "profile-reply-more").text.as_deref(), Some("See more"));
    let facts_y = element(&rt, "profile-facts").rect[1];
    assert!(element(&rt, "profile-reply").rect[1] < facts_y, "over the facts");
    // A press shows it whole, and another puts it back.
    tap(&mut rt, "profile-reply");
    settle(&mut rt);
    let open = element(&rt, "profile-reply-text");
    assert!(open.text.clone().unwrap_or_default().contains('\n') && open.rect[3] > closed.rect[3], "whole, its own lines kept");
    assert_eq!(element(&rt, "profile-reply-more").text.as_deref(), Some("See less"));
    tap(&mut rt, "profile-reply");
    settle(&mut rt);
    assert_eq!(element(&rt, "profile-reply-more").text.as_deref(), Some("See more"));
    assert!(rt.state.ui.layers.profile_card.is_some(), "the card stays");
    press(&mut rt, Key::Enter, Mods::default());
    settle(&mut rt);
    assert_eq!(element(&rt, "profile-reply-more").text.as_deref(), Some("See less"));
}

#[test]
fn m6_out_of_office_says_until_when() {
    use chrono::TimeZone;
    use teams_rune::profile::{out_of_office_until, reply_is_long};
    let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 10).unwrap_or_default();
    let at = |d: u32, h: u32| chrono::Local.with_ymd_and_hms(2026, 12, d, h, 0, 0).single();
    assert_eq!(out_of_office_until(at(10, 19), today), "Out of office until 7:00 PM");
    assert_eq!(out_of_office_until(at(12, 9), today), "Out of office until Dec 12");
    assert_eq!(out_of_office_until(None, today), "Out of office");
    assert!(!reply_is_long("Back on Monday."));
    assert!(reply_is_long("Back on Monday.\nWrite to Vivian."));
    assert!(reply_is_long(&"word ".repeat(20)));
}

#[test]
fn m13_out_of_office_is_a_ring_with_its_arrow_where_there_is_room() {
    // On the card's avatar: a disc of the card's ground, the ring inside
    // it, the arrow in the ring.
    let rt = scene("profile-away");
    let badge = element(&rt, "profile-presence");
    let inside = under(&rt, "profile-presence");
    let ring = inside.first().unwrap_or_else(|| panic!("the ring in its badge"));
    let look = teams_rune::look::Look::current();
    let purple = teams_rune::people::color(Some("OutOfOffice"), &look);
    assert_eq!(ring.border_color, Some(purple), "a ring in Teams' out-of-office hue");
    assert_eq!(ring.fill.a, 0.0, "what is under it shows through");
    assert!((ring.rect[2] - (badge.rect[2] - 4.0)).abs() < 0.5, "two points of the ground around it");
    assert_eq!(inside.len(), 2, "the arrow in a ring of 11 points or more: {inside:?}");
    assert_ne!(purple, look.danger);
}

fn open_settings(rt: &mut Runtime<Teams>, page: SettingsPage) {
    rt.update(move |s, _| s.open_settings_at(page));
    settle(rt);
}

#[test]
fn m22_slash_goes_to_the_settings_search_which_says_so() {
    let mut rt = scene("chat");
    open_settings(&mut rt, SettingsPage::General);
    assert!(rt.find("settings-search-key").is_some(), "the key's hint while the field is idle");
    assert!(!rt.state.ui.settings.search.query().focused);
    press(&mut rt, Key::Text("/".into()), Mods::default());
    settle(&mut rt);
    assert!(rt.state.ui.settings.search.query().focused, "/ focuses the search");
    assert!(rt.state.ui.settings.search.query().text.is_empty(), "and types nothing");
    assert!(rt.find("settings-search-key").is_none(), "no hint while it has the keyboard");
    // In the field, / is a letter.
    press(&mut rt, Key::Text("a/b".into()), Mods::default());
    settle(&mut rt);
    assert_eq!(rt.state.ui.settings.search.query().text, "a/b");
}

#[test]
fn m11_a_command_off_its_defaults_is_marked_and_a_shared_shortcut_warned_of() {
    use teams_model::keymap::Command;
    let mut rt = scene("chat");
    open_settings(&mut rt, SettingsPage::Keybindings);
    let (search, new_chat) = (Command::SearchOpen as usize, Command::ChatNew as usize);
    assert!(rt.find(&format!("keybind-{search}-0-custom")).is_none());
    assert!(rt.find(&format!("keybind-{search}-0-conflict")).is_none());
    // Give the palette New chat's keys.
    let theirs = rt.state.m.read().prefs.keybindings.bindings(Command::ChatNew).first().cloned().unwrap_or_else(|| panic!("New chat has a shortcut"));
    rt.update(move |s, _| {
        s.m.write().prefs.keybindings.set(Command::SearchOpen, Some(0), theirs.clone());
        s.prefs_changed();
    });
    settle(&mut rt);
    reveal(&mut rt, &format!("keybind-{search}-0"));
    assert_eq!(texts_in(&rt, &format!("keybind-{search}-0-custom")), ["Custom"]);
    assert!(rt.find(&format!("keybind-{new_chat}-0-custom")).is_none(), "only the command changed is marked");
    let warn = element(&rt, &format!("keybind-{search}-0-conflict"));
    assert_eq!(warn.label.as_deref(), Some("Also the shortcut for New chat. One you set wins over a default."));
    assert!(texts_in(&rt, &format!("keybind-{search}-0")).iter().any(|line| line.contains("Also the shortcut for New chat")));
    assert!(rt.find(&format!("keybind-{new_chat}-0-conflict")).is_some(), "said on both rows that share the keys");
    // Reset takes both marks away.
    tap(&mut rt, &format!("keybind-{search}-0-reset"));
    settle(&mut rt);
    assert!(rt.find(&format!("keybind-{search}-0-custom")).is_none() && rt.find(&format!("keybind-{search}-0-conflict")).is_none());
}

/// The texts of the element keyed `key`'s own subtree, first to last.
fn says(rt: &Runtime<Teams>, key: &str) -> Vec<String> {
    texts_in(rt, key)
}

#[test]
fn m23_general_groups_settings_and_explains_what_streamer_mode_hides() {
    let mut rt = scene("chat");
    open_settings(&mut rt, SettingsPage::General);
    let page = says(&rt, "settings-page");
    let at = |words: &str| page.iter().position(|t| t == words).unwrap_or_else(|| panic!("{words:?} on the page: {page:?}"));
    // Four headed groups, in the GPUI app's order, each over its rows.
    let order = [
        "Notifications",
        "Desktop notifications",
        "Notification sound",
        "Keep Teams active on this computer",
        "Messages",
        "Read receipts",
        "Rich text composer",
        "Check spelling",
        "Confirm before deleting a message",
        "Meetings",
        "Meeting reminders",
        "Open meetings in a separate window",
        "Privacy",
        "Anonymize file names",
        "Streamer mode",
    ];
    let places: Vec<usize> = order.iter().map(|words| at(words)).collect();
    assert!(places.windows(2).all(|w| w[0] < w[1]), "in order: {places:?}");
    // The privacy row distinguishes previews from messages in the open chat.
    for words in [
        "For new messages outside the open chat. Muted chats stay quiet.",
        "Play a sound with each notification.",
        super::shortcut("Formatting shows as you type (Ctrl+B, Ctrl+I, Ctrl+U).", "Formatting shows as you type (⌘B, ⌘I, ⌘U)."),
        "Ask before a message is deleted. Hold Shift while clicking Delete message to skip the question.",
        "Meetings and calls get their own window.",
        "Mask names, blur avatars and hide message previews. Open messages stay readable.",
    ] {
        at(words);
    }
    // A row still flips from a press anywhere on it.
    let on = |rt: &Runtime<Teams>| teams_rune::Toggle::Spellcheck.get(&rt.state.m.read().prefs);
    let was = on(&rt);
    tap(&mut rt, &format!("row-{}", teams_rune::Toggle::Spellcheck.key()));
    assert_eq!(on(&rt), !was);
}

#[cfg(feature = "calls")]
#[test]
fn m9_the_calls_page_has_its_groups_the_test_row_and_the_speech_models_row() {
    let mut rt = scene("chat");
    rt.update(|s, _| s.m.write().prefs.record_calls = true);
    open_settings(&mut rt, SettingsPage::Calls);
    let page = says(&rt, "settings-page");
    let at = |words: &str| page.iter().position(|t| t == words).unwrap_or_else(|| panic!("{words:?} on the page: {page:?}"));
    let order = ["Devices", "Microphone", "Speaker", "Test microphone and speaker", "Camera", "You can choose different devices before joining each call.", "Video", "Background", "Preview", "Recording", "Record automatically", "Record to"];
    let places: Vec<usize> = order.iter().map(|words| at(words)).collect();
    assert!(places.windows(2).all(|w| w[0] < w[1]), "in order: {places:?}");
    at("Default microphone for calls.");
    at("Default speaker for calls.");
    at("Default camera for calls.");
    // The test: a row of the card as the others are, its button Test.
    let test = element(&rt, "row-mic-test");
    let mic = element(&rt, "row-microphone");
    assert!((test.rect[0] - mic.rect[0]).abs() < 0.5 && (test.rect[2] - mic.rect[2]).abs() < 0.5, "padded and as wide as the rows about it");
    assert!(test.rect[3] >= 56.0);
    assert_eq!(element(&rt, "mic-test-button").label.as_deref(), Some("Test"));
    assert!(rt.find("mic-test-meter").is_none(), "no meter until it runs");
    // The speech model, not here: titled, with Download (which only the
    // live copy can press).
    reveal(&mut rt, "speech-model");
    let model = says(&rt, "speech-model");
    assert_eq!(model.first().map(String::as_str), Some("The speech model is not downloaded"));
    assert_eq!(model.get(1).map(String::as_str), Some("Transcripts need it (731 MB). It is fetched when a recording is ready for it, or now."));
    assert_eq!(element(&rt, "speech-model-fetch").label.as_deref(), Some("Download"));
    let model = element(&rt, "speech-model");
    let record = element(&rt, &format!("row-{}", teams_rune::Toggle::RecordCalls.key()));
    assert!((model.rect[0] - record.rect[0]).abs() < 0.5, "a row of the Recording card");
    assert!(element(&rt, "recording-note").text.unwrap_or_default().starts_with("Recordings stay in ~/.local/share/teams-client/recordings."));
    assert!(element(&rt, "recording-note").text.unwrap_or_default().contains("(731 MB)"));
}

#[cfg(feature = "calls")]
#[test]
fn m10_the_calls_page_chooses_the_camera_a_call_starts_on() {
    let mut rt = scene("settings-calls-preview");
    assert!(rt.state.settings_camera_on(), "the scene's preview runs");
    reveal(&mut rt, "row-camera");
    assert!(rt.find("camera-select-trigger").is_some());
    tap(&mut rt, "camera-select-trigger");
    settle(&mut rt);
    assert!(rt.state.m.read().call.camera_select);
    assert_eq!(rt.state.camera_choices(), ["HD Camera"]);
    rt.update(|s, _| s.choose_preferred_camera("HD Camera"));
    settle(&mut rt);
    assert_eq!(rt.state.m.read().prefs.camera_device.as_deref(), Some("HD Camera"));
    assert!(!rt.state.m.read().call.camera_select, "the list closed");
    assert!(!rt.state.settings_camera_on(), "a preview on the camera it began on stops");
    assert_eq!(rt.state.preferred_camera_here().as_deref(), Some("0"), "its id where it is plugged in");
    // One that is away stays listed, marked, and kept by its name.
    rt.update(|s, _| s.m.write().prefs.camera_device = Some("Fixture Old Camera".into()));
    assert_eq!(rt.state.camera_choices(), ["HD Camera", "Fixture Old Camera (not connected)"]);
    assert_eq!(rt.state.preferred_camera_here(), None, "away: the first camera");
    rt.update(|s, _| s.choose_preferred_camera("Fixture Old Camera (not connected)"));
    assert_eq!(rt.state.m.read().prefs.camera_device.as_deref(), Some("Fixture Old Camera"));
    rt.update(|s, _| s.choose_preferred_camera(teams_rune::call::devices::DEVICE_DEFAULT));
    assert_eq!(rt.state.m.read().prefs.camera_device, None, "the first camera");
    // Unset, the field isn't written, so a file the GPUI app wrote reads
    // back as it was.
    let written = serde_json::to_value(&rt.state.m.read().prefs).unwrap_or_default();
    assert!(written.get("camera_device").is_none());
}

#[test]
fn m12_the_agents_page_gives_the_address_and_says_whether_it_listens() {
    // Beside teams-client (offline here): no address of this copy's, the
    // agents teams-client let in listed.
    let rt = scene("settings-agents");
    assert!(rt.find("row-mcp-address").is_none() && rt.find("mcp-owner-note").is_some());
    let page = says(&rt, "settings-page");
    let at = |words: &str| page.iter().position(|t| t == words).unwrap_or_else(|| panic!("{words:?} on the page: {page:?}"));
    assert!(at("Server") < at("MCP server") && at("MCP server") < at("Connected agents") && at("Connected agents") < at("Draft feed"));

    // Never offer to copy the address of a port another process owns.
    let mut s = testing::fixtures();
    let make = testing::scenes().iter().find(|(n, _)| *n == "settings-agents").map(|(_, f)| *f).unwrap_or_else(|| panic!("the agents scene"));
    make(&mut s);
    let (s, _net) = testing::online_as(s, teams_rune::Role::Live);
    let mut rt = testing::runtime(s);
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    settle(&mut rt);
    assert!(rt.find("mcp-owner-note").is_none());
    assert!(rt.find("row-mcp-address").is_none() && rt.find("mcp-not-running").is_some());
    rt.update(|s, _| s.svc.mcp.server = Some(Err("Port unavailable".into())));
    settle(&mut rt);
    assert!(rt.find("mcp-listening").is_none() && rt.find("mcp-address-copy").is_none());
    assert!(says(&rt, "mcp-not-running").iter().any(|line| line == "Port unavailable"));
    tap(&mut rt, "mcp-error-copy");
    assert_eq!(clipboard.text().as_deref().map(String::as_str), Some("Port unavailable"));
    rt.update(|s, _| s.ui.settings.agents = teams_rune::Agents::Listed(Vec::new()));
    settle(&mut rt);
    let none = says(&rt, "agents-none");
    assert_eq!(none.first().map(String::as_str), Some("No agents connected yet"));
    assert_eq!(element(&rt, "agents-none").role, "status");
    assert!(!none.join(" ").contains("address above"));
}

#[test]
fn m18_the_palette_finds_people_of_other_organisations_and_names_their_organisation() {
    use teams_core::api::models::{Person, Profile};
    let profile = |name: &str, email: &str, organisation: Option<&str>| Profile { name: name.into(), email: Some(email.into()), organisation: organisation.map(str::to_owned), ..Default::default() };
    let mut rt = scene("chat");
    rt.update(|s, _| {
        // What the directory answered of two people already in chats
        // here: one of a partner company, one a colleague.
        s.m.write().cards.note_profile("fx-out-robin", profile("Rowan Vance", "rowan.vance@partner.example", Some("Partner Ltd")));
        s.m.write().cards.note_profile("fx-in-robin", profile("Rowan Vance", "rowan.vance@home.example", None));
        s.open_search();
        s.ui.palette.field = rune::TextEdit::new("rowan van");
        s.ui.palette.field.focused = true;
    });
    settle(&mut rt);
    let people = |rt: &Runtime<Teams>| rt.state.palette_groups().into_iter().find(|g| g.label == "People").map(|g| g.items).unwrap_or_default();
    // By name, with no answer from the search at all: the outside
    // account, its organisation after its address. A colleague is the
    // search's to answer for.
    let found = people(&rt);
    assert_eq!(found.iter().map(|i| i.key.as_str()).collect::<Vec<_>>(), ["sr-p-fx-out-robin"]);
    assert_eq!(found[0].subtitle.as_deref(), Some("rowan.vance@partner.example · Partner Ltd"));
    assert!(rt.find("sr-p-fx-out-robin").is_some(), "drawn in the list");

    // An address: whoever its own organisation says has it heads the
    // list in place of the tenant's guest for it, and is remembered.
    rt.update(|s, _| {
        s.ui.palette.field = rune::TextEdit::new("dana@partner.example");
        let guest = Person { object_id: "fx-guest-dana".into(), display_name: "Dana Reyes (Guest)".into(), email: Some("dana@partner.example".into()) };
        let own = ("fx-out-dana".to_owned(), profile("Dana Reyes", "dana@partner.example", Some("Partner Ltd")));
        assert!(s.on_people_answer("dana@partner.example", Ok((vec![guest], vec![own]))));
    });
    settle(&mut rt);
    let found = people(&rt);
    assert_eq!(found.iter().map(|i| i.key.as_str()).collect::<Vec<_>>(), ["sr-p-fx-out-dana", "sr-p-fx-guest-dana"]);
    assert_eq!(found[0].subtitle.as_deref(), Some("dana@partner.example · Partner Ltd"));
    assert_eq!(found[1].subtitle.as_deref(), Some("dana@partner.example"), "a guest here has no organisation to name");
    assert_eq!(rt.state.m.read().sidebar.names.get("fx-out-dana").map(String::as_str), Some("Dana Reyes"));

    // New chat's list finds them the same way.
    rt.update(|s, _| {
        s.open_new_chat();
        s.ui.palette.field = rune::TextEdit::new("vance");
    });
    settle(&mut rt);
    assert_eq!(people(&rt).iter().map(|i| i.key.as_str()).collect::<Vec<_>>(), ["sr-p-fx-out-robin"]);
}

#[test]
fn m18_someone_of_another_organisation_is_found_by_the_chats_they_are_in() {
    // The GPUI app's own test of its matcher, held against ours.
    use teams_core::api::models::Profile;
    let person = |name: &str, email: &str, organisation: Option<&str>| Profile { name: name.into(), email: Some(email.into()), organisation: organisation.map(str::to_owned), ..Default::default() };
    let directory: std::collections::HashMap<String, Profile> = [
        ("outside", person("Rowan Vance", "rowan.vance@partner.example", Some("Partner Ltd"))),
        ("colleague", person("Rowan Vance", "rowan.vance@home.example", None)),
        ("other", person("Theo Moor", "alex@partner.example", Some("Partner Ltd"))),
        ("me", person("Robin Me", "me@elsewhere.example", Some("Elsewhere"))),
    ]
    .into_iter()
    .map(|(id, p)| (id.to_owned(), p))
    .collect();
    let found = |q: &str| teams_rune::palette::outside_people_matching(&directory, q, |id| id == "me").into_iter().map(|p| p.object_id).collect::<Vec<_>>();
    assert_eq!(found("rowan vance"), ["outside"]);
    assert_eq!(found("vance row"), ["outside"]);
    assert_eq!(found("partner.example"), ["outside", "other"]);
    assert_eq!(found("rowan moor"), Vec::<String>::new());
    assert_eq!(found("r"), Vec::<String>::new());
}

/// A secondary press in the middle of the element keyed `key`.
fn secondary_on(rt: &mut Runtime<Teams>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no element keyed {key}"));
    rt.pointer_move(x, y);
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    settle(rt);
}

#[test]
fn k1_an_events_delete_asks_again_and_a_meeting_with_people_is_canceled_by_name() {
    use teams_rune::Layer;
    // An appointment of one's own: Delete event, armed by the first
    // press with what it does said under it.
    let mut rt = scene("calendar-week");
    secondary_on(&mut rt, "evb-fx-ev-pairing");
    assert_eq!(texts_in(&rt, "ev-menu-delete"), ["Delete event"]);
    assert!(rt.find("ev-menu-consequence").is_none());
    tap(&mut rt, "ev-menu-delete");
    settle(&mut rt);
    assert_eq!(rt.state.ui.layers.top(), Some(Layer::EventMenu), "the first press only asks");
    assert_eq!(texts_in(&rt, "ev-menu-delete"), ["Delete it? Click again"]);
    assert_eq!(element(&rt, "ev-menu-consequence").text.as_deref(), Some("It is taken off your calendar. It can't be undone here."));
    assert!(rt.state.m.read().calendar.events.iter().any(|e| e.id == "fx-ev-pairing"));
    assert!(rt.state.notice_text().is_none(), "nothing asked of the service yet");
    teams_rune::testing::at_rest(&mut rt, 4.1);
    assert_eq!(texts_in(&rt, "ev-menu-delete"), ["Delete event"]);
    assert!(rt.find("ev-menu-consequence").is_none());
    tap(&mut rt, "ev-menu-delete");
    settle(&mut rt);
    assert!(rt.find("ev-menu-consequence").is_some());
    // Escape puts it away unarmed.
    press(&mut rt, Key::Escape, Mods::default());
    settle(&mut rt);
    secondary_on(&mut rt, "evb-fx-ev-pairing");
    assert_eq!(texts_in(&rt, "ev-menu-delete"), ["Delete event"], "opened afresh, it asks afresh");
    // A meeting with people invited is canceled for them all, and says so.
    press(&mut rt, Key::Escape, Mods::default());
    rt.update(|s, _| {
        if let Some(e) = s.m.write().calendar.events.iter_mut().find(|e| e.id == "fx-ev-pairing") {
            e.online = true;
        }
    });
    settle(&mut rt);
    secondary_on(&mut rt, "evb-fx-ev-pairing");
    assert_eq!(texts_in(&rt, "ev-menu-delete"), ["Cancel meeting…"]);
    tap(&mut rt, "ev-menu-delete");
    settle(&mut rt);
    assert_eq!(texts_in(&rt, "ev-menu-delete"), ["Cancel it for everyone? Click again"]);
    assert!(element(&rt, "ev-menu-consequence").text.unwrap_or_default().starts_with("Everyone invited is told the meeting is canceled"));
    tap(&mut rt, "ev-menu-delete");
    settle(&mut rt);
    assert_eq!(rt.state.ui.layers.top(), None);
    assert!(rt.state.notice_text().unwrap_or_default().starts_with("Deleting an event wasn't sent"), "held offline: {:?}", rt.state.notice_text());
}

#[test]
fn k2_delete_on_the_focused_event_asks_once_then_does_it() {
    let mut rt = scene("calendar-week");
    rt.update(|s, _| s.ui.cal.focus = Some("fx-ev-pairing".to_owned()));
    settle(&mut rt);
    press(&mut rt, Key::Delete, Mods::default());
    settle(&mut rt);
    let asked = rt.state.notice_text().unwrap_or_default().to_owned();
    assert!(asked.starts_with("Press Delete again to delete \u{201c}Pairing\u{201d}."), "{asked}");
    rt.update(|s, _| s.m.write().prefs.streamer_mode = true);
    settle(&mut rt);
    let shown = says(&rt, "notice").join(" ");
    assert!(shown.contains("delete this event") && !shown.contains("Pairing"), "{shown}");
    assert!(rt.state.m.read().calendar.events.iter().any(|e| e.id == "fx-ev-pairing"));
    press(&mut rt, Key::Delete, Mods::default());
    settle(&mut rt);
    assert!(rt.state.notice_text().unwrap_or_default().starts_with("Deleting an event wasn't sent"), "the second press does it (held offline): {:?}", rt.state.notice_text());
    assert_eq!(rt.state.ui.cal.focus, None);
    // Someone else's meeting isn't ours to delete, and says so.
    rt.update(|s, _| s.ui.cal.focus = Some("fx-ev-customer".to_owned()));
    press(&mut rt, Key::Backspace, Mods::default());
    settle(&mut rt);
    assert_eq!(rt.state.notice_text(), Some("\u{201c}Customer call\u{201d} isn't yours to delete: only its organizer can."));
}

/// The calendar's week with `id`'s dialog open, `change` made to the
/// event first.
fn event_dialog(id: &'static str, change: fn(&mut teams_model::EventVm)) -> Runtime<Teams> {
    let mut rt = scene("calendar-week");
    rt.update(move |s, _| {
        let found = {
            let mut m = s.m.write();
            m.calendar.events.iter_mut().find(|e| e.id == id).map(|e| {
                change(e);
                e.clone()
            })
        };
        if let Some(e) = found {
            s.open_event(e);
        }
    });
    settle(&mut rt);
    rt
}

#[test]
fn k3_k4_the_event_dialog_says_how_you_answered_and_asks_nothing_of_one_that_is_over() {
    // An invitation still to answer, not yet begun: said, with the three
    // answers and Join.
    let rt = event_dialog("fx-ev-customer", |e| {
        e.response = Some("NotResponded".into());
        e.start = e.start.map(|at| at + chrono::Duration::days(1));
        e.end = e.end.map(|at| at + chrono::Duration::days(1));
    });
    assert_eq!(element(&rt, "ev-dlg-answer").text.as_deref(), Some("Not answered"));
    for key in ["ev-dlg-rsvp-Accept", "ev-dlg-rsvp-Tentative", "ev-dlg-rsvp-Decline", "ev-dlg-join"] {
        assert!(rt.find(key).is_some(), "{key}");
    }
    let when = element(&rt, "ev-dlg-when").text.unwrap_or_default();
    assert!(!when.starts_with("Ended") && !when.starts_with("Canceled"), "{when}");
    assert_eq!(element(&rt, "ev-dlg-chat").label.as_deref(), Some("Open chat"), "K7: named for what it does");

    // Over: what you answered is said, and there is nothing to answer or join.
    let rt = event_dialog("fx-ev-customer", |e| {
        e.response = Some("Accepted".into());
        e.start = e.start.map(|at| at - chrono::Duration::days(2));
        e.end = e.end.map(|at| at - chrono::Duration::days(2));
    });
    assert_eq!(element(&rt, "ev-dlg-answer").text.as_deref(), Some("You accepted"));
    for key in ["ev-dlg-rsvp-Accept", "ev-dlg-rsvp-Tentative", "ev-dlg-rsvp-Decline", "ev-dlg-join"] {
        assert!(rt.find(key).is_none(), "{key} on a meeting that has ended");
    }
    assert!(element(&rt, "ev-dlg-when").text.unwrap_or_default().starts_with("Ended · "), "K8");
    assert!(rt.find("ev-dlg-copy").is_some(), "its link can still be copied");

    // Canceled, whenever it was to be: said in place of the answer.
    let rt = event_dialog("fx-ev-customer", |e| {
        e.cancelled = true;
        e.start = e.start.map(|at| at + chrono::Duration::days(1));
        e.end = e.end.map(|at| at + chrono::Duration::days(1));
    });
    assert_eq!(element(&rt, "ev-dlg-answer").text.as_deref(), Some("This meeting was canceled"));
    assert!(rt.find("ev-dlg-rsvp-Accept").is_none() && rt.find("ev-dlg-join").is_none());
    assert!(element(&rt, "ev-dlg-when").text.unwrap_or_default().starts_with("Canceled · "));
}

#[test]
fn k5_k6_the_event_dialog_says_what_a_series_answer_is_for_and_what_it_runs_into() {
    use teams_rune::calendar::event::{answer_words, sharing_its_time};
    // The customer call shares its time with Office hours and the
    // Interview; cancel the interview, and make the call one of a series.
    let mut rt = scene("calendar-week");
    rt.update(|s, _| {
        let found = {
            let mut m = s.m.write();
            for e in m.calendar.events.iter_mut() {
                match e.id.as_str() {
                    "fx-ev-interview" => {
                        e.cancelled = true;
                        e.subject = "Canceled: Interview".into();
                    }
                    "fx-ev-customer" => {
                        e.series = true;
                        e.start = e.start.map(|at| at + chrono::Duration::days(7));
                        e.end = e.end.map(|at| at + chrono::Duration::days(7));
                    }
                    "fx-ev-office" => {
                        e.start = e.start.map(|at| at + chrono::Duration::days(7));
                        e.end = e.end.map(|at| at + chrono::Duration::days(7));
                    }
                    _ => {}
                }
            }
            let call = m.calendar.events.iter().find(|e| e.id == "fx-ev-customer").cloned();
            let mut interview = m.calendar.events.iter().find(|e| e.id == "fx-ev-interview").cloned();
            if let (Some(i), Some(slot)) = (interview.as_mut(), m.calendar.events.iter_mut().find(|e| e.id == "fx-ev-interview")) {
                i.start = i.start.map(|at| at + chrono::Duration::days(7));
                i.end = i.end.map(|at| at + chrono::Duration::days(7));
                *slot = i.clone();
            }
            call
        };
        if let Some(e) = found {
            s.open_event(e);
        }
    });
    settle(&mut rt);
    assert_eq!(element(&rt, "ev-dlg-series-note").text.as_deref(), Some("This meeting repeats. Your answer here is for this occurrence."));
    let conflict = texts_in(&rt, "ev-dlg-conflict");
    assert_eq!(conflict.first().map(String::as_str), Some("Conflicts with another meeting"));
    assert!(conflict.iter().any(|t| t == "Office hours"), "{conflict:?}");
    assert!(!conflict.iter().any(|t| t.contains("Interview")), "a canceled one is no conflict");
    assert_eq!(texts_in(&rt, "ev-dlg-called-off-0"), ["Also at this time, canceled: Interview"]);
    // Each is a way to that meeting.
    tap(&mut rt, "ev-dlg-overlap-0");
    settle(&mut rt);
    assert_eq!(rt.state.ui.layers.event_modal.as_ref().map(|m| m.event.id.as_str()), Some("fx-ev-office"));

    // The pure halves.
    let model = rt.state.m.read();
    let call = model.calendar.events.iter().find(|e| e.id == "fx-ev-customer").unwrap_or_else(|| panic!("the call"));
    let (on, off) = sharing_its_time(call, &model.calendar.events);
    assert_eq!(on.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["fx-ev-office"]);
    assert_eq!(off.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["fx-ev-interview"]);
    let mut e = call.clone();
    e.response = Some("TentativelyAccepted".into());
    assert_eq!(answer_words(&e), "You answered tentative");
    e.response = Some("Declined".into());
    assert_eq!(answer_words(&e), "You declined");
}

#[test]
fn k11_a_months_date_opens_its_day() {
    use teams_model::calendar::CalView;
    let mut rt = scene("calendar-month");
    assert_eq!(rt.state.ui.cal.view, CalView::Month);
    let day = rt.state.ui.cal.today() + chrono::Duration::days(1);
    let key = format!("cal-mday-{day}");
    over(&mut rt, &key);
    assert!(element(&rt, &key).hover > 0.0, "lit under the pointer");
    assert_eq!(rt.cursor(), rune::Cursor::Pointer);
    tap(&mut rt, &key);
    settle(&mut rt);
    assert_eq!((rt.state.ui.cal.view, rt.state.ui.cal.anchor), (CalView::Day, day));
}

#[test]
fn k16_find_in_calendar_says_what_to_type_and_what_it_looked_through() {
    let mut rt = scene("calendar-week");
    rt.update(|s, _| s.open_calendar_find());
    settle(&mut rt);
    let scope = |rt: &Runtime<Teams>| element(rt, "calendar-find-scope").text.unwrap_or_default();
    assert!(scope(&rt).starts_with("Type a date to go to it (nov 20, 11/20, friday, tomorrow), or part of a meeting's name"), "{}", scope(&rt));
    press(&mut rt, Key::Text("p".into()), Mods::default());
    settle(&mut rt);
    assert_eq!(scope(&rt), "Only the weeks loaded so far are searched for a single letter.");
}
