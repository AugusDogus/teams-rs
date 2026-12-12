//! The composer's emoji drawn as Teams' pictures, as the GPUI app's box
//! draws them (`rich_composer.rs`): with formatting shown, each catalog
//! emoji (with or without its variation selector; the emoticon picked for
//! it first) keeps its character, laid out and edited as text and drawn
//! clear, its picture over it, as wide as its advance and centred on its
//! line, in the frame each edit shows, after a wrap and while the box
//! scrolls; over the selection and under the caret, a person's card open
//! or not; a clear gap until its art comes, which a new catalog asks for
//! with no edit; animated in view; Backspace takes an emoji whole, copy
//! and send give its character; a plain box draws characters. Offline on
//! the fixtures, the art fed in by hand.

use rune::{Ime, Key, KeyEvent, Mods, Runtime};
use teams_rune::testing::{self, DESIGN_REVIEW, art, element, fixture_me, fixtures, press, settle};
use teams_rune::{Pane, Pic, Teams};

/// rune's image paint (`render::KIND_IMAGE`), the emoji font's glyphs
/// among them.
const IMAGE: f32 = 7.0;
/// rune's plain rect paint (`render::KIND_RECT`).
const RECT: f32 = 0.0;
/// The box's line (`look::BODY`, 14 on 21).
const LINE: f32 = 21.0;
const SHIFT: Mods = Mods { shift: true, cmd: false, alt: false, ctrl: false, logo: false };
const CMD: Mods = Mods { shift: false, cmd: true, alt: false, ctrl: false, logo: false };

/// The design review signed in, its box focused and holding `text`, the
/// art of laugh, heart, hi (the wave), launch (the rocket) and yes (a
/// like's still) come.
fn boxed(text: &str) -> Runtime<Teams> {
    let mut s = fixtures();
    s.m.write().me = fixture_me();
    s.open(Pane::Main, DESIGN_REVIEW, None);
    s.focus_composer(Pane::Main);
    for (i, key) in ["laugh", "heart", "hi", "launch", "yes", "rainbowheart2"].iter().enumerate() {
        s.on_picture(&Pic::Emoji((*key).to_owned()), Ok(Some(art::emoji_hued(i as f32 / 6.0, 40))));
    }
    s.m.read().media.wait_decoding();
    s.take_decoded_pictures();
    s.composer_mut(Pane::Main).set_text(text);
    s.restyle_composer(Pane::Main);
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    rt
}

fn typed(rt: &mut Runtime<Teams>, text: &str) {
    for c in text.chars() {
        press(rt, Key::Text(c.to_string()), Mods::default());
    }
}

fn caret_to(rt: &mut Runtime<Teams>, at: usize) {
    rt.update(move |s, _| s.composer_mut(Pane::Main).edit.set_caret(at));
    settle(rt);
}

/// The main box's pictures, in order, as drawn (after scrolling).
fn pictures(rt: &Runtime<Teams>) -> Vec<[f32; 4]> {
    let mut out: Vec<(usize, [f32; 4])> = rt
        .elements()
        .into_iter()
        .filter(|e| e.path.contains("pane-main-composer-art/"))
        .filter_map(|e| Some((e.key.as_deref()?.strip_prefix("emoji-")?.parse::<usize>().ok()?, e.rect)))
        .collect();
    out.sort_by_key(|(n, _)| *n);
    out.into_iter().map(|(_, r)| r).collect()
}

/// The box's `n`th emoji's character box, as drawn: its clear highlight.
fn glyph_box(rt: &Runtime<Teams>, n: usize) -> [f32; 4] {
    element(rt, &format!("pane-main-composer-emoji-{n}")).rect
}

/// The field's top, as drawn.
fn field_top(rt: &Runtime<Teams>) -> f32 {
    rt.elements().into_iter().find(|e| e.key.as_deref() == Some("composer-input") && e.path.contains("pane-main")).map(|e| e.rect[1]).unwrap_or_else(|| panic!("no box"))
}

