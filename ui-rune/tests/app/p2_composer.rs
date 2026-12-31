//! The composer as the GPUI app draws and drives it, where review found
//! the rune window's apart: the reply bar joins the box's top as one
//! shape; with glass on, the box has only the theme's own shadow and the
//! dark's hairline, where the toast floats on the whole glass (with it
//! off, the box and the toast are the Kit's), and the mention list is the
//! kit's PopupList either way; the
//! box takes no typing while a send goes out and has
//! the keyboard back when it lands; the call's chat panel has no send
//! hint; files dragged onto the window light a drop zone and stage on the
//! pane they land on; a file going up shows how far it has got on the
//! kit's Progress; Tab
//! indents; the attachment masks say what they do; a channel's roster is
//! asked for as it opens. All offline, the client's answers fed in by
//! hand.

use std::path::PathBuf;
use std::sync::atomic::Ordering;

use rune::{ElementInfo, Key, Mods, Runtime};
use teams_rune::testing::{self, DESIGN_REVIEW, art, element, fixture_me, fixtures, press, settle, tap};
use teams_rune::{Pane, Teams};

const BUILDS: &str = "19:fx-eng-builds@thread.tacv2";

fn shown(state: Teams) -> Runtime<Teams> {
    let mut rt = testing::runtime(state);
    settle(&mut rt);
    rt
}

/// The scene `name`'s window, settled, on a dark system, glass on.
fn scene(name: &str) -> Runtime<Teams> {
    scene_on(name, true)
}

fn scene_on(name: &str, system_dark: bool) -> Runtime<Teams> {
    scene_glass(name, system_dark, true)
}

fn scene_glass(name: &str, system_dark: bool, glass: bool) -> Runtime<Teams> {
    let make = testing::scenes().iter().find(|(n, _)| *n == name).map(|(_, f)| *f).unwrap_or_else(|| panic!("no scene {name}"));
    let mut s = fixtures();
    make(&mut s);
    s.m.write().prefs.glass = Some(glass);
    s.m.read().media.wait_decoding();
    s.take_decoded_pictures();
    let mut rt = testing::runtime_with(s, system_dark);
    settle(&mut rt);
    rt
}

/// The fixtures judged as the live copy, the design review open and its
/// box focused.
fn composing() -> Runtime<Teams> {
    let mut s = fixtures();
    s.svc.offline_mode = teams_core::api::Mode::Live;
    s.m.write().me = fixture_me();
    s.open(Pane::Main, DESIGN_REVIEW, None);
    s.focus_composer(Pane::Main);
    shown(s)
}

fn typed(rt: &mut Runtime<Teams>, text: &str) {
    for c in text.chars() {
        press(rt, Key::Text(c.to_string()), Mods::default());
    }
}

fn text(rt: &Runtime<Teams>) -> String {
    rt.state.composer(Pane::Main).edit.text.clone()
}

/// The texts drawn inside the element keyed `key`.
fn texts_in(rt: &Runtime<Teams>, key: &str) -> Vec<String> {
    let at = element(rt, key).path;
    rt.elements().into_iter().filter(|e| e.path.starts_with(&format!("{at}/"))).filter_map(|e| e.text).collect()
}

/// The element keyed `key` inside the pane keyed `pane`.
fn in_pane(rt: &Runtime<Teams>, pane: &str, key: &str) -> Option<ElementInfo> {
    rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key) && e.path.contains(pane))
}

fn shadows(rt: &Runtime<Teams>, key: &str) -> Vec<rune::Shadow> {
    rt.presented_pose(key).map(|p| p.shadows().to_vec()).unwrap_or_else(|| panic!("no element keyed {key}"))
}

/// A file of the test's own, under the system's temporary directory.
fn file(name: &str, bytes: &[u8]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("teams-rune-p2-{}", std::process::id()));
    let made = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(dir.join(name), bytes));
    assert!(made.is_ok(), "{made:?}");
    dir.join(name)
}

