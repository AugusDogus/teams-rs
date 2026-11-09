//! Emoji in a message's text drawn as their art, as the GPUI app's inline
//! flow draws them: a 20 pt square in the line, centred on it, the line's
//! height unchanged; several in a row each its own; a custom emoji's art by
//! its name in the tenant's list, else from the GPUI app's cache; a message
//! of emoji alone at 40 pt on 40 pt lines; each its character until its art
//! comes (or when it can't be had), the line keeping its height when it
//! does; a selection tints the pictures and copies their characters. The
//! fixtures' emoji chat (`testing::emoji_chat`), offline, its art fed in by
//! hand.

use rune::{ElementInfo, Key, KeyEvent, Mods, Runtime};
use teams_rune::html_view::TEXT;
use teams_rune::testing::{self, FX_PARROT, art, element, emoji_chat, emoji_shown, settle};
use teams_rune::{Pane, Pic, Teams};

/// Lena's wrapped paragraph: emoji in its lines, one after a link, one
/// ending it.
const LENA: &str = "1761836400000";
/// Tomas's: three in a row, then a mention and a heart; under it bold and
/// code beside emoji.
const TOMAS: &str = "1761836700000";
/// Priya's: a custom emoji, one the tenant's list lacks, and a sparkle
/// whose art never comes.
const PRIYA: &str = "1761837000000";
/// Where the markup says the GPUI app's cache keeps the art of Priya's
/// custom emoji the tenant's list lacks.
const SHIPIT_FILE: &str = "/fixtures/img/reaction-fx_shipit";
/// Ours: three emoji alone.
const ALONE: &str = "1761837600000";
/// Lena's paragraph spaced with emoji.
const AGENDA: &str = "1761837900000";
/// Tomas's: a word between two pictures with no space, then three in a
/// row, the middle one the sparkle whose art never comes.
const CONGRATS: &str = "1761838200000";
/// The emoticons the chat draws, the sparkle's aside.
const KEYS: [&str; 8] = ["wave", "party", "smile", "like", "laugh", "heart", "fire", "rocket"];
/// rune's image paint (`render::KIND_IMAGE`).
const IMAGE: f32 = 7.0;
/// rune's plain rect paint (`render::KIND_RECT`), a selection's among them.
const RECT: f32 = 0.0;

fn shown(state: Teams) -> Runtime<Teams> {
    let mut rt = testing::runtime(state);
    settle(&mut rt);
    rt
}

fn reveal(rt: &mut Runtime<Teams>, id: &str) {
    let key = format!("m-{id}");
    rt.update(move |_, tx| tx.scroll_into_view(key.clone()));
    settle(rt);
}

/// The text keyed `key` in message `id`'s row.
fn text_in(rt: &Runtime<Teams>, id: &str, key: &str) -> ElementInfo {
    let row = element(rt, &format!("m-{id}")).path;
    rt.elements()
        .into_iter()
        .find(|e| e.path.starts_with(&format!("{row}/")) && e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("no {key} in m-{id}"))
}

fn centre(r: [f32; 4]) -> (f32, f32) {
    (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0)
}

fn inside(r: [f32; 4], (x, y): (f32, f32)) -> bool {
    x >= r[0] && x <= r[0] + r[2] && y >= r[1] && y <= r[1] + r[3]
}

/// The pictures painted inside `r`, left to right, line by line, with
/// where each is in the paint order: images at least 19.5 pt each way. An
/// emoji's character in the emoji font paints as an image too, the size of
/// its glyph at the text's 14 pt (about 17 by 16).
fn pictures_in(rt: &Runtime<Teams>, r: [f32; 4]) -> Vec<(usize, [f32; 4])> {
    let mut out: Vec<(usize, [f32; 4])> = rt
        .instances
        .iter()
        .enumerate()
        .filter(|(_, i)| i.params[1] == IMAGE && i.rect[2] >= 19.5 && i.rect[3] >= 19.5 && inside(r, centre(i.rect)))
        .map(|(n, i)| (n, i.rect))
        .collect();
    out.sort_by(|a, b| (a.1[1].round(), a.1[0]).partial_cmp(&(b.1[1].round(), b.1[0])).unwrap_or(std::cmp::Ordering::Equal));
    out
}

/// Each picture's side, as `(w, h)` rounded to the half point.
fn sides(pictures: &[(usize, [f32; 4])]) -> Vec<(f32, f32)> {
    pictures.iter().map(|(_, r)| ((r[2] * 2.0).round() / 2.0, (r[3] * 2.0).round() / 2.0)).collect()
}

/// The emoji chat's art come: every emoticon's but the sparkle's.
fn feed_art(rt: &mut Runtime<Teams>) {
    rt.update(|s, _| {
        for (i, key) in KEYS.iter().enumerate() {
            s.on_picture(&Pic::Emoji((*key).to_owned()), Ok(Some(art::emoji_hued(i as f32 / 8.0, 40))));
        }
        s.on_picture(&Pic::CustomEmoji(FX_PARROT.to_owned()), Ok(Some(art::landscape("fx-parrot", 40, 40))));
    });
    rt.state.m.read().media.wait_decoding();
    rt.update(|s, _| {
        s.take_decoded_pictures();
    });
    settle(rt);
}