/// Every picture over its character: as wide as the character's advance
/// (at most the line), centred across it and on its line.
fn assert_over_their_characters(rt: &Runtime<Teams>, what: &str) {
    let pics = pictures(rt);
    assert!(!pics.is_empty(), "{what}: no pictures");
    let top = field_top(rt);
    for (n, p) in pics.iter().enumerate() {
        let g = glyph_box(rt, n);
        let side = g[2].min(LINE);
        let row = ((g[1] + g[3] / 2.0 - top) / LINE).floor();
        let line_mid = top + row * LINE + LINE / 2.0;
        assert!((p[2] - side).abs() < 0.6 && (p[3] - side).abs() < 0.6, "{what}: picture {n} {p:?} for its character {g:?}");
        assert!((p[0] + p[2] / 2.0 - (g[0] + g[2] / 2.0)).abs() < 0.6, "{what}: picture {n} {p:?} across its character {g:?}");
        assert!((p[1] + p[3] / 2.0 - line_mid).abs() < 0.6, "{what}: picture {n} {p:?} on its line (middle {line_mid})");
    }
}

/// The emoji font's glyph paints inside the box, the pictures aside: each
/// is clear while its picture is drawn.
fn glyph_alphas(rt: &Runtime<Teams>) -> Vec<f32> {
    let b = element(rt, "composer-box").rect;
    let pics = pictures(rt);
    let a_picture = |r: [f32; 4]| pics.iter().any(|p| (p[0] - r[0]).abs() < 0.6 && (p[1] - r[1]).abs() < 0.6 && (p[2] - r[2]).abs() < 0.6);
    rt.instances
        .iter()
        .filter(|i| i.params[1] == IMAGE && i.rect[2] > 12.0 && i.rect[2] < 19.0 && i.rect[0] >= b[0] && i.rect[0] < b[0] + b[2] && i.rect[1] >= b[1] && i.rect[1] < b[1] + b[3])
        .filter(|i| !a_picture(i.rect))
        .map(|i| i.fill[3])
        .collect()
}

#[test]
fn emoji_in_the_box_are_their_pictures_over_their_clear_characters() {
    let rt = boxed("Ship it 🚀 thanks 😆😆 and ❤\u{fe0f} or ❤ 👋");
    let keys: Vec<String> = rt.state.box_emoji(Pane::Main).into_iter().map(|e| e.key).collect();
    assert_eq!(keys, ["launch", "laugh", "laugh", "heart", "heart", "hi"], "the catalog's glyphs, the heart with and without its selector");
    assert_eq!(pictures(&rt).len(), 6);
    assert_over_their_characters(&rt, "as drawn");
    // Two in a row touch, as their characters do.
    let p = pictures(&rt);
    assert!((p[2][0] - (p[1][0] + p[1][2])).abs() < 1.5, "{:?} then {:?}", p[1], p[2]);
    // Every character the emoji font draws is clear under its picture.
    let alphas = glyph_alphas(&rt);
    assert!(!alphas.is_empty() && alphas.iter().all(|a| *a == 0.0), "{alphas:?}");
    // The text is the box's own, emoji and all.
    assert_eq!(rt.state.composer(Pane::Main).edit.text, "Ship it 🚀 thanks 😆😆 and ❤\u{fe0f} or ❤ 👋");
}

#[test]
fn typing_before_them_moves_their_pictures_in_the_same_frame() {
    let mut rt = boxed("😆 then 🚀");
    let before = pictures(&rt);
    caret_to(&mut rt, 0);
    // One keystroke, one frame.
    press(&mut rt, Key::Text("w".into()), Mods::default());
    let after = pictures(&rt);
    assert!(after[0][0] > before[0][0] + 5.0 && after[1][0] > before[1][0] + 5.0, "{before:?} then {after:?}");
    assert_over_their_characters(&rt, "the frame of the keystroke");
    typed(&mut rt, "ait for it ");
    assert_over_their_characters(&rt, "after more typing");
}

#[test]
fn a_wrapped_line_carries_its_pictures_to_the_next_line() {
    let words = "word ".repeat(60);
    let mut rt = boxed(&format!("😆 {words}🚀 {words}👋"));
    assert_over_their_characters(&rt, "wrapped");
    let (p, top) = (pictures(&rt), field_top(&rt));
    let rows: Vec<f32> = p.iter().map(|r| ((r[1] - top) / LINE).floor()).collect();
    assert!(rows[0] == 0.0 && rows[1] > rows[0] && rows[2] > rows[1], "on later lines: {rows:?}");
    // Narrower, the lines break again and the pictures follow.
    rt.set_viewport((900.0, 760.0), 1.0);
    settle(&mut rt);
    assert_over_their_characters(&rt, "rewrapped narrower");
}