#[test]
fn the_reply_bar_joins_the_top_of_the_box_as_one_shape() {
    let rt = scene("composer");
    let (bar, box_) = (element(&rt, "compose-context"), element(&rt, "composer-box"));
    // The scene's staged picture is a banner as wide as the bar over it:
    // the bar's top corners are square to meet its sides, and the round
    // ones are the banner's (alone over the box the bar's are 16 too:
    // `parity_composer`).
    assert_eq!(bar.radius, 0.0, "its top corners under the staged banner");
    assert_eq!(box_.radius, 16.0, "the box uses the matching corner radius");
    // It runs 1 pt under the box, which is drawn over it.
    assert!((bar.rect[1] + bar.rect[3] - (box_.rect[1] + 1.0)).abs() < 0.5, "bar {:?} box {:?}", bar.rect, box_.rect);
    // Inset by the box's corner radius each side.
    let r = box_.radius;
    assert!((bar.rect[0] - box_.rect[0] - r).abs() < 0.5 && (box_.rect[0] + box_.rect[2] - bar.rect[0] - bar.rect[2] - r).abs() < 0.5);
}

#[test]
fn the_box_has_the_themes_shadow_alone_and_the_toast_the_whole_glass() {
    // The dark theme names no shadow for the box: none, and the hairline
    // of light 16 pt in from each side inside its top.
    let rt = scene("composer");
    assert!(shadows(&rt, "composer-box").is_empty(), "{:?}", shadows(&rt, "composer-box"));
    let (light, box_) = (element(&rt, "composer-highlight"), element(&rt, "composer-box"));
    assert_eq!(light.rect[3], 1.0);
    assert!((light.rect[0] - box_.rect[0] - 16.0).abs() < 0.5 && (box_.rect[0] + box_.rect[2] - light.rect[0] - light.rect[2] - 16.0).abs() < 0.5);
    // The light theme's own shadow, and no hairline.
    let rt = scene_on("composer", false);
    let box_shadows = shadows(&rt, "composer-box");
    assert_eq!(box_shadows.len(), 1, "{box_shadows:?}");
    assert_eq!((box_shadows[0].y, box_shadows[0].blur, box_shadows[0].spread, box_shadows[0].inset), (12.0, 28.0, -18.0, false));
    assert!(rt.find("composer-highlight").is_none());

    // The toast floats on the menus' glass: its drop shadow and, in the
    // dark, its hairline.
    let rt = scene("composer-failed");
    let toast = shadows(&rt, "toast");
    assert_eq!(toast.len(), 2, "{toast:?}");
    assert!(!toast[0].inset && toast[1].inset);
    assert_eq!((toast[0].y, toast[0].blur, toast[0].spread), (12.0, 32.0, -14.0));

    // Glass off (OpenCode's start): the box is the Kit's (its first layer
    // edged in its base border under its floating elevation, unblurred,
    // no hairline) and the toast floats on the Kit's floating surface.
    let rt = scene_glass("composer", true, false);
    let k = &teams_rune::look::Look::current().kit;
    let floating: Vec<rune::Shadow> = k.shadow_layers(&k.elevation.floating).collect();
    let box_ = element(&rt, "composer-box");
    assert_eq!(box_.fill, k.c.layer_01, "the box on the Kit's first layer");
    assert_eq!(shadows(&rt, "composer-box"), floating, "under the floating elevation");
    assert!(rt.find("composer-highlight").is_none());
    let rt = scene_glass("composer-failed", true, false);
    assert_eq!(shadows(&rt, "toast"), floating, "the toast: the floating elevation");
    assert_eq!(element(&rt, "toast").fill, k.c.layer_01, "the toast: the first layer");
}

#[test]
fn the_mention_list_uses_the_picker_surface_and_kits_popup_rows() {
    for glass in [true, false] {
        let rt = scene_glass("composer-picker", true, glass);
        let look = teams_rune::look::Look::current();
        let k = &look.kit;
        let key = format!("{}-content", teams_rune::composer::mentions_key(Pane::Main));
        let list = element(&rt, &key);
        if glass {
            let surface = look.theme.glass_surface();
            assert_eq!(list.fill, teams_rune::look::color(surface.surface));
            assert_eq!(list.backdrop_blur, surface.blur);
        } else {
            assert_eq!(list.fill, k.c.surface_raised);
            let md: Vec<rune::Shadow> = k.shadow_layers(&k.elevation.md).collect();
            assert_eq!(shadows(&rt, &key), md);
        }
        let rows: Vec<ElementInfo> = rt.elements().into_iter().filter(|e| e.role == "option" && e.path.starts_with(&format!("{}/", list.path))).collect();
        assert!(!rows.is_empty() && rows.iter().all(|r| r.rect[3] == 28.0), "{:?}", rows.iter().map(|r| r.rect).collect::<Vec<_>>());
        assert_eq!(rows[0].fill, k.c.hover, "glass {glass}: the chosen row lit");
        // Over the box's left edge.
        let box_ = element(&rt, "composer-box").rect;
        assert!(list.rect[1] + list.rect[3] <= box_[1] + 0.5 && (list.rect[0] - box_[0]).abs() < 1.0, "list {:?} box {box_:?}", list.rect);
    }
}

