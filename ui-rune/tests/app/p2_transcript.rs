//! The transcript, its reactions, media and viewers as the GPUI app has
//! them, where review found the rune window's apart: buttons answer a
//! press; a code block's Copy says so; the jump back shows whenever the
//! list isn't at its newest; "Seen by" opens on the GPUI app's hover
//! intent; a forward's header opens a chat the sidebar doesn't list,
//! turns accent under the pointer, and a jump says when its message is
//! further back; the message menu opens from the bubble only, and its
//! emoji picker where it was; names in the lists can be selected; video
//! cards have their tooltips; a recap's title blurs the names in it in
//! streamer mode; and the thread panel slides open over Settings' Panel
//! animations. All offline.

use rune::{ElementInfo, Runtime};
use teams_rune::testing::{self, DESIGN_REVIEW, INCIDENT_POST, channel, element, fixture_me, fixtures, reacted, settle, showcase, tap};
use teams_rune::{Pane, Teams};

/// Our newest message in the design review.
const MINE_IN_REVIEW: &str = "1793184720027";
/// The showcase's message with a code block, and its forwarded one.
const CODE: &str = "1761577500000";
const FORWARDED: &str = "1761664200000";
const FIRST: &str = "1761577200000";

fn shown(state: Teams) -> Runtime<Teams> {
    let mut rt = testing::runtime(state);
    settle(&mut rt);
    rt
}

fn scene(name: &str) -> Runtime<Teams> {
    let make = testing::scenes().iter().find(|(n, _)| *n == name).map(|(_, f)| *f).unwrap_or_else(|| panic!("no scene {name}"));
    let mut s = fixtures();
    make(&mut s);
    s.m.read().media.wait_decoding();
    s.take_decoded_pictures();
    shown(s)
}

/// Frames for `seconds` of the runtime's clock.
fn wait(rt: &mut Runtime<Teams>, seconds: f64) {
    for _ in 0..(seconds * 60.0).round() as usize {
        rt.frame(1.0 / 60.0);
    }
}

fn reveal(rt: &mut Runtime<Teams>, id: &str) {
    let key = format!("m-{id}");
    rt.update(move |_, tx| tx.scroll_into_view(key.clone()));
    settle(rt);
}

/// The element keyed `key` inside message `id`'s row.
fn in_row(rt: &Runtime<Teams>, id: &str, key: &str) -> ElementInfo {
    let row = element(rt, &format!("m-{id}")).path;
    rt.elements().into_iter().find(|e| e.path.starts_with(&format!("{row}/")) && e.key.as_deref() == Some(key)).unwrap_or_else(|| panic!("no {key} in m-{id}"))
}

fn centre(r: [f32; 4]) -> (f32, f32) {
    (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0)
}

/// Hold a press on the element keyed `key`: how far its press shows.
fn held(rt: &mut Runtime<Teams>, key: &str) -> f32 {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no element keyed {key}"));
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    wait(rt, 0.2);
    let press = element(rt, key).press;
    rt.pointer_move(1.0, 1.0);
    rt.pointer_up(1.0, 1.0);
    settle(rt);
    press
}

fn secondary(rt: &mut Runtime<Teams>, (x, y): (f32, f32)) {
    rt.pointer_move(x, y);
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    rt.frame(1.0 / 60.0);
}

/// Drag a selection across `r`'s text: what it selects.
fn drag_select(rt: &mut Runtime<Teams>, key: &str) -> Option<String> {
    let r = element(rt, key).rect;
    let y = r[1] + r[3] / 2.0;
    rt.pointer_move(r[0] + 1.0, y);
    rt.pointer_down(r[0] + 1.0, y);
    rt.pointer_move(r[0] + r[2] - 1.0, y);
    rt.frame(1.0 / 60.0);
    let selected = element(rt, key).selected;
    rt.pointer_up(r[0] + r[2] - 1.0, y);
    rt.frame(1.0 / 60.0);
    selected
}