#[test]
fn the_pictures_scroll_with_the_text() {
    let lines: Vec<String> = (0..14).map(|i| if i % 4 == 0 { format!("line {i} 😆") } else { format!("line {i}") }).collect();
    let mut rt = boxed(&lines.join("\n"));
    // The box shows eight lines and scrolls to the caret at its end.
    press(&mut rt, Key::Text("!".into()), Mods::default());
    settle(&mut rt);
    let scrolled = pictures(&rt);
    assert_over_their_characters(&rt, "scrolled to the end");
    let viewport = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("scroll") && e.path.contains("pane-main") && e.path.contains("composer-box")).map(|e| e.rect).unwrap_or_else(|| panic!("no viewport"));
    assert!((viewport[3] - 8.0 * LINE).abs() < 1.0, "eight lines tall: {viewport:?}");
    assert!(scrolled[0][1] + scrolled[0][3] < viewport[1], "the first line's picture is scrolled out above: {:?} {viewport:?}", scrolled[0]);
    // Back up by the wheel.
    let (x, y) = (viewport[0] + 40.0, viewport[1] + 40.0);
    rt.pointer_move(x, y);
    rt.wheel(x, y, 2.0 * LINE);
    settle(&mut rt);
    let up = pictures(&rt);
    for (a, b) in scrolled.iter().zip(&up) {
        assert!((b[1] - a[1] - 2.0 * LINE).abs() < 0.6 && (b[0] - a[0]).abs() < 0.1, "each down two lines: {a:?} then {b:?}");
    }
    assert_over_their_characters(&rt, "wheeled back two lines");
}

#[test]
fn backspace_takes_one_emoji_whole_and_its_picture_with_it() {
    let mut rt = boxed("ok 😆😆❤\u{fe0f}");
    assert_eq!(pictures(&rt).len(), 3);
    press(&mut rt, Key::Backspace, Mods::default());
    assert_eq!(rt.state.composer(Pane::Main).edit.text, "ok 😆😆", "the heart and its selector, one emoji");
    assert_eq!(pictures(&rt).len(), 2);
    press(&mut rt, Key::Backspace, Mods::default());
    assert_eq!(rt.state.composer(Pane::Main).edit.text, "ok 😆");
    assert_eq!(pictures(&rt).len(), 1);
    assert_over_their_characters(&rt, "after Backspace");
    // The arrows step over an emoji as one character, and undo brings
    // what Backspace took back with its picture.
    press(&mut rt, Key::Left, Mods::default());
    assert_eq!(rt.state.composer(Pane::Main).edit.focus, 3, "before the laugh");
    press(&mut rt, Key::Right, Mods::default());
    assert_eq!(rt.state.composer(Pane::Main).edit.focus, 7, "after it");
    press(&mut rt, Key::Command('z'), CMD);
    settle(&mut rt);
    assert_eq!(rt.state.composer(Pane::Main).edit.text, "ok 😆😆❤\u{fe0f}", "undo restores the two consecutive deletes as one group");
    assert_eq!(pictures(&rt).len(), 3);
}

#[test]
fn copy_gives_the_emoji_characters() {
    let mut rt = boxed("thanks 😆 and ❤\u{fe0f}");
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    rt.key(KeyEvent { key: Key::Command('a'), mods: CMD });
    rt.frame(1.0 / 60.0);
    rt.key(KeyEvent { key: Key::Command('c'), mods: CMD });
    rt.frame(1.0 / 60.0);
    assert_eq!(clipboard.text().as_deref().map(String::as_str), Some("thanks 😆 and ❤\u{fe0f}"));
}

#[test]
fn the_send_gives_the_emoji_and_the_emoticon_picked_for_it() {
    let mut rt = boxed("");
    rt.update(|s, _| {
        s.svc.offline_mode = teams_core::api::Mode::Live;
        // Picked in the emoji grid as the rainbow heart, which shares the
        // heart's glyph.
        s.insert_emoji_into_composer(Pane::Main, "rainbowheart2", "❤\u{fe0f}");
    });
    settle(&mut rt);
    typed(&mut rt, " and 😆");
    let keys: Vec<String> = rt.state.box_emoji(Pane::Main).into_iter().map(|e| e.key).collect();
    assert_eq!(keys, ["rainbowheart2", "laugh"], "the box draws the one picked");
    assert_eq!(pictures(&rt).len(), 2);
    press(&mut rt, Key::Enter, Mods::default());
    settle(&mut rt);
    let row = rt.state.m.read().panes[Pane::Main.ix()].conv.as_ref().and_then(|c| c.messages().iter().find(|m| m.pending).cloned()).unwrap_or_else(|| panic!("no pending row"));
    assert!(row.html.contains("❤\u{fe0f}") && row.html.contains("😆"), "the characters go: {}", row.html);
    match &rt.state.composer(Pane::Main).sending {
        Some(teams_rune::Sending::Message { unsent: Some(u), .. }) => {
            assert!(u.text.chars().any(teams_model::html::is_emoticon_mark), "the alternate emoticon travels with its glyph");
        }
        other => panic!("not sending: {}", other.is_some()),
    }
    assert!(pictures(&rt).is_empty(), "the box is empty");
}