#[test]
fn the_box_takes_no_typing_while_its_send_goes_and_has_the_keyboard_back_when_it_lands() {
    let mut rt = composing();
    typed(&mut rt, "first");
    press(&mut rt, Key::Enter, Mods::default());
    settle(&mut rt);
    let field = element(&rt, "composer-input");
    assert!(field.inert, "inert while it goes");
    let look = teams_rune::look::Look::current();
    assert_eq!(field.text_color, Some(look.secondary), "dimmed");
    typed(&mut rt, "x");
    assert_eq!(text(&rt), "", "no typing reaches it");
    let id = rt.state.m.read().panes[Pane::Main.ix()].conv.as_ref().and_then(|c| c.messages().iter().find(|m| m.pending).map(|m| m.id.clone())).unwrap_or_default();
    rt.update_if(move |s, _| s.on_sent(Pane::Main, &id, Ok(DESIGN_REVIEW.to_owned())));
    settle(&mut rt);
    assert!(rt.state.composer(Pane::Main).edit.focused, "the keyboard is back");
    let field = element(&rt, "composer-input");
    assert!(!field.inert && field.text_color == Some(look.text));
    typed(&mut rt, "second");
    assert_eq!(text(&rt), "second");
}

#[test]
fn the_calls_chat_panel_has_no_send_hint() {
    let mut rt = scene("call-chat");
    rt.update(|s, _| s.composer_mut(Pane::Meeting).set_text("hello there"));
    settle(&mut rt);
    let hint = in_pane(&rt, "pane-meeting", "composer-hint").unwrap_or_else(|| panic!("no hint line in the call's chat"));
    assert!(hint_keys(&rt, &hint).is_empty() && hint.text.unwrap_or_default().is_empty(), "none beside its buttons");
    // Nor has the main pane's, with words in the box or without: the
    // GPUI app took its line out, and the send button's tip says it.
    let mut rt = composing();
    typed(&mut rt, "hi");
    let hint = element(&rt, "composer-hint");
    assert!(hint_keys(&rt, &hint).is_empty() && hint.text.unwrap_or_default().is_empty());
    let words: Vec<String> = rt.elements().into_iter().filter(|e| e.path.starts_with(&format!("{}/", hint.path)) && e.role != "group").filter_map(|e| e.text).filter(|t| t.contains(' ')).collect();
    assert!(words.is_empty());
    // Send, icon-only, shows its name as its tooltip.
    assert_eq!(testing::find_label(&rt, "button", "Send").and_then(|e| e.help).as_deref(), Some("Send (Enter) · Shift+Enter for a new line"));
}

/// The kit Keybinds in the hint line `hint`, by their labels.
fn hint_keys(rt: &Runtime<Teams>, hint: &ElementInfo) -> Vec<String> {
    rt.elements().into_iter().filter(|e| e.path.starts_with(&format!("{}/", hint.path)) && e.role == "group").filter_map(|e| e.label).collect()
}

#[test]
fn dropping_files_on_settings_leaves_the_chat_alone() {
    let mut rt = composing();
    tap(&mut rt, "open-settings");
    settle(&mut rt);
    let notes = file("settings-notes.txt", b"some notes");
    let at = rt.find("settings-search").unwrap_or_else(|| panic!("no Settings search field"));
    rt.drag_files(vec![notes.clone()], Some(at));
    settle(&mut rt);
    assert!(rt.find("drop-zone").is_none());
    rt.drop_files(vec![notes], Some(at));
    settle(&mut rt);
    assert!(rt.state.composer(Pane::Main).staged.files.is_empty());
}