/// The design review with the others' read positions in: our newest
/// message Seen by Clara and Felix.
fn seen() -> Runtime<Teams> {
    let mut s = fixtures();
    s.m.write().me = fixture_me();
    for (who, name) in [("fx-lena", "Clara Whitmore"), ("fx-sam", "Felix Calder"), ("fx-mira", "Sloane Avery")] {
        s.m.write().sidebar.names.insert(who.to_owned(), name.to_owned());
    }
    s.open(Pane::Main, DESIGN_REVIEW, None);
    let mut rt = shown(s);
    let at: i64 = MINE_IN_REVIEW.parse().unwrap_or_default();
    rt.update_if(move |s, _| s.on_receipts(Pane::Main, DESIGN_REVIEW, Ok(vec![("8:orgid:fx-sam".to_owned(), at), ("8:orgid:fx-lena".to_owned(), at)])));
    settle(&mut rt);
    rt
}

#[test]
fn buttons_answer_a_press_as_the_gpui_apps_dim() {
    // The hover bar's.
    let mut rt = shown(reacted());
    let body = in_row(&rt, FIRST, "b0.0").rect;
    rt.pointer_move(body[0] + 4.0, body[1] + body[3] / 2.0);
    settle(&mut rt);
    assert!(held(&mut rt, "bar-rx0") > 0.0, "a hover bar button");
    // A viewer's.
    let mut rt = scene("text-viewer");
    assert!(held(&mut rt, "text-viewer-dl") > 0.0, "the text viewer's Download");
    // A post's replies pill.
    let mut rt = shown(channel());
    assert!(held(&mut rt, &format!("th-{INCIDENT_POST}")) > 0.0, "the thread pill");
}

#[cfg(feature = "calls")]
#[test]
fn the_players_buttons_answer_a_press_and_say_what_they_do() {
    // A video card's inline controls, and the full player's buttons.
    let mut rt = scene("video-inline");
    assert!(held(&mut rt, "video-play") > 0.0, "the inline play button");
    assert_eq!(element(&rt, "video-expand").help.as_deref(), Some("Open over the chat"));
    let mut rt = scene("video-over");
    assert!(held(&mut rt, "video-dl") > 0.0, "the player's Download");
}

#[test]
fn a_code_blocks_copy_says_the_code_was_copied() {
    let mut rt = shown(showcase());
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    reveal(&mut rt, CODE);
    let row = element(&rt, &format!("m-{CODE}")).path;
    let copy = rt.elements().into_iter().find(|e| e.path.starts_with(&format!("{row}/")) && e.text.as_deref() == Some("Copy")).unwrap_or_else(|| panic!("no Copy"));
    let (x, y) = centre(copy.rect);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);
    assert!(clipboard.text().is_some_and(|t| t.starts_with("fn main()")), "{:?}", clipboard.text());
    assert_eq!(rt.state.notice_text(), Some("Code copied."));
    // So does a text file card's preview.
    let mut rt = scene("file-cards");
    rt.use_clipboard(&clipboard);
    let cards: Vec<String> = rt.elements().into_iter().filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("file-"))).map(|e| e.path).collect();
    let copy = rt
        .elements()
        .into_iter()
        .find(|e| e.text.as_deref() == Some("Copy") && cards.iter().any(|c| e.path.starts_with(&format!("{c}/"))))
        .unwrap_or_else(|| panic!("no Copy on a card"));
    let (x, y) = centre(copy.rect);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.notice_text(), Some("Code copied."));
    assert!(rt.state.ui.layers.text_viewer.is_none(), "the Copy, not the card");
    assert!(drag_select(&mut rt, "f0").is_some_and(|s| !s.is_empty()), "the preview text selects");
    assert!(rt.state.ui.layers.text_viewer.is_none(), "dragging doesn't open the file");
}

#[test]
fn the_jump_back_shows_as_soon_as_the_list_leaves_its_newest() {
    let mut rt = shown(showcase());
    assert!(rt.find("jump-to-latest").is_none());
    // A nudge, far short of the old 200 pt.
    let (x, y) = rt.find("transcript").unwrap_or_default();
    rt.wheel(x, y, 40.0);
    settle(&mut rt);
    assert!(!rt.state.ui.at_bottom[0], "off its newest");
    assert!(rt.find("jump-to-latest").is_some(), "the button shows");
}