#[test]
fn the_selection_is_under_the_pictures_and_the_caret_over_them() {
    let mut rt = boxed("hi 😆 there");
    caret_to(&mut rt, 3);
    let caret = element(&rt, "composer-input").caret.unwrap_or_else(|| panic!("no caret"));
    let copy = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("emoji-caret")).map(|e| e.rect).unwrap_or_else(|| panic!("no caret over the picture"));
    assert!((copy[0] - caret[0].round()).abs() < 0.01 && (copy[1] - (caret[1] + 0.1 * caret[3])).abs() < 0.6 && (copy[3] - 0.8 * caret[3]).abs() < 0.6, "rune's caret {caret:?}, drawn again at {copy:?}");
    // Painted after the picture (the field's own, at the same place, before
    // it).
    let pic = pictures(&rt)[0];
    let first = |rt: &Runtime<Teams>, r: [f32; 4], kind: f32| rt.instances.iter().position(|i| i.params[1] == kind && i.fill[3] > 0.0 && (i.rect[0] - r[0]).abs() < 0.6 && (i.rect[1] - r[1]).abs() < 0.6);
    let last = rt.instances.iter().rposition(|i| i.params[1] == RECT && i.fill[3] > 0.0 && (i.rect[0] - copy[0]).abs() < 0.6 && (i.rect[1] - copy[1]).abs() < 0.6);
    let p = first(&rt, pic, IMAGE);
    assert!(matches!((p, last), (Some(p), Some(c)) if p < c), "picture {p:?} then caret {last:?}");
    // Elsewhere the caret is the field's alone.
    caret_to(&mut rt, 0);
    assert!(rt.elements().iter().all(|e| e.key.as_deref() != Some("emoji-caret")));
    // A selection across it paints under the picture.
    let line_band = |rt: &Runtime<Teams>| {
        rt.instances.iter().position(|i| {
            i.params[1] == RECT && i.fill[3] > 0.0 && (15.0..=25.0).contains(&i.rect[3]) && i.rect[0] <= pic[0] && i.rect[0] + i.rect[2] >= pic[0] + pic[2] && i.rect[1] <= pic[1] + pic[3] / 2.0 && i.rect[1] + i.rect[3] >= pic[1] + pic[3] / 2.0
        })
    };
    assert_eq!(line_band(&rt), None, "nothing selected yet");
    rt.key(KeyEvent { key: Key::Command('a'), mods: CMD });
    rt.frame(1.0 / 60.0);
    let pic_at = first(&rt, pic, IMAGE).unwrap_or_else(|| panic!("no picture paint"));
    let selection = line_band(&rt);
    assert!(matches!(selection, Some(s) if s < pic_at), "selection {selection:?} under picture {pic_at}");
}

#[test]
fn an_ime_composition_before_them_moves_them_with_it() {
    let mut rt = boxed("😆 and 🚀");
    caret_to(&mut rt, 0);
    rt.ime(Ime::Preedit("abcdef".into(), Some((6, 6)), Vec::new()));
    rt.frame(1.0 / 60.0);
    assert_over_their_characters(&rt, "behind a composition");
    rt.ime(Ime::Commit("abcdef".into()));
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.composer(Pane::Main).edit.text, "abcdef😆 and 🚀");
    assert_over_their_characters(&rt, "the composition committed");
}

#[test]
fn a_plain_box_draws_the_characters() {
    let mut rt = boxed("thanks 😆");
    rt.update(|s, _| s.set_composer_rich_text(false));
    settle(&mut rt);
    assert!(pictures(&rt).is_empty() && rt.state.box_emoji(Pane::Main).is_empty());
    let alphas = glyph_alphas(&rt);
    assert!(!alphas.is_empty() && alphas.iter().all(|a| *a > 0.0), "{alphas:?}");
}