#[test]
fn files_dragged_onto_a_pane_light_its_drop_zone_and_stage_where_they_land() {
    let mut rt = composing();
    let picture = file("shot.png", &art::landscape("fx-drop", 40, 20));
    let notes = file("notes.txt", b"some notes");
    assert!(rt.find("drop-zone").is_none());
    let (x, y) = rt.find("transcript").unwrap_or_default();
    rt.drag_files(vec![picture.clone(), notes.clone()], Some((x, y)));
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    assert!(rt.find("drop-zone").is_some(), "lit over the pane");
    let words = texts_in(&rt, "drop-zone");
    assert!(words.contains(&"Drop to attach".to_owned()) && words.iter().any(|line| line.starts_with("Staged on the message to ") && !line.ends_with(' ')), "{words:?}");
    let zone = element(&rt, "drop-zone");
    let look = teams_rune::look::Look::current();
    assert_eq!(zone.fill, look.accent.alpha(0.08));
    assert_eq!(zone.border_color, Some(look.accent));
    assert_eq!(element(&rt, "drop-zone-card").backdrop_blur, look.theme.glass_surface().blur);
    let pane = element(&rt, "pane-main");
    assert!((zone.rect[0] - pane.rect[0] - 10.0).abs() < 0.5 && (zone.rect[1] - pane.rect[1] - 10.0).abs() < 0.5, "10 pt in: {:?} {:?}", zone.rect, pane.rect);
    rt.drop_files(vec![picture.clone(), notes], Some((x, y)));
    rt.frame(1.0 / 60.0);
    settle(&mut rt);
    assert!(rt.find("drop-zone").is_none(), "out once dropped");
    let c = rt.state.composer(Pane::Main);
    assert_eq!((c.staged.images.len(), c.staged.files.len()), (1, 1));
    assert_eq!(c.staged.files[0].name.own, "notes.txt");
    assert_eq!(text(&rt), "[image 1]", "the picture's token at the caret");

    // Off every pane (over the sidebar) the main chat's zone lights, and
    // what drops there stages on it.
    let (sx, sy) = rt.find("sidebar-slot").unwrap_or_default();
    rt.drag_files(vec![picture.clone()], Some((sx, sy)));
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    assert!(rt.find("drop-zone").is_some(), "the main chat's, from the sidebar");
    rt.drag_files_leave();
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    assert!(rt.find("drop-zone").is_none(), "out once the drag leaves");
    rt.drop_files(vec![picture], Some((sx, sy)));
    rt.frame(1.0 / 60.0);
    settle(&mut rt);
    assert_eq!(rt.state.composer(Pane::Main).staged.images.len(), 2);
}

#[test]
fn a_file_going_up_shows_how_far_then_that_it_is_being_shared() {
    let mut rt = scene("upload");
    let id = rt.state.m.read().panes[Pane::Main.ix()].conv.as_ref().and_then(|c| c.messages().iter().find(|m| m.pending).map(|m| m.id.clone())).unwrap_or_default();
    let label = format!("upload-{id}-0");
    assert_eq!(element(&rt, &label).description.as_deref(), Some("Uploading 40%"));
    assert!(texts_in(&rt, &label).iter().any(|line| line == "Uploading 40%"));
    // rune-kit's Progress, 40% of the way along its track, saying so.
    let bar = element(&rt, &format!("upload-bar-{id}-0"));
    assert_eq!((bar.role, bar.label.as_deref()), ("progressbar", Some("Uploading 40%")));
    let in_bar = |key: &str| {
        rt.elements().into_iter().find(|e| e.path.starts_with(&format!("{}/", bar.path)) && e.key.as_deref() == Some(key)).map(|e| e.rect).unwrap_or_else(|| panic!("no {key} in the bar"))
    };
    let (track, fill) = (in_bar("track"), in_bar("fill"));
    assert!((fill[2] - track[2] * 0.4).abs() < 1.5, "the bar 40% of the way: {} of {}", fill[2], track[2]);
    // The upload moves on its own thread: the window looks again.
    let (done, total) = rt.state.composer(Pane::Main).uploads.values().next().map(|(d, t)| (d.clone(), *t)).unwrap_or_else(|| panic!("no upload"));
    done.store(total, Ordering::Relaxed);
    rt.frame(0.2);
    rt.frame(1.0 / 60.0);
    assert_eq!(element(&rt, &label).description.as_deref(), Some("Sharing"));
    assert!(texts_in(&rt, &label).iter().any(|line| line == "Sharing"));
    let sharing_bar = element(&rt, &format!("upload-bar-{id}-0"));
    assert_eq!((sharing_bar.role, sharing_bar.label.as_deref()), ("progressbar", Some("Sharing")));
    assert!(rt.find(&format!("file-dl-{id}-0")).is_none(), "nothing to save yet");
    let sent = id.clone();
    rt.update_if(move |s, _| s.on_sent(Pane::Main, &sent, Ok(DESIGN_REVIEW.to_owned())));
    assert!(rt.state.composer(Pane::Main).uploads.is_empty(), "its counters go with the send");
}