#[test]
fn emoji_in_a_line_are_their_art_twenty_points_square_centred_on_the_line() {
    let mut rt = shown(emoji_shown());
    reveal(&mut rt, LENA);
    let para = text_in(&rt, LENA, "b0.0").rect;
    let line = TEXT.line_px();
    let lines = (para[3] / line).round();
    assert!(lines >= 2.0 && (para[3] - lines * line).abs() < 0.5, "whole lines of the text's own height, several: {para:?}");
    let pictures = pictures_in(&rt, para);
    // Mid-line, after the link and at the message's end.
    assert_eq!(sides(&pictures), [(20.0, 20.0); 4], "{pictures:?}");
    for (_, p) in &pictures {
        let (_, cy) = centre(*p);
        let n = ((cy - para[1]) / line).floor();
        let mid = para[1] + (n + 0.5) * line;
        assert!((cy - mid).abs() <= 1.0, "centred on its line ({n}), as the GPUI app's flow centres a picture: {cy} against {mid}");
        assert!(p[0] + p[2] <= para[0] + para[2] + 0.5, "inside the text's width: {p:?} {para:?}");
    }
    // The last ends the message: on its last line.
    let (_, last) = pictures[3];
    assert!(centre(last).1 > para[1] + (lines - 1.0) * line, "{last:?} on the last line of {para:?}");
}

#[test]
fn several_in_a_row_are_each_their_own_picture_beside_marks() {
    let mut rt = shown(emoji_shown());
    reveal(&mut rt, TOMAS);
    let first = text_in(&rt, TOMAS, "b0.0").rect;
    let pictures = pictures_in(&rt, first);
    assert_eq!(sides(&pictures), [(20.0, 20.0); 4], "three laughs and the heart after the mention: {pictures:?}");
    // The three laughs side by side, touching, on one line.
    for w in pictures[..3].windows(2) {
        let (a, b) = (w[0].1, w[1].1);
        assert!((a[1] - b[1]).abs() < 0.5 && (b[0] - (a[0] + a[2])).abs() < 1.0, "{a:?} then {b:?}");
    }
    assert!((first[3] - TEXT.line_px()).abs() < 0.5, "one line, its height the text's: {first:?}");
    // In bold, and beside inline code.
    let second = text_in(&rt, TOMAS, "b0.1").rect;
    assert_eq!(sides(&pictures_in(&rt, second)), [(20.0, 20.0); 2]);

    // In streamer mode a run with a mention is drawn word by word: its
    // emoji are still their pictures.
    rt.update(|s, _| s.m.write().prefs.streamer_mode = true);
    settle(&mut rt);
    let row = element(&rt, &format!("m-{TOMAS}")).path;
    let words: Vec<[f32; 4]> = rt
        .elements()
        .into_iter()
        .filter(|e| e.path.starts_with(&format!("{row}/")) && e.key.as_deref().is_some_and(|k| k.starts_with("b0.")))
        .map(|e| e.rect)
        .collect();
    assert!(words.len() > 2, "drawn word by word: {words:?}");
    let pictures: usize = words.iter().map(|w| pictures_in(&rt, *w).len()).sum();
    assert_eq!(pictures, 6, "every picture of its text");
}

#[test]
fn a_selection_across_emoji_tints_their_pictures_and_copies_their_characters() {
    let mut s = emoji_shown();
    s.jump_to_message(Pane::Main, TOMAS);
    let mut rt = shown(s);
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    let para = text_in(&rt, TOMAS, "b0.0").rect;
    let y = para[1] + para[3] / 2.0;
    // From its first letter to past its end.
    let end = para[0] + para[2] + 20.0;
    rt.pointer_move(para[0] + 1.0, y);
    rt.pointer_down(para[0] + 1.0, y);
    rt.pointer_move(end, y);
    rt.frame(1.0 / 60.0);
    rt.pointer_up(end, y);
    rt.frame(1.0 / 60.0);
    let pictures = pictures_in(&rt, para);
    assert_eq!(pictures.len(), 4);
    // Painted over each picture, as the GPUI app paints the selection over
    // a picture in its band.
    for (n, p) in &pictures {
        let line_box = |r: [f32; 4]| (r[1] - para[1]).abs() < 1.0 && (r[3] - TEXT.line_px()).abs() < 1.0;
        let tinted = rt.instances.iter().skip(n + 1).any(|i| i.params[1] == RECT && line_box(i.rect) && inside(i.rect, centre(*p)));
        assert!(tinted, "the selection over {p:?}");
    }
    rt.key(KeyEvent { key: Key::Command('c'), mods: Mods { cmd: true, ..Mods::default() } });
    rt.frame(1.0 / 60.0);
    // The characters, as the GPUI app copies a picture's alt; nothing of
    // what keeps the pictures apart and centred.
    assert_eq!(clipboard.text().as_deref().map(String::as_str), Some("That fixed it 😆😆😆 thanks Priya Raman ❤\u{fe0f}"));
}