#[test]
fn an_emoji_without_its_art_is_a_clear_gap_until_the_art_comes() {
    let mut rt = boxed("fire 🔥");
    // The GPUI app's box draws the character clear whether or not its
    // art is had, and its picture, still loading, as nothing.
    assert!(pictures(&rt).is_empty());
    let alphas = glyph_alphas(&rt);
    assert!(!alphas.is_empty() && alphas.iter().all(|a| *a == 0.0), "the character clear before its art: {alphas:?}");
    assert!(rt.state.m.read().media.holds(&Pic::Emoji("fire".to_owned())), "its art asked for");
    rt.update(|s, _| {
        s.on_picture(&Pic::Emoji("fire".to_owned()), Ok(Some(art::emoji(40))));
    });
    rt.state.m.read().media.wait_decoding();
    rt.update(|s, _| {
        s.take_decoded_pictures();
    });
    settle(&mut rt);
    assert_eq!(pictures(&rt).len(), 1);
    assert_over_their_characters(&rt, "once its art came");
    assert!(glyph_alphas(&rt).iter().all(|a| *a == 0.0), "the character still clear under it");
}

/// The opaque rects (rune's caret, its copy) painted with their corner at
/// `r`'s, in paint order.
fn rects_at(rt: &Runtime<Teams>, r: [f32; 4]) -> Vec<usize> {
    rt.instances.iter().enumerate().filter(|(_, i)| i.params[1] == RECT && i.fill[3] > 0.0 && (i.rect[0] - r[0]).abs() < 0.6 && (i.rect[1] - r[1]).abs() < 0.6).map(|(n, _)| n).collect()
}

#[test]
fn a_persons_card_over_the_window_leaves_the_caret_over_the_picture() {
    let mut rt = boxed("hi 😆 there");
    caret_to(&mut rt, 3);
    let copy = element(&rt, "emoji-caret").rect;
    // Opened as a rest on an avatar opens it: no modal, the box keeps the
    // keyboard and rune keeps drawing its caret.
    rt.update(|s, _| s.open_profile("fx-lena", "Clara Whitmore", "chat-title"));
    settle(&mut rt);
    assert_eq!(rt.state.ui.layers.top(), Some(teams_rune::Layer::ProfileCard));
    assert!(rt.find("profile-card").is_some(), "the card is drawn");
    assert!(rt.state.composer(Pane::Main).edit.focused, "the box keeps the keyboard");
    let pic = pictures(&rt)[0];
    let picture = rt.instances.iter().position(|i| i.params[1] == IMAGE && i.fill[3] > 0.0 && (i.rect[0] - pic[0]).abs() < 0.6 && (i.rect[1] - pic[1]).abs() < 0.6);
    let carets = rects_at(&rt, copy);
    assert!(
        matches!((picture, carets.as_slice()), (Some(p), [own, .., again]) if *own < p && p < *again),
        "rune's caret under the picture and its copy over it: picture {picture:?}, carets {carets:?}"
    );
    // A modal (a message's menu) takes the keyboard: rune draws no caret
    // in the box behind it, nor is its copy drawn.
    rt.update(|s, _| {
        s.close_layer(teams_rune::Layer::ProfileCard);
        s.open_msg_menu(Pane::Main, "1793184720027", (760.0, 380.0), None);
    });
    settle(&mut rt);
    assert_eq!(rt.state.ui.layers.top(), Some(teams_rune::Layer::MsgMenu));
    assert!(rt.find("emoji-caret").is_none(), "no copy behind a modal");
    assert!(rects_at(&rt, copy).is_empty(), "nor rune's caret");
}