#[test]
fn switching_chats_mid_upload_preserves_the_pending_message_and_live_progress() {
    let mut rt = scene("upload");
    let id = rt.state.m.read().panes[Pane::Main.ix()]
        .conv
        .as_ref()
        .and_then(|c| c.messages().iter().find(|m| m.pending).map(|m| m.id.clone()))
        .unwrap_or_default();
    let (done, total) = rt.state.composer(Pane::Main)
        .uploads
        .values()
        .next()
        .map(|(d, t)| (d.clone(), *t))
        .unwrap_or_else(|| panic!("no upload"));
    assert!(rt.state.composer(Pane::Main).has_sending());

    // Switch to another chat while the file is still uploading.
    rt.update(|s, _| s.open(Pane::Main, BUILDS, None));
    settle(&mut rt);
    assert!(rt.state.composer(Pane::Main).sending.is_none(), "other chat composer stays unlocked");
    assert!(rt.state.composer(Pane::Main).uploads.is_empty(), "other chat has no upload bar");
    assert!(rt.state.composer(Pane::Main).has_sending(), "background upload still tracked");

    // Upload keeps advancing in the background while viewing the other chat.
    done.store(total * 3 / 4, Ordering::Relaxed);

    // Swap back to Design review before the upload completes.
    rt.update(|s, _| s.open(Pane::Main, DESIGN_REVIEW, None));
    settle(&mut rt);
    let label = format!("upload-{id}-0");
    assert!(rt.state.composer(Pane::Main).sending.is_some(), "in-flight send restored");
    assert!(!rt.state.composer(Pane::Main).uploads.is_empty(), "upload counter restored");
    assert_eq!(element(&rt, &label).description.as_deref(), Some("Uploading 75%"));
    assert!(texts_in(&rt, &label).iter().any(|line| line == "Uploading 75%"));

    let sent = id.clone();
    rt.update_if(move |s, _| s.on_sent(Pane::Main, &sent, Ok(DESIGN_REVIEW.to_owned())));
    assert!(rt.state.composer(Pane::Main).uploads.is_empty(), "counters clear after send");
    assert!(!rt.state.composer(Pane::Main).has_sending());
}

#[test]
fn background_upload_completion_and_failure_follow_their_original_chat() {
    // 1. Upload finishes while viewing another chat: returning keeps the sent
    //    row visible until the next server page settles it.
    let mut rt = scene("upload");
    let id = rt.state.m.read().panes[Pane::Main.ix()]
        .conv
        .as_ref()
        .and_then(|c| c.messages().iter().find(|m| m.pending).map(|m| m.id.clone()))
        .unwrap_or_default();
    rt.update(|s, _| s.open(Pane::Main, BUILDS, None));
    settle(&mut rt);
    let sent = id.clone();
    rt.update_if(move |s, _| s.on_sent(Pane::Main, &sent, Ok(DESIGN_REVIEW.to_owned())));
    assert!(!rt.state.composer(Pane::Main).has_sending(), "background send finished");
    rt.update(|s, _| s.open(Pane::Main, DESIGN_REVIEW, None));
    settle(&mut rt);
    assert!(rt.state.composer(Pane::Main).uploads.is_empty(), "upload finished while away");
    assert!(
        rt.state.m.read().panes[Pane::Main.ix()]
            .conv
            .as_ref()
            .is_some_and(|c| c.messages().iter().any(|m| m.id == id)),
        "pending row stays visible until server page settles it",
    );

    // 2. Upload fails while viewing another chat: other chat stays clean,
    //    and returning restores the failed row and Retry toast.
    let mut rt = scene("upload");
    let id = rt.state.m.read().panes[Pane::Main.ix()]
        .conv
        .as_ref()
        .and_then(|c| c.messages().iter().find(|m| m.pending).map(|m| m.id.clone()))
        .unwrap_or_default();
    rt.update(|s, _| s.open(Pane::Main, BUILDS, None));
    settle(&mut rt);
    let failed_id = id.clone();
    rt.update_if(move |s, _| s.on_sent(Pane::Main, &failed_id, Err(anyhow::anyhow!("network reset"))));
    assert!(rt.state.composer(Pane::Main).failed.is_none(), "failure does not attach to other chat");
    assert!(rt.state.composer(Pane::Main).has_failed(), "background failure still tracked");
    rt.update(|s, _| s.open(Pane::Main, DESIGN_REVIEW, None));
    settle(&mut rt);
    assert!(rt.state.composer(Pane::Main).failed.is_some(), "failed send restored for original chat");
    assert!(rt.state.composer(Pane::Main).toast.is_some(), "retry toast restored for original chat");
    assert!(
        rt.state.m.read().panes[Pane::Main.ix()]
            .conv
            .as_ref()
            .is_some_and(|c| c.messages().iter().any(|m| m.id == id && m.pending)),
        "failed pending row restored",
    );
}

