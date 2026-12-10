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
    tap(&mut rt, "members-count");
    settle(&mut rt);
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
    assert!(texts_in(&rt, &card_key(DESIGN)).iter().any(|line| line == "6 sec · With Mira, Sam"));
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
    assert_eq!(faces.iter().filter_map(|e| e.text.as_deref()).collect::<Vec<_>>(), ["MH"], "Mira, and not our own face");
    let disc = standup.iter().find(|e| e.path.starts_with(&format!("{}/", picture.path)) && (e.rect[2] - 48.0).abs() < 0.5 && (e.rect[3] - 48.0).abs() < 0.5);
    assert!(disc.is_some(), "48 pt, as the GPUI app's");
    let design = under(&rt, &card_key(DESIGN));
    assert!(!design.iter().any(|e| e.text.as_deref() == Some("MH")), "a shared screen's picture stands alone");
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
    assert!(reply_is_long("Back on Monday.\nWrite to Ruth."));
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
    assert!(!rt.state.ui.settings.search.focused);
    press(&mut rt, Key::Text("/".into()), Mods::default());
    settle(&mut rt);
    assert!(rt.state.ui.settings.search.focused, "/ focuses the search");
    assert!(rt.state.ui.settings.search.text.is_empty(), "and types nothing");
    assert!(rt.find("settings-search-key").is_none(), "no hint while it has the keyboard");
    // In the field, / is a letter.
    press(&mut rt, Key::Text("a/b".into()), Mods::default());
    settle(&mut rt);
    assert_eq!(rt.state.ui.settings.search.text, "a/b");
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
fn m23_general_is_grouped_and_worded_as_the_gpui_apps_page() {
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
    // Each row's copy is the GPUI app's one line.
    for words in [
        "For new messages outside the open chat. Muted chats stay quiet.",
        "Play a sound with each notification.",
        "Formatting shows as you type (Ctrl+B, Ctrl+I, Ctrl+U).",
        "Ask before a message is deleted. Hold Shift while clicking Delete message to skip the question.",
        "Meetings and calls get their own window.",
        "Blur names and pictures while you stream or record.",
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
    let order = ["Devices", "Microphone", "Speaker", "Test microphone and speaker", "Camera", "You can choose different devices before joining each call.", "Video", "Background", "Preview", "Recording", "Record calls on this computer"];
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
    assert_eq!(rt.state.camera_choices(), ["Fixture Camera"]);
    rt.update(|s, _| s.choose_preferred_camera("Fixture Camera"));
    settle(&mut rt);
    assert_eq!(rt.state.m.read().prefs.camera_device.as_deref(), Some("Fixture Camera"));
    assert!(!rt.state.m.read().call.camera_select, "the list closed");
    assert!(!rt.state.settings_camera_on(), "a preview on the camera it began on stops");
    assert_eq!(rt.state.preferred_camera_here().as_deref(), Some("0"), "its id where it is plugged in");
    // One that is away stays listed, marked, and kept by its name.
    rt.update(|s, _| s.m.write().prefs.camera_device = Some("Fixture Old Camera".into()));
    assert_eq!(rt.state.camera_choices(), ["Fixture Camera", "Fixture Old Camera (not connected)"]);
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

    // The copy that serves, its server not up: the address with Copy, and
    // that nothing listens there.
    let mut s = testing::fixtures();
    let make = testing::scenes().iter().find(|(n, _)| *n == "settings-agents").map(|(_, f)| *f).unwrap_or_else(|| panic!("the agents scene"));
    make(&mut s);
    let (s, _net) = testing::online_as(s, teams_rune::Role::Live);
    let mut rt = testing::runtime(s);
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    settle(&mut rt);
    assert!(rt.find("mcp-owner-note").is_none());
    assert_eq!(element(&rt, "mcp-address").text.as_deref(), Some("http://127.0.0.1:7325/mcp"));
    assert_eq!(says(&rt, "mcp-listening"), ["Not listening"]);
    assert_eq!(says(&rt, "mcp-not-running"), ["Not running"]);
    tap(&mut rt, "mcp-address-copy");
    assert_eq!(clipboard.text().as_deref().map(String::as_str), Some("http://127.0.0.1:7325/mcp"));
    assert!(rt.state.m.read().prefs.mcp_server, "Copy isn't the row's switch");
    // Nobody let in yet: one empty state with its two steps.
    rt.update(|s, _| s.ui.settings.agents = teams_rune::Agents::Listed(Vec::new()));
    settle(&mut rt);
    let none = says(&rt, "agents-none");
    assert_eq!(none.first().map(String::as_str), Some("No agents connected yet"));
    assert_eq!(none.len(), 3, "{none:?}");
}