#[test]
fn the_services_catalog_draws_the_box_emoji_it_names_without_an_edit() {
    let mut rt = boxed("Ship it 🚀");
    assert_eq!(rt.state.box_emoji(Pane::Main).into_iter().map(|e| e.key).collect::<Vec<_>>(), ["launch"]);
    // The service's catalog names the rocket afresh.
    let catalog: teams_core::api::models::EmojiCatalog = serde_json::from_value(serde_json::json!({
        "categories": [{ "id": "objects", "title": "Objects", "emoticons": [{ "id": "rocketship", "unicode": "🚀", "shortcuts": ["(rocketship)"] }] }]
    }))
    .unwrap_or_else(|e| panic!("catalog: {e}"));
    rt.update(|s, _| {
        s.on_emoji_catalog(Ok(catalog));
    });
    settle(&mut rt);
    assert_eq!(rt.state.box_emoji(Pane::Main).into_iter().map(|e| e.key).collect::<Vec<_>>(), ["rocketship"]);
    let pic = Pic::Emoji("rocketship".to_owned());
    assert!(rt.state.m.read().media.holds(&pic), "its still asked for with nothing typed");
    assert!(!rt.state.m.write().media.anims.want_strip(&pic), "and its strip");
    rt.update(|s, _| {
        s.on_picture(&pic, Ok(Some(art::emoji(40))));
    });
    rt.state.m.read().media.wait_decoding();
    rt.update(|s, _| {
        s.take_decoded_pictures();
    });
    settle(&mut rt);
    assert_eq!(pictures(&rt).len(), 1);
    assert_over_their_characters(&rt, "drawn under the new catalog's key");
}

#[test]
fn the_box_plays_its_emojis_animation_while_its_pane_is_drawn() {
    let mut rt = boxed("😆");
    rt.update(|s, _| s.ui.focused = true);
    let pic = Pic::Emoji("laugh".to_owned());
    assert!(!rt.state.m.write().media.anims.want_strip(&pic), "its strip was asked for as it went in");
    rt.update_if(|s, _| {
        s.m.write().media.strip_fetched(&Pic::Emoji("laugh".to_owned()), Ok(art::emoji_strip(40, 6)));
        false
    });
    rt.state.m.read().media.wait_decoding();
    rt.frame(1.0 / 60.0);
    assert!(rt.state.m.read().media.anims.any_in_view());
    let first = rt.state.m.read().media.anims.frame(&pic);
    for _ in 0..6 {
        rt.frame(1.0 / 60.0);
    }
    assert_ne!(rt.state.m.read().media.anims.frame(&pic), first, "40 ms a frame");
    assert_over_their_characters(&rt, "animated");
    // Under another view it stops, and plays again back on the chat.
    rt.update(|s, _| s.view_button(teams_model::AppView::Calendar));
    settle(&mut rt);
    let held = rt.state.m.read().media.anims.frame(&pic);
    for _ in 0..12 {
        rt.frame(1.0 / 60.0);
    }
    assert_eq!(rt.state.m.read().media.anims.frame(&pic), held, "still while the chat is covered");
    rt.update(|s, _| s.view_button(teams_model::AppView::Chat));
    settle(&mut rt);
    assert!(rt.state.m.read().media.anims.any_in_view(), "in view again");
}

#[test]
fn a_new_line_keeps_every_picture_on_its_own_line() {
    let mut rt = boxed("😆");
    press(&mut rt, Key::Enter, SHIFT);
    typed(&mut rt, "🚀");
    let (p, top) = (pictures(&rt), field_top(&rt));
    assert_eq!(p.len(), 2);
    assert!(((p[1][1] - top) / LINE).floor() == 1.0, "the rocket on the second line: {p:?} from {top}");
    assert_over_their_characters(&rt, "two lines");
}

#[test]
fn a_like_waits_as_the_gpui_apps_still_then_plays_its_own_strip() {
    let mut rt = boxed("");
    rt.update(|s, _| s.insert_emoji_into_composer(Pane::Main, "like", "👍"));
    settle(&mut rt);
    // The GPUI app's box draws `emoticon_art_url`'s still, a reaction's:
    // "like" with "yes"'s frame, then its own animation.
    assert!(rt.state.m.read().media.holds(&Pic::Emoji("yes".to_owned())), "the still asked for");
    assert!(!rt.state.m.read().media.holds(&Pic::Emoji("like".to_owned())), "not the like's own frame");
    assert!(!rt.state.m.write().media.anims.want_strip(&Pic::Emoji("like".to_owned())), "its own strip asked for");
}

#[test]
fn a_press_on_a_picture_puts_the_caret_by_its_character() {
    let mut rt = boxed("hi 😆 there");
    let p = pictures(&rt)[0];
    let (x, y) = (p[0] + p[2] - 3.0, p[1] + p[3] / 2.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(&mut rt);
    assert_eq!(rt.state.composer(Pane::Main).edit.focus, 7, "after the laugh: the field takes the press");
    let (x, y) = (p[0] + 3.0, p[1] + p[3] / 2.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(&mut rt);
    assert_eq!(rt.state.composer(Pane::Main).edit.focus, 3, "before it");
}