#[test]
fn seen_by_waits_for_the_pointer_to_rest_and_outlasts_it_by_the_grace() {
    let mut rt = seen();
    let (x, y) = rt.find("receipt").unwrap_or_default();
    rt.pointer_move(x, y);
    wait(&mut rt, 0.2);
    assert!(rt.find("seen-by").is_none(), "350 ms first");
    wait(&mut rt, 0.25);
    assert!(rt.find("seen-by").is_some());
    // A pass shorter than the rest opens nothing.
    rt.pointer_move(5.0, 5.0);
    wait(&mut rt, 0.15);
    assert!(rt.find("seen-by").is_none(), "gone after the grace");
    rt.pointer_move(x, y);
    wait(&mut rt, 0.2);
    rt.pointer_move(5.0, 5.0);
    wait(&mut rt, 0.4);
    assert!(rt.find("seen-by").is_none(), "a short pass");
    // Held open while the pointer is on the list, and its names can be
    // selected.
    rt.pointer_move(x, y);
    wait(&mut rt, 0.45);
    let name = element(&rt, "seen-name-fx-lena").rect;
    rt.pointer_move(name[0] + 2.0, name[1] + name[3] / 2.0);
    wait(&mut rt, 0.3);
    assert!(rt.find("seen-by").is_some(), "held open over the list");
    assert_eq!(drag_select(&mut rt, "seen-name-fx-lena").as_deref(), Some("Clara Whitmore"));
}

#[test]
fn the_names_of_who_reacted_can_be_selected() {
    let mut rt = shown(reacted());
    rt.update(|s, _| s.ui.reacts.people = Default::default());
    settle(&mut rt);
    let (x, y) = centre(element(&rt, &format!("rx-{FIRST}-like")).rect);
    rt.pointer_move(x, y);
    wait(&mut rt, 0.45);
    assert!(rt.find("reaction-people").is_some());
    settle(&mut rt);
    assert_eq!(drag_select(&mut rt, "reacted-name").as_deref(), Some("You"));
}

#[test]
fn reaction_rows_mask_their_accessible_names_in_streamer_mode() {
    let mut state = reacted();
    state.m.write().prefs.streamer_mode = true;
    let rt = shown(state);
    let list = element(&rt, "reaction-people");
    let rows: Vec<_> = rt.elements().into_iter().filter(|e| e.path.starts_with(&list.path) && e.role == "listitem").collect();
    assert_eq!(rows.len(), 3);
    for (row, name) in rows.iter().zip(["You", "Clara Whitmore", "Oliver Sterling"]) {
        assert_eq!(row.label, Some(teams_model::streamer::scramble(name)));
    }
}

fn linked_forward() -> Teams {
    let mut s = showcase();
    let elsewhere = "19:fx-elsewhere@thread.v2";
    if let Some(conv) = s.m.write().panes[0].conv.as_mut()
        && let teams_rune::History::Known(messages) = &mut conv.history
        && let Some(f) = messages.iter_mut().find(|m| m.id == FORWARDED).and_then(|m| m.forwarded.as_mut())
    {
        f.thread_id = Some(elsewhere.to_owned());
    }
    s.m.write().panes[0].rev += 1;
    s
}

#[test]
fn a_forward_can_be_opened_from_the_keyboard_without_announcing_a_hidden_name() {
    let mut s = linked_forward();
    s.m.write().prefs.streamer_mode = true;
    let mut rt = shown(s);
    reveal(&mut rt, FORWARDED);
    let header = in_row(&rt, FORWARDED, "forwarded");
    let masked = teams_model::streamer::scramble("Camille Durand");
    assert_eq!(header.label, Some(format!("Open original message from {masked}")));
    rt.update(|_, tx| tx.focus("forwarded", true));
    settle(&mut rt);
    testing::press(&mut rt, rune::Key::Enter, rune::Mods::default());
    settle(&mut rt);
    assert_eq!(rt.state.open_id(Pane::Main).as_deref(), Some("19:fx-elsewhere@thread.v2"));
}