#[test]
fn emoji_in_one_word_are_each_their_own_picture() {
    let mut rt = shown(emoji_shown());
    reveal(&mut rt, CONGRATS);
    let para = text_in(&rt, CONGRATS, "b0.0");
    let pictures = pictures_in(&rt, para.rect);
    // The party either side of "Congrats", and the heart and the like
    // either side of the sparkle, which stays its character.
    assert_eq!(sides(&pictures), [(20.0, 20.0); 4], "{pictures:?} in {para:?}");
    for (w, between) in [(&pictures[..2], "Congrats"), (&pictures[2..], "the sparkle")] {
        let (a, b) = (w[0].1, w[1].1);
        assert!((a[1] - b[1]).abs() < 0.5 && b[0] > a[0] + a[2] + 10.0, "{between} between {a:?} and {b:?}");
    }
    assert!(para.text.as_deref().is_some_and(|t| t.contains('✨')), "{para:?}");
}

#[test]
fn an_emoji_is_its_character_until_its_art_comes_and_its_line_keeps_its_height() {
    let mut rt = shown(emoji_chat());
    reveal(&mut rt, AGENDA);
    let before = text_in(&rt, AGENDA, "b0.0");
    assert!(pictures_in(&rt, before.rect).is_empty(), "no art yet");
    assert_eq!(before.text.as_deref(), Some("Agenda 🙂 item one, item two 👍 item three, then the demo 🎉 and questions ❤\u{fe0f} and lunch 🔥 after it, back by two 👋"));
    let alone = text_in(&rt, ALONE, "b0.0").rect;
    feed_art(&mut rt);
    rt.update(|s, _| {
        s.on_picture(&Pic::Emoji("sparkles".to_owned()), Err(anyhow::anyhow!("the CDN refused it")));
    });
    settle(&mut rt);
    let after = text_in(&rt, AGENDA, "b0.0");
    assert_eq!(sides(&pictures_in(&rt, after.rect)), [(20.0, 20.0); 6]);
    assert!((after.rect[3] - before.rect[3]).abs() < 0.5, "the same lines: {:?} then {:?}", before.rect, after.rect);
    // A message of emoji alone keeps its 40 pt line: its characters waited
    // at the large emoji's size.
    assert!((alone[3] - 40.0).abs() < 0.5 && (text_in(&rt, ALONE, "b0.0").rect[3] - 40.0).abs() < 0.5, "{alone:?}");
    // One whose art couldn't be had stays its character.
    let priya = text_in(&rt, PRIYA, "b0.0");
    assert!(priya.text.as_deref().is_some_and(|t| t.contains('✨')), "{priya:?}");
    assert_eq!(pictures_in(&rt, priya.rect).len(), 1, "the parrot's art alone");
}

#[test]
fn a_custom_emoji_draws_its_art_by_its_name_in_the_tenants_list() {
    let mut rt = shown(emoji_shown());
    reveal(&mut rt, PRIYA);
    let para = text_in(&rt, PRIYA, "b0.0");
    assert_eq!(sides(&pictures_in(&rt, para.rect)), [(20.0, 20.0)], "the parrot");
    // One the list lacks is its name until the art the GPUI app's cache
    // keeps for it is read, then that art, as the GPUI app draws it.
    assert!(para.text.as_deref().is_some_and(|t| t.contains(":fx_shipit:") && t.contains(":fx_parrot:")), "{para:?}");
    rt.update(|s, _| {
        s.on_picture(&Pic::Local(SHIPIT_FILE.to_owned()), Ok(Some(art::landscape("fx-shipit", 40, 40))));
    });
    rt.state.m.read().media.wait_decoding();
    rt.update(|s, _| {
        s.take_decoded_pictures();
    });
    settle(&mut rt);
    let para = text_in(&rt, PRIYA, "b0.0");
    assert_eq!(sides(&pictures_in(&rt, para.rect)), [(20.0, 20.0); 2], "the parrot and the one the list lacks");
}

#[test]
fn emoji_alone_are_forty_points_on_one_forty_point_line() {
    let mut rt = shown(emoji_shown());
    reveal(&mut rt, ALONE);
    let para = text_in(&rt, ALONE, "b0.0").rect;
    let pictures = pictures_in(&rt, para);
    assert_eq!(sides(&pictures), [(40.0, 40.0); 3], "{pictures:?}");
    assert!((para[3] - 40.0).abs() < 0.5, "one line as tall as its pictures: {para:?}");
    for (_, p) in &pictures {
        assert!((p[1] - para[1]).abs() <= 1.0, "filling the line: {p:?} {para:?}");
    }
}

#[test]
fn the_art_of_emoji_in_text_is_asked_for_with_the_rows_pictures() {
    let rt = shown(emoji_chat());
    let media = &rt.state.m.read().media;
    for key in ["wave", "party", "laugh", "heart", "sparkles"] {
        assert!(media.holds(&Pic::Emoji(key.to_owned())), "{key}'s art asked for");
    }
    assert!(media.holds(&Pic::CustomEmoji(FX_PARROT.to_owned())), "the parrot's, by its key");
    assert!(media.holds(&Pic::Local(SHIPIT_FILE.to_owned())), "the cached file of one the list lacks");
}