#[test]
fn tab_indents_at_the_caret_and_keeps_the_keyboard_unless_the_picker_is_up() {
    let mut rt = composing();
    typed(&mut rt, "a");
    press(&mut rt, Key::Tab, Mods::default());
    assert_eq!(text(&rt), "a  ", "two spaces, as the GPUI app's textarea");
    assert!(rt.state.composer(Pane::Main).edit.focused, "the box keeps the keyboard");
    assert!(element(&rt, "composer-input").focused);
    typed(&mut rt, "b");
    assert_eq!(text(&rt), "a  b");
    // With the picker up, Tab puts the chosen person in.
    rt.update(|s, _| {
        s.m.write().sidebar.names.insert("fx-sam".to_owned(), "Felix Calder".to_owned());
        s.composer_mut(Pane::Main).set_text("");
    });
    typed(&mut rt, "@fe");
    assert!(rt.state.composer(Pane::Main).picker.is_some(), "the picker is up");
    press(&mut rt, Key::Tab, Mods::default());
    assert!(text(&rt).starts_with("@Felix Calder"), "{}", text(&rt));
}

#[test]
fn preview_staged_images_locally_without_changing_the_draft() {
    let mut rt = composing();
    typed(&mut rt, "Before and after ");
    for (w, h) in [(420, 280), (600, 320)] {
        let image = rune::ClipboardImage::from_png(art::landscape("fx-preview", w, h)).expect("PNG fixture");
        rt.paste_content(rune::ClipboardContent::new("").with_image(image));
    }
    rt.state.m.read().media.wait_decoding();
    settle(&mut rt);
    let draft = text(&rt);
    let fetches = rt.state.m.read().media.fetches();
    tap(&mut rt, "staged-img-1");
    settle(&mut rt);
    assert_eq!(element(&rt, "lightbox-img").rect[2..], [600.0, 320.0]);
    tap(&mut rt, "lightbox-img");
    settle(&mut rt);
    assert!(element(&rt, "lightbox-img").rect[2] > 600.0);
    press(&mut rt, Key::Escape, Mods::default());
    assert!(rt.find("lightbox").is_none());
    assert_eq!(text(&rt), draft);
    assert!(element(&rt, "composer-input").focused);
    assert_eq!(rt.state.m.read().media.fetches(), fetches);
    tap(&mut rt, "anon-img-1");
    tap(&mut rt, "rm-img-0");
    settle(&mut rt);
    assert!(rt.find("lightbox").is_none());
    assert_eq!(rt.state.composer(Pane::Main).staged.images.len(), 1);
    tap(&mut rt, "staged-img-0");
    settle(&mut rt);
    assert_eq!(element(&rt, "lightbox-img").rect[2..], [600.0, 320.0]);
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    let (x, y) = rt.find("lightbox-img").expect("preview");
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    settle(&mut rt);
    testing::tap_label(&mut rt, "menuitem", "Copy image");
    rt.state.m.read().media.wait_decoding();
    settle(&mut rt);
    assert_eq!(clipboard.content().and_then(|c| c.image().map(|i| i.size())), Some((600, 320)));
    assert_eq!(rt.state.m.read().media.fetches(), fetches);
}