#[test]
fn a_forwards_header_opens_an_unlisted_original_titled_by_the_forwarder_and_lights_under_the_pointer() {
    let elsewhere = "19:fx-elsewhere@thread.v2";
    let mut rt = shown(linked_forward());
    reveal(&mut rt, FORWARDED);
    let header = in_row(&rt, FORWARDED, "forwarded");
    assert!(header.focusable && header.role == "button");
    assert_eq!(header.label.as_deref(), Some("Open original message from Camille Durand"));
    // Its words: who it is from (after the Forward glyph and their face).
    let words = rt.elements().into_iter().find(|e| e.path.starts_with(&format!("{}/", header.path)) && e.key.as_deref() == Some("forwarded-name")).unwrap_or_else(|| panic!("its words"));
    let look = teams_rune::look::Look::current();
    assert_eq!(words.text_color, Some(look.secondary));
    assert!(header.rect[3] >= words.rect[3], "the hit target contains the full sender line");
    assert_eq!(header.hover, 0.0);
    let (x, y) = centre(header.rect);
    rt.pointer_move(x, y);
    wait(&mut rt, 0.3);
    // A hover group, whose words take the accent while it is hovered.
    assert!(in_row(&rt, FORWARDED, "forwarded").hover > 0.0, "hovered as a group");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(&mut rt);
    let conv = rt.state.m.read().panes[0].conv.as_ref().map(|c| (c.id.clone(), c.title.clone()));
    assert_eq!(conv, Some((elsewhere.to_owned(), "Camille Durand".to_owned())), "opened, titled with the forwarder's name");
}

#[test]
fn a_jump_to_a_message_past_the_loaded_history_says_so() {
    let mut s = showcase();
    s.jump_to_message(Pane::Main, "1700000000000");
    let rt = shown(s);
    assert!(!rt.state.jumping(Pane::Main));
    assert_eq!(rt.state.notice_text(), Some("The original message is further back than the loaded history"));
}

#[test]
fn the_message_menu_opens_from_the_bubble_alone_and_its_picker_where_it_was() {
    let mut rt = shown(showcase());
    reveal(&mut rt, FIRST);
    let avatar = centre(element(&rt, &format!("pa-{FIRST}")).rect);
    secondary(&mut rt, avatar);
    assert!(rt.state.ui.layers.msg_menu.is_none(), "not from the avatar");
    let name = centre(in_row(&rt, FIRST, "hdr").rect);
    secondary(&mut rt, name);
    assert!(rt.state.ui.layers.msg_menu.is_none(), "nor the name");
    let row = element(&rt, &format!("m-{FIRST}")).rect;
    secondary(&mut rt, (row[0] + row[2] - 30.0, row[1] + row[3] - 4.0));
    assert!(rt.state.ui.layers.msg_menu.is_none(), "nor the room beside the bubble");
    let body = in_row(&rt, FIRST, "b0.0").rect;
    let at = (body[0] + 4.0, body[1] + body[3] / 2.0);
    secondary(&mut rt, at);
    assert!(rt.state.ui.layers.msg_menu.is_some(), "from the bubble");
    settle(&mut rt);
    tap(&mut rt, "msg-menu-picker");
    settle(&mut rt);
    let picker = element(&rt, "reaction-picker").rect;
    assert!((picker[0] - at.0).abs() < 1.0 && (picker[1] - at.1 - 4.0).abs() < 1.0, "where the menu was: {picker:?} for {at:?}");
}

#[test]
fn a_video_cards_download_says_what_it_does() {
    let rt = scene("video-card");
    let dl = rt.elements().into_iter().find(|e| e.key.as_deref().is_some_and(|k| k.starts_with("file-dl-"))).unwrap_or_else(|| panic!("no download"));
    assert_eq!(dl.help.as_deref(), Some("Save to Downloads"));
}

#[test]
fn in_streamer_mode_a_recaps_title_blurs_the_names_in_it() {
    let mut rt = scene("recap");
    rt.update(|s, _| {
        s.m.write().sidebar.names.insert("fx-lena".to_owned(), "Clara Whitmore".to_owned());
        s.m.write().sidebar.rev += 1;
        if let Some(r) = s.ui.layers.recap.as_mut() {
            r.card.title = "Sync with Clara Whitmore".to_owned();
        }
        s.m.write().prefs.streamer_mode = true;
    });
    settle(&mut rt);
    let panel = element(&rt, "recap-dialog").path;
    let texts: Vec<ElementInfo> = rt.elements().into_iter().filter(|e| e.path.starts_with(&format!("{panel}/")) && e.text.is_some()).collect();
    assert!(texts.iter().all(|e| !e.text.as_deref().unwrap_or_default().contains("Clara Whitmore")), "the name never in the clear");
    assert!(texts.iter().any(|e| e.blur > 0.0 && e.text.as_deref().is_some_and(|t| t.split(' ').count() == 2)), "drawn as a name, blurred");
}

