//! Emoji in a message's text drawn as their art, as the GPUI app's inline
//! flow draws them: a 20 pt square in the line, centred on it, the line's
//! height unchanged, from the frame the markup names; several in a row
//! each its own; a custom emoji's art by its name in the tenant's list,
//! else from the GPUI app's cache, playing when it is a GIF; a message of
//! emoji alone at 40 pt on 40 pt lines; each in a blank room of its own
//! size until its art comes (and for good when it can't be had), so nothing
//! moves when it does; a line may end on either side of a picture; a
//! selection tints the pictures and copies their characters, and a double
//! or triple click on one takes it or its paragraph. The fixtures' emoji
//! chat (`testing::emoji_chat`), offline, its art fed in by hand.

use rune::{ElementInfo, Key, KeyEvent, Mods, Runtime};
use teams_rune::html_view::TEXT;
use teams_rune::testing::{self, FX_PARROT, art, element, emoji_art, emoji_chat, emoji_shown, settle};
use teams_rune::{Pane, Pic, Teams};

/// Clara's wrapped paragraph: emoji in its lines, one after a link, one
/// ending it.
const LENA: &str = "1761836400000";
/// Oliver's: three in a row, then a mention and a heart; under it bold and
/// code beside emoji.
const TOMAS: &str = "1761836700000";
/// Camille's: a custom emoji, one the tenant's list lacks, and a sparkle
/// whose art never comes.
const PRIYA: &str = "1761837000000";
/// Where the markup says the GPUI app's cache keeps the art of Camille's
/// custom emoji the tenant's list lacks.
const SHIPIT_FILE: &str = "/fixtures/img/reaction-fx_shipit";
/// Ours: three emoji alone.
const ALONE: &str = "1761837600000";
/// Clara's paragraph spaced with emoji.
const AGENDA: &str = "1761837900000";
/// Oliver's: a word between two pictures with no space, then three in a
/// row, the middle one the sparkle whose art never comes.
const CONGRATS: &str = "1761838200000";
/// The emoticons the chat draws, the sparkle's aside.
const KEYS: [&str; 8] = ["wave", "party", "smile", "like", "laugh", "heart", "fire", "rocket"];
/// rune's image paint (`render::KIND_IMAGE`).
const IMAGE: f32 = 7.0;
/// rune's plain rect paint (`render::KIND_RECT`), a selection's among them.
const RECT: f32 = 0.0;
/// rune's text glyph paint (`render::KIND_GLYPH`).
const GLYPH: f32 = 2.0;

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
        for (pic, bytes) in emoji_art(&KEYS) {
            s.on_picture(&pic, Ok(Some(bytes)));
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
    assert_eq!(clipboard.text().as_deref().map(String::as_str), Some("That fixed it 😆😆😆 thanks Camille Durand ❤\u{fe0f}"));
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

/// The text glyphs painted inside `r`, by where each is: what moves when
/// a paragraph reflows.
fn glyphs_in(rt: &Runtime<Teams>, r: [f32; 4]) -> Vec<[f32; 4]> {
    rt.instances.iter().filter(|i| i.params[1] == GLYPH && inside(r, centre(i.rect))).map(|i| i.rect).collect()
}

/// `text` without the unseen helpers the pictures are drawn with.
fn unhelped(text: &str) -> String {
    text.chars().filter(|c| !matches!(c, '\u{2060}' | '\u{200A}' | '\u{200B}')).collect()
}

#[test]
fn an_emoji_has_its_room_from_the_start_and_nothing_moves_when_its_art_comes() {
    let mut rt = shown(emoji_chat());
    reveal(&mut rt, AGENDA);
    let before = text_in(&rt, AGENDA, "b0.0");
    // A blank room, as the GPUI app's picture before it loads: nothing
    // painted there, not even the character in the emoji font.
    assert!(pictures_in(&rt, before.rect).is_empty(), "no art yet");
    let glyphs = glyphs_in(&rt, before.rect);
    let drawn = |r: [f32; 4]| rt.instances.iter().filter(|i| i.params[1] == IMAGE && i.rect[2] > 1.0 && inside(r, centre(i.rect))).count();
    assert_eq!(drawn(before.rect), 0, "no emoji font glyph in the rooms");
    assert_eq!(
        before.text.as_deref().map(unhelped).as_deref(),
        Some("Agenda 🙂 item one, item two 👍 item three, then the demo 🎉 and questions ❤\u{fe0f} and lunch 🔥 after it, back by two 👋")
    );
    let alone = text_in(&rt, ALONE, "b0.0").rect;
    let priya_before = text_in(&rt, PRIYA, "b0.0");
    let priya_glyphs = glyphs_in(&rt, priya_before.rect);
    feed_art(&mut rt);
    rt.update(|s, _| {
        s.on_picture(&Pic::EmojiFrame(teams_model::html::emoticon_asset_url("sparkles", "20_f")), Err(anyhow::anyhow!("the CDN refused it")));
    });
    settle(&mut rt);
    let after = text_in(&rt, AGENDA, "b0.0");
    assert_eq!(sides(&pictures_in(&rt, after.rect)), [(20.0, 20.0); 6]);
    // Every letter where it was: the art only filled the rooms.
    assert_eq!(after.rect, before.rect, "the same box");
    assert_eq!(glyphs_in(&rt, after.rect), glyphs, "the same letters in the same places");
    // A message of emoji alone has its 40 pt line from the start.
    assert!((alone[3] - 40.0).abs() < 0.5 && (text_in(&rt, ALONE, "b0.0").rect[3] - 40.0).abs() < 0.5, "{alone:?}");
    // One whose art couldn't be had keeps its blank room for good: nothing
    // around it moved.
    let priya = text_in(&rt, PRIYA, "b0.0");
    assert!(priya.text.as_deref().is_some_and(|t| t.contains('✨')), "{priya:?}");
    assert_eq!(pictures_in(&rt, priya.rect).len(), 1, "the parrot's art alone");
    assert_eq!((priya.rect, glyphs_in(&rt, priya.rect)), (priya_before.rect, priya_glyphs));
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
    // The frame each picture's markup names: the 20 px one in a line, the
    // 40 px one for emoji alone.
    for (key, frame) in [("wave", "20_f"), ("party", "20_f"), ("laugh", "20_f"), ("heart", "20_f"), ("sparkles", "20_f"), ("heart", "40_f"), ("like", "40_f")] {
        assert!(media.holds(&Pic::EmojiFrame(teams_model::html::emoticon_asset_url(key, frame))), "{key}'s {frame} asked for");
    }
    assert!(!media.holds(&Pic::Emoji("wave".to_owned())), "not the lone emoji's art");
    assert!(media.holds(&Pic::CustomEmoji(FX_PARROT.to_owned())), "the parrot's, by its key");
    assert!(media.holds(&Pic::Local(SHIPIT_FILE.to_owned())), "the cached file of one the list lacks");
}

/// Oliver's lone emoji.
const LONE: &str = "1761837300000";

#[test]
fn a_lone_emoji_and_a_reactions_face_are_blank_until_their_art_comes() {
    let mut s = emoji_chat();
    if let Some(conv) = s.m.write().panes[0].conv.as_mut()
        && let teams_rune::History::Known(messages) = &mut conv.history
        && let Some(m) = messages.iter_mut().find(|m| m.id == LENA)
    {
        m.reactions.push(("fire".to_owned(), 2, false));
    }
    let mut rt = shown(s);
    reveal(&mut rt, LONE);
    // The GPUI app's 40 pt slot shows its picture or nothing, never the
    // emoji font; the character stays in it, unseen, for a copy.
    let lone = text_in(&rt, LONE, "e");
    assert_eq!((lone.text.as_deref(), lone.text_color.map(|c| c.a)), (Some("😆"), Some(0.0)));
    assert!(rt.find("emoji-art").is_none(), "no art yet");
    // A reaction's face likewise (the GPUI app's `reaction_face`).
    reveal(&mut rt, LENA);
    let chip = element(&rt, &format!("rx-{LENA}-fire")).path;
    let face = rt.elements().into_iter().find(|e| e.path.starts_with(&format!("{chip}/")) && e.text.as_deref() == Some("🔥")).unwrap_or_else(|| panic!("no face in {chip}"));
    assert_eq!(face.text_color.map(|c| c.a), Some(0.0), "{face:?}");
}

#[test]
fn the_reactions_a_message_offers_have_their_art_before_its_bar_or_menu_opens() {
    // The GPUI app has the classic six's bundled pictures from the start,
    // so its hover bar and menu never show a reaction blank.
    let rt = shown(emoji_chat());
    let (top, m) = (rt.state.m.read().emoji.top(), rt.state.m.read());
    let bundled: Vec<&String> = top.iter().filter(|k| teams_rune::reactions::bundled(k).is_some()).collect();
    assert!(!bundled.is_empty(), "{top:?}");
    for key in bundled {
        assert!(m.media.picture(&Pic::Reaction(key.clone())).is_some(), "{key}'s art in hand");
    }
    // In hand as the window's state is made, before any frame.
    let s = testing::fixtures();
    for key in ["like", "heart", "laugh", "surprised", "sad", "angry"] {
        assert!(s.m.read().media.picture(&Pic::Reaction(key.to_owned())).is_some(), "{key}'s bundled art from the start");
    }
}

thread_local! {
    /// The width [`run_view`] draws its paragraph at.
    static RUN_WIDTH: std::cell::Cell<f32> = const { std::cell::Cell::new(300.0) };
}

/// Ten parties, each straight before "Congrats" and straight after the
/// word before it: a line can only end beside a picture.
fn run_html() -> String {
    let party = format!(r#"<span><img src="{}" width="20" height="20" alt="🎉"></span>"#, teams_model::html::emoticon_asset_url("party", "20_f"));
    format!("<p>{}</p>", format!("{party}Congrats").repeat(10))
}

/// [`run_html`] drawn as a message's text, [`RUN_WIDTH`] wide.
fn run_view(s: &Teams, _: &mut rune::Cx<Teams>) -> rune::El {
    let look = teams_rune::look::Look::current();
    let m = s.m.read();
    let art = teams_rune::html_view::Art { media: &m.media, custom: &m.emoji.custom };
    let mut cx = teams_rune::html_view::Ctx::new(&look, look.text, "run").emoji_art(art);
    rune::col().child(rune::col().w(RUN_WIDTH.with(|w| w.get())).child(teams_rune::html_view::piece(&run_html(), &mut cx)))
}

#[test]
fn a_line_may_end_between_a_picture_and_the_letters_beside_it() {
    // The GPUI app's flow fills a line with words and pictures, each a
    // token of its own: a line may end after a picture with letters
    // straight after it, and before one straight after letters.
    let mut seen = Vec::new();
    for width in [180.0, 210.0, 240.0, 270.0, 300.0] {
        RUN_WIDTH.with(|w| w.set(width));
        let mut s = testing::fixtures();
        for (pic, bytes) in emoji_art(&["party"]) {
            s.on_picture(&pic, Ok(Some(bytes)));
        }
        s.m.read().media.wait_decoding();
        s.take_decoded_pictures();
        let mut rt = testing::runtime_of(s, run_view);
        settle(&mut rt);
        let para = element(&rt, "run.0").rect;
        let line = TEXT.line_px();
        // Each line's pieces left to right, each a picture or a letter.
        let mut lines: Vec<Vec<(f32, bool)>> = vec![Vec::new(); ((para[3] / line).round() as usize).max(1)];
        for i in rt.instances.iter().filter(|i| inside(para, centre(i.rect))) {
            let picture = i.params[1] == IMAGE && i.rect[2] >= 19.5;
            if !picture && i.params[1] != GLYPH {
                continue;
            }
            assert!(i.rect[0] + i.rect[2] <= para[0] + para[2] + 1.0, "nothing past {width} pt: {:?} in {para:?}", i.rect);
            let n = (((centre(i.rect).1 - para[1]) / line).floor().max(0.0) as usize).min(lines.len() - 1);
            lines[n].push((i.rect[0], picture));
        }
        assert!(lines.len() > 2 && lines.iter().filter(|l| l.iter().any(|p| p.1)).count() > 2, "pictures over several lines at {width} pt");
        for l in &mut lines {
            l.sort_by(|a, b| a.0.total_cmp(&b.0));
        }
        for pair in lines.windows(2) {
            if let (Some(end), Some(start)) = (pair[0].last(), pair[1].first()) {
                seen.push((end.1, start.1));
            }
        }
    }
    assert!(seen.contains(&(true, false)), "a line ending with a picture, the letters straight after it on the next: {seen:?}");
    assert!(seen.contains(&(false, true)), "a line ending with letters, the picture straight after them on the next: {seen:?}");
}

#[test]
fn a_double_click_on_a_picture_takes_it_and_a_triple_its_paragraph() {
    let mut s = emoji_shown();
    s.jump_to_message(Pane::Main, TOMAS);
    let mut rt = shown(s);
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    let para = text_in(&rt, TOMAS, "b0.0").rect;
    let pictures = pictures_in(&rt, para);
    // The second of the three laughs, as the GPUI app takes a picture as
    // the word it is, and a triple click the whole paragraph.
    let (x, y) = centre(pictures[1].1);
    let copied = |rt: &mut Runtime<Teams>, clicks: usize| {
        rt.pointer_move(x, y);
        for _ in 0..clicks {
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(1.0 / 60.0);
        }
        rt.key(KeyEvent { key: Key::Command('c'), mods: Mods { cmd: true, ..Mods::default() } });
        rt.frame(1.0 / 60.0);
        let text = clipboard.text().map(|t| t.to_string());
        // Past the multi-click time before the next.
        for _ in 0..60 {
            rt.frame(1.0 / 60.0);
        }
        text
    };
    assert_eq!(copied(&mut rt, 2).as_deref(), Some("😆"));
    assert_eq!(copied(&mut rt, 3).as_deref(), Some("That fixed it 😆😆😆 thanks Camille Durand ❤\u{fe0f}"));
}

#[test]
fn a_custom_emoji_that_is_a_gif_plays_in_its_line_without_laying_it_out_again() {
    let mut rt = shown(emoji_shown());
    rt.update(|s, _| s.ui.focused = true);
    reveal(&mut rt, PRIYA);
    let pic = Pic::CustomEmoji(FX_PARROT.to_owned());
    assert!(rt.state.m.read().media.animation(&pic).is_none(), "a still picture stays still");
    // Its art is a GIF (the service's `imgt2_anim`): gpui plays a picture
    // with an id, as the GPUI app's inline flow gives each.
    rt.update(|s, _| {
        s.on_picture(&Pic::CustomEmoji(FX_PARROT.to_owned()), Ok(Some(art::animated_gif("fx-parrot", 40, 40, 6, 100))));
    });
    rt.state.m.read().media.wait_decoding();
    settle(&mut rt);
    assert!(rt.state.m.read().media.animation(&pic).is_some(), "its frames in");
    // Its room draws from the frames as they play, not the still.
    {
        let m = rt.state.m.read();
        let art = teams_rune::html_view::Art { media: &m.media, custom: &m.emoji.custom };
        let parrot = teams_rune::html_view::EmojiArt::Custom { name: "fx_parrot".to_owned(), file: "/fixtures/img/reaction-fx_parrot".to_owned() };
        let id = |p: Option<rune::Pixels>| p.map(|p| format!("{p:?}").split(',').next().map(str::to_owned));
        assert_eq!(id(art.pixels(&parrot)), id(m.media.animation(&pic)), "the animation's pixels");
    }
    let para = text_in(&rt, PRIYA, "b0.0").rect;
    assert_eq!(sides(&pictures_in(&rt, para)), [(20.0, 20.0)], "drawn in its room");
    let (commits, first) = (rt.stats.commits, rt.state.m.read().media.anims.frame(&pic));
    let mut shaped = 0;
    for _ in 0..30 {
        rt.frame(1.0 / 60.0);
        shaped += rt.stats.shaped;
    }
    assert_ne!(rt.state.m.read().media.anims.frame(&pic), first, "it plays, 100 ms a frame");
    assert_eq!((rt.stats.commits, shaped), (commits, 0), "its frames go to its pixels: nothing built, shaped or laid out again");
    assert_eq!(sides(&pictures_in(&rt, text_in(&rt, PRIYA, "b0.0").rect)), [(20.0, 20.0)]);
}

/// The custom emoji [`long_transcript`] draws, a quarter of its rows each.
fn anim_keys() -> Vec<String> {
    (0..4).map(|k| format!("fx_anim_{k};0-fx-doc-anim-{k}")).collect()
}

/// The emoji chat holding `n` messages, each a line of text with an
/// emoticon and a custom emoji (one of [`anim_keys`], a quarter of the rows
/// each, in order).
fn long_transcript(n: usize) -> Teams {
    use teams_core::api::models::{EmojiCatalog, EmojiCategory, Emoticon};
    let mut s = emoji_chat();
    let keys = anim_keys();
    let emoticons = keys.iter().map(|id| Emoticon { id: id.clone(), description: "Fixture animation".to_owned(), ..Default::default() }).collect();
    s.m.write().emoji.set_custom(EmojiCatalog { categories: vec![EmojiCategory { id: "custom".to_owned(), title: "Custom".to_owned(), emoticons }] });
    let party = teams_model::html::emoticon_asset_url("party", "20_f");
    let messages: Vec<serde_json::Value> = (0..n)
        .map(|i| {
            let name = keys[i * keys.len() / n].split(';').next().unwrap_or_default().to_owned();
            let html = format!(
                r#"<p>Row {i} ships <span><img src="{party}" width="20" height="20" alt="🎉"></span> with <span><img src="file:///fixtures/img/reaction-{name}" width="20" height="20" alt=":{name}:"></span> today</p>"#
            );
            serde_json::json!({
                "id": (1_800_000_000_000u64 + i as u64 * 60_000).to_string(),
                "sender": "Clara Whitmore", "sender_id": "fx-lena", "html": html,
                "time": "Oct 27, 10:00 AM", "iso": "2025-10-27T15:00:00.000Z",
                "from_me": false, "reactions": [], "images": [],
            })
        })
        .collect();
    let messages = serde_json::from_value(serde_json::Value::Array(messages)).unwrap_or_else(|e| panic!("the rows make messages: {e}"));
    if let Some(conv) = s.m.write().panes[0].conv.as_mut() {
        conv.history = teams_rune::History::Known(messages);
    }
    s.m.write().panes[0].rev += 1;
    for (pic, bytes) in emoji_art(&["party"]) {
        s.on_picture(&pic, Ok(Some(bytes)));
    }
    s
}

/// Frames for `n` sixtieths of a second: the mean and the longest, in ms.
fn timed(rt: &mut Runtime<Teams>, n: usize) -> (f64, f64) {
    let (mut sum, mut worst) = (0.0f64, 0.0f64);
    for _ in 0..n {
        let t = std::time::Instant::now();
        rt.frame(1.0 / 60.0);
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        sum += ms;
        worst = worst.max(ms);
    }
    (sum / n as f64, worst)
}

#[test]
fn a_long_transcript_plays_only_the_custom_emoji_in_view_and_lays_nothing_out_for_them() {
    const ROWS: usize = 600;
    let mut rt = shown(long_transcript(ROWS));
    rt.update(|s, _| s.ui.focused = true);
    settle(&mut rt);
    let shown_rows = rt.state.ui.transcript.rows[Pane::Main.ix()].clone();
    assert!(shown_rows.end == ROWS && shown_rows.len() < 40, "at the end, a screenful: {shown_rows:?}");
    // Every custom emoji's art comes as a GIF; only the last quarter's rows
    // are in view.
    let keys = anim_keys();
    rt.update(|s, _| {
        for (i, key) in anim_keys().iter().enumerate() {
            // Seven frames, so two seconds of them don't end on the first.
            s.on_picture(&Pic::CustomEmoji(key.clone()), Ok(Some(art::animated_gif(&format!("fx-anim-{i}"), 40, 40, 7, 50))));
        }
    });
    rt.state.m.read().media.wait_decoding();
    settle(&mut rt);
    let frame_of = |rt: &Runtime<Teams>, k: usize| rt.state.m.read().media.anims.frame(&Pic::CustomEmoji(keys[k].clone()));
    assert!(frame_of(&rt, 3).is_some(), "the last quarter's plays");
    for k in 0..3 {
        assert_eq!(frame_of(&rt, k), None, "nothing decoded for the rows out of view ({k})");
    }
    let (commits, first) = (rt.stats.commits, frame_of(&rt, 3));
    let (playing, playing_worst) = timed(&mut rt, 120);
    assert_ne!(frame_of(&rt, 3), first, "it plays");
    assert_eq!(rt.stats.commits, commits, "two seconds of frames with no commit");
    // The same frames with the window unfocused, when nothing plays.
    rt.update(|s, _| s.ui.focused = false);
    settle(&mut rt);
    let held = frame_of(&rt, 3);
    let (still, still_worst) = timed(&mut rt, 120);
    assert_eq!(frame_of(&rt, 3), held, "unfocused, it holds its frame");
    eprintln!(
        "long transcript: {ROWS} rows, {} in view ({shown_rows:?}); a frame while the custom emoji play {playing:.3} ms (longest {playing_worst:.3}), while they don't {still:.3} ms (longest {still_worst:.3}); commits while playing: 0",
        shown_rows.len()
    );
}

#[test]
fn at_scale_two_a_picture_is_twice_the_pixels_on_the_same_lines() {
    let mut s = emoji_shown();
    s.jump_to_message(Pane::Main, LENA);
    let mut rt = testing::runtime_scaled(s, 2.0);
    settle(&mut rt);
    let para = text_in(&rt, LENA, "b0.0").rect;
    let line = TEXT.line_px();
    // Element rects are in points, paint in device pixels.
    let device = [para[0] * 2.0, para[1] * 2.0, para[2] * 2.0, para[3] * 2.0];
    let pictures = pictures_in(&rt, device);
    assert_eq!(sides(&pictures), [(40.0, 40.0); 4], "the 20 px frame drawn 40 px square, as gpui draws it: {pictures:?}");
    for (_, p) in &pictures {
        let (_, cy) = centre(*p);
        let n = ((cy - device[1]) / (line * 2.0)).floor();
        let mid = device[1] + (n + 0.5) * line * 2.0;
        assert!((cy - mid).abs() <= 2.0, "centred on its line ({n}): {cy} against {mid}");
    }
}

#[test]
fn a_quoted_replys_emoji_are_pictures_outside_streamer_mode() {
    // The GPUI app draws a quote's preview through `emoji_to_fluent`, whose
    // table the emoji catalog fills. A flamingo stands for the catalog
    // here, an emoji no other test draws: the table is the process's.
    teams_model::html::set_emoji_table(vec![("🦩".to_owned(), "flamingo".to_owned(), "Flamingo".to_owned())]);
    const QUOTING: &str = "1761838500000";
    let mut s = emoji_chat();
    let quoting = serde_json::json!({
        "id": QUOTING, "sender": "Clara Whitmore", "sender_id": "fx-lena", "html": "<p>Agreed</p>",
        "time": "Oct 30, 4:15 PM", "iso": "2025-10-30T16:15:00.000Z", "from_me": false, "reactions": [], "images": [],
        "reply": {"author": "Oliver Sterling", "author_id": "fx-tomas", "preview": "Ready 🦩 to ship"}
    });
    let quoting: teams_model::MessageVm = serde_json::from_value(quoting).unwrap_or_else(|e| panic!("a message: {e}"));
    if let Some(conv) = s.m.write().panes[0].conv.as_mut()
        && let teams_rune::History::Known(messages) = &mut conv.history
    {
        messages.push(quoting);
    }
    s.m.write().panes[0].rev += 1;
    let flamingo = Pic::EmojiFrame(teams_model::html::emoticon_asset_url("flamingo", "20_f"));
    let mut rt = shown(s);
    reveal(&mut rt, QUOTING);
    assert!(rt.state.m.read().media.holds(&flamingo), "its art wanted with the row's");
    rt.update(|s, _| {
        s.on_picture(&Pic::EmojiFrame(teams_model::html::emoticon_asset_url("flamingo", "20_f")), Ok(Some(art::emoji_hued(0.9, 20))));
    });
    rt.state.m.read().media.wait_decoding();
    rt.update(|s, _| {
        s.take_decoded_pictures();
    });
    settle(&mut rt);
    let quote = text_in(&rt, QUOTING, "q");
    assert_eq!(quote.text.as_deref().map(unhelped).as_deref(), Some("Ready 🦩 to ship"));
    assert_eq!(sides(&pictures_in(&rt, quote.rect)), [(20.0, 20.0)], "the flamingo's picture in the quote");
    // In streamer mode the quote is drawn word by word with its names
    // smudged, its emoji characters, as the GPUI app's `text_with_names`.
    rt.update(|s, _| s.m.write().prefs.streamer_mode = true);
    settle(&mut rt);
    let row = element(&rt, &format!("m-{QUOTING}")).path;
    let words: Vec<ElementInfo> = rt.elements().into_iter().filter(|e| e.path.starts_with(&format!("{row}/")) && e.key.as_deref().is_some_and(|k| k.starts_with("q~"))).collect();
    assert!(words.iter().any(|w| w.text.as_deref().is_some_and(|t| t.contains('🦩'))), "{words:?}");
    assert_eq!(words.iter().map(|w| pictures_in(&rt, w.rect).len()).sum::<usize>(), 0);
}

/// Where the lines of text inside `r` are: the middle of each run of
/// glyphs on one line, top to bottom (glyphs whose middles are within a
/// third of `line` of each other are one line's).
fn line_middles(rt: &Runtime<Teams>, r: [f32; 4], line: f32) -> Vec<f32> {
    let mut ys: Vec<f32> = glyphs_in(rt, r).iter().map(|g| centre(*g).1).collect();
    ys.sort_by(f32::total_cmp);
    let mut lines: Vec<Vec<f32>> = Vec::new();
    for y in ys {
        match lines.last_mut() {
            Some(l) if y - l[0] < line / 3.0 => l.push(y),
            _ => lines.push(vec![y]),
        }
    }
    lines.iter().map(|l| l.iter().sum::<f32>() / l.len() as f32).collect()
}

#[test]
fn only_the_lines_holding_a_taller_picture_grow_to_it() {
    // The GPUI app's flow measures each line on its own: the text's line
    // height, or its tallest picture's where that is taller.
    let mut rt = shown(testing::emoji_lines());
    reveal(&mut rt, testing::EMOJI_LINES_QUOTE);
    // A quote's 12 on 18 text: the flamingo's line alone 20 pt.
    let quote = text_in(&rt, testing::EMOJI_LINES_QUOTE, "q");
    let pictures = pictures_in(&rt, quote.rect);
    assert_eq!(sides(&pictures), [(20.0, 20.0)], "the flamingo: {pictures:?} in {quote:?}");
    let lines = line_middles(&rt, quote.rect, 18.0);
    assert!(lines.len() >= 3, "a quote of several lines: {lines:?} in {quote:?}");
    let want = (lines.len() - 1) as f32 * 18.0 + 20.0;
    assert!((quote.rect[3] - want).abs() < 0.75, "{} lines, one of them 20 pt: {want} pt tall, not {}: {quote:?}", lines.len(), quote.rect[3]);
    // The flamingo fills its line; the lines on no picture's are 18 apart.
    let (_, flamingo) = pictures[0];
    let on = lines.iter().position(|y| (y - centre(flamingo).1).abs() < 6.0).unwrap_or_else(|| panic!("the flamingo's line in {lines:?}: {flamingo:?}"));
    for (n, pair) in lines.windows(2).enumerate() {
        // Half of each line apart, the text a little low in a taller one.
        let (pitch, within) = if n + 1 == on || n == on { (19.0, 1.3) } else { (18.0, 0.9) };
        assert!((pair[1] - pair[0] - pitch).abs() < within, "lines {n} and {} {pitch} apart: {lines:?}", n + 1);
    }

    // Emoji alone over two lines with a blank one between: 40 pt lines
    // for the pictures, the text's own for the blank one.
    reveal(&mut rt, testing::EMOJI_LINES_ALONE);
    let alone = text_in(&rt, testing::EMOJI_LINES_ALONE, "b0.0").rect;
    let pictures = pictures_in(&rt, alone);
    assert_eq!(sides(&pictures), [(40.0, 40.0); 3], "{pictures:?}");
    let want = 40.0 + TEXT.line_px() + 40.0;
    assert!((alone[3] - want).abs() < 0.75, "{want} pt tall, not {}: {alone:?}", alone[3]);
    for (n, top) in [(0, alone[1]), (1, alone[1]), (2, alone[1] + 40.0 + TEXT.line_px())] {
        assert!((pictures[n].1[1] - top).abs() <= 1.0, "picture {n} fills its line: {:?} in {alone:?}", pictures[n].1);
    }
}