#[test]
fn a_staged_attachments_mask_says_which_name_it_goes_under() {
    let mut rt = scene("composer");
    let mask = "anon-img-0";
    let help = |rt: &Runtime<Teams>| element(rt, mask).help.unwrap_or_default();
    let anonymised = rt.state.composer(Pane::Main).staged.images[0].name.anonymise;
    let (real, made_up) = ("Sent under its real name; click to make one up", "Sent under a made-up name; click to send its real name");
    assert_eq!(help(&rt), if anonymised { made_up } else { real });
    tap(&mut rt, mask);
    settle(&mut rt);
    assert_eq!(help(&rt), if anonymised { real } else { made_up });
}

#[test]
fn a_channels_roster_is_asked_for_as_it_opens() {
    let mut s = fixtures();
    s.m.write().me = fixture_me();
    let team = s.m.read().sidebar.team_of(BUILDS).unwrap().to_owned();
    s.open(Pane::Main, BUILDS, None);
    assert!(s.m.read().compose.members_asked.contains(&team), "standard channels inherit the team roster before any @ is typed");
    s.on_channel_members(&team, Ok(vec!["fx-team".into()]));
    s.learn_names([("fx-team".into(), "Clara Whitmore".into())]);
    assert_eq!(s.mention_candidates(Pane::Main).len(), 1);
    // A chat has its members already: nothing to ask.
    s.open(Pane::Main, DESIGN_REVIEW, None);
    assert!(!s.m.read().compose.members_asked.contains(DESIGN_REVIEW));
    for channel in s.m.write().sidebar.rows_of_mut(BUILDS) {
        channel.private_channel = true;
    }
    s.open(Pane::Main, BUILDS, None);
    assert!(s.m.read().compose.members_asked.contains(BUILDS), "restricted channels have their own membership");
    assert!(s.mention_candidates(Pane::Main).is_empty());
    s.m.write().sidebar.teams.clear();
    assert!(s.mention_candidates(Pane::Main).is_empty(), "a missing sidebar cannot widen the roster");
}

#[test]
fn thread_mentions_use_the_parent_roster_even_when_names_arrive_late() {
    let mut rt = shown(testing::thread());
    let team = rt.state.m.read().sidebar.team_of(testing::INCIDENTS).unwrap().to_owned();
    typed(&mut rt, "@no");
    rt.update(|s, _| {
        s.on_channel_members(&team, Ok(vec!["fx-nora".into(), "fx-me".into()]));
    });
    assert!(rt.state.composer(Pane::Thread).picker.is_none());
    rt.update(|s, _| {
        let profile = teams_core::api::models::Profile { name: "Nora Ellison".into(), ..Default::default() };
        s.on_profiles(Ok([("8:orgid:fx-nora".into(), profile)].into()));
    });
    settle(&mut rt);
    assert!(rt.find("pane-thread-mentions-content").is_some());
    press(&mut rt, Key::Tab, Mods::default());
    let reply = rt.state.composer(Pane::Thread);
    assert_eq!(reply.edit.text, "@Nora Ellison ");
    assert_eq!(reply.mentions[0].mri, "8:orgid:fx-nora");
    assert!(text(&rt).is_empty());
    rt.update(|s, _| {
        assert_eq!(s.mention_candidates(Pane::Main), [("fx-nora".to_owned(), "Nora Ellison".to_owned())]);
    });
}

#[test]
fn a_file_that_cant_be_staged_is_a_passing_toast() {
    let mut rt = composing();
    rt.update(|s, _| s.stage_files(Pane::Main, &[PathBuf::from("/nonexistent/teams-rune-p2/minutes.txt")]));
    settle(&mut rt);
    let toast = rt.state.composer(Pane::Main).toast.as_ref().map(|t| t.text.clone()).unwrap_or_default();
    assert!(toast.starts_with("Couldn't stage minutes.txt"), "{toast}");
    assert!(rt.state.composer(Pane::Main).note.is_none(), "nothing standing under the box");
    // (Thirty seconds where its words are more than a glance's, eight
    // otherwise, as the GPUI app's.)
    rt.frame(if toast.chars().count() > 80 { 30.5 } else { 8.5 });
    settle(&mut rt);
    assert!(rt.state.composer(Pane::Main).toast.is_none(), "gone after its time");
}