#[test]
fn the_thread_panel_slides_open_on_the_kits_disclosure_spring() {
    // The sidebar pane's spring (0.3 s), as the GPUI app's thread slides
    // as its sidebar does.
    let mut rt = shown(channel());
    let full = rt.state.ui.thread_w;
    assert_eq!(element(&rt, "thread-slot").rect[2], 0.0, "there, of no width, while no thread is open");
    let main = element(&rt, "chat-main").rect[2];
    tap(&mut rt, &format!("th-{INCIDENT_POST}"));
    wait(&mut rt, 0.05);
    let (slot, beside) = (element(&rt, "thread-slot").rect[2], element(&rt, "chat-main").rect[2]);
    assert!(slot > 0.0 && slot < full, "on its way: {slot} of {full}");
    assert!(beside < main && beside > main - full, "the channel narrowing as it comes: {beside}");
    // The header rides the panel's leading edge.
    let (header, edge) = (element(&rt, "thread-header").rect[0], element(&rt, "thread-slot").rect[0]);
    assert!((header - edge - 1.0).abs() < 1.0, "header {header} edge {edge}");
    wait(&mut rt, 0.05);
    let slot = element(&rt, "thread-slot").rect[2];
    assert!(slot < full - 0.5, "still easing in a tenth of a second in: {slot}");
    settle(&mut rt);
    assert!((element(&rt, "thread-slot").rect[2] - full).abs() < 0.5, "open");
}

#[test]
fn a_message_on_its_way_has_its_hover_bar() {
    // Judged as the live copy, so it goes (offline, it stays on its way).
    let mut s = fixtures();
    s.svc.offline_mode = teams_core::api::Mode::Live;
    s.m.write().me = fixture_me();
    s.open(Pane::Main, DESIGN_REVIEW, None);
    s.composer_mut(Pane::Main).set_text("on its way");
    assert!(s.send_now(Pane::Main));
    let mut rt = shown(s);
    let id = rt.state.m.read().panes[0].conv.as_ref().and_then(|c| c.messages().iter().find(|m| m.pending).map(|m| m.id.clone())).unwrap_or_else(|| panic!("no pending row"));
    reveal(&mut rt, &id);
    let body = in_row(&rt, &id, "b0.0").rect;
    rt.pointer_move(body[0] + 4.0, body[1] + body[3] / 2.0);
    settle(&mut rt);
    assert!(rt.find(&format!("bar-{id}")).is_some(), "its hover bar, as the GPUI app's");
}

#[cfg(feature = "calls")]
#[test]
fn an_inline_videos_slider_shows_the_volume_it_plays_at() {
    let level = |rt: &Runtime<Teams>| {
        let slider = element(rt, "video-volume");
        let fill = rt.elements().into_iter()
            .find(|e| e.path.starts_with(&format!("{}/", slider.path)) && e.key.as_deref() == Some("fill"))
            .expect("volume fill").rect[2];
        fill / slider.rect[2]
    };
    let mut s = fixtures();
    crate_scene(&mut s, "video-inline");
    s.m.write().prefs.video_volume = 0.35;
    let mut rt = shown(s);
    assert!((level(&rt) - 0.35).abs() < 0.02, "{}", level(&rt));
    assert!(rt.find("video-mute").is_some());
    rt.update(|s, _| s.set_video_volume(0.8));
    settle(&mut rt);
    assert!((level(&rt) - 0.8).abs() < 0.02, "redrawn at the new volume: {}", level(&rt));
}

/// Scene `name` made over `s`.
#[cfg(feature = "calls")]
fn crate_scene(s: &mut Teams, name: &str) {
    let make = testing::scenes().iter().find(|(n, _)| *n == name).map(|(_, f)| *f).unwrap_or_else(|| panic!("no scene {name}"));
    make(s);
    s.m.read().media.wait_decoding();
    s.take_decoded_pictures();
}
