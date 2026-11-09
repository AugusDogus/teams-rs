//! Where rune 07c369b keeps an emoji picture in text from behaving as the
//! GPUI app's does, and the ways round it tried here, each failing. They
//! assert what rune does now, so a bump that changes it fails here and the
//! gap may be closed (`docs/app.md`, Rune gaps). A picture in text is an
//! `El::inline_icon`: an inline box of room before a byte, at least as wide
//! as the picture (`text.rs` 520: room = size + gap; `el/pills.rs` 100-108:
//! neither below zero), the picture drawn at the box's start
//! (`text/pill_chips.rs` 29-33).
//!
//! - A drag ending inside the room: a press anywhere in an inline box is
//!   the box's byte (`text/cursor.rs` 139-148), so the whole room is one
//!   side of the picture. The GPUI app takes a picture when the band
//!   passes its middle (`point_in_text_selection`, its centre).
//! - A picture inside a link: link hits and the pointer cursor are the
//!   link's glyph boxes, without inline boxes (`runtime/selection/links.rs`
//!   36-40 calls `range_boxes(.., false)`; `text/cursor.rs` 226-229). The
//!   GPUI app's picture in a link takes the pointer and the press.
//! - The pointer over a picture: selectable text is the I-beam over its
//!   whole box (`runtime/input/pointer.rs` 368-381); only a link's range has
//!   a cursor of its own. The GPUI app's picture is the arrow.
//! - The composer: a field ignores `inline_icon` (`el/pills.rs` 57-60) and
//!   its pills are chips with glyph icons (`el/text.rs` 172-180, `bare:
//!   None`); a view can read only a field's caret rect (`runtime/cx.rs`
//!   249), not where each emoji is, to lay pictures over it.

use std::cell::Cell;

use rune::{Color, Cursor, El, InlineIcon, Link, Pixels, Span, TextEdit};
use teams_rune::html_view::TEXT;
use teams_rune::testing::{self, settle};
use teams_rune::Teams;

/// rune's image paint (`render::KIND_IMAGE`).
const IMAGE: f32 = 7.0;
/// rune's text glyph paint (`render::KIND_GLYPH`).
const GLYPH: f32 = 2.0;

/// How the prototype lays a picture out.
#[derive(Clone, Copy, PartialEq)]
enum Way {
    /// As the app does: the room before the emoji's character.
    Before,
    /// The room after the character, before its centring helper.
    After,
    /// Half a room before the character (empty), the picture's room after.
    Halves,
    /// As the app does, the picture and its character inside a link.
    InLink,
    /// A field holding the emoji, the picture set before it.
    Field,
}

thread_local! {
    static WAY: Cell<Way> = const { Cell::new(Way::Before) };
}

/// "ab 😆 cd": the character at no width and unseen, a word joiner after
/// it in the text's size for the picture to centre on (`html_view::emoji`).
const TEXT_OF: &str = "ab 😆\u{2060} cd";
/// A hair space between the character and the joiner, which ends the
/// first room's word for [`Way::Halves`].
const HALVES_OF: &str = "ab 😆\u{200A}\u{2060} cd";

fn picture() -> Pixels {
    let p = Pixels::new();
    p.set(20, 20, vec![255; 20 * 20 * 4]);
    p
}

/// The spans that hide `text`'s character and helpers: the character and
/// any hair space at no width, all of them unseen.
fn hidden(text: &str) -> Vec<Span> {
    let joiner = text.find('\u{2060}').unwrap_or_default();
    vec![Span::new(3, joiner).size(0.01).color(Color::TRANSPARENT), Span::new(joiner, joiner + 3).color(Color::TRANSPARENT)]
}

/// The helpers after the character, which a copy leaves out.
fn helpers(text: &str) -> std::ops::Range<usize> {
    7..text.len() - 3
}

fn proto_view(_: &Teams, _: &mut rune::Cx<Teams>) -> El {
    let icon = |size: f32| InlineIcon::image(picture()).size(size).gap(0.0);
    let way = WAY.with(Cell::get);
    let text = if way == Way::Halves { HALVES_OF } else { TEXT_OF };
    let para = match way {
        Way::Before => rune::rich(TEXT_OF, hidden(TEXT_OF)).inline_icon(3, icon(20.0)),
        Way::After => rune::rich(TEXT_OF, hidden(TEXT_OF)).inline_icon(7, icon(20.0)),
        Way::Halves => rune::rich(HALVES_OF, hidden(HALVES_OF)).inline_icon(3, InlineIcon::image(Pixels::new()).size(0.0).gap(10.0)).inline_icon(10, icon(20.0)),
        Way::InLink => rune::rich(TEXT_OF, hidden(TEXT_OF))
            .inline_icon(3, icon(20.0))
            .link(Link::new(0..10, "https://example.com/".to_owned()))
            .on_link(|s: &mut Teams, _: &str, _: &mut rune::Tx| s.notify("link opened")),
        Way::Field => rune::text_input(&TextEdit::new("ab 😆 cd"), TEXT).inline_icon(3, icon(20.0)),
    };
    let para = para.key("proto").font(TEXT).uncopied(helpers(text)).selectable(true);
    rune::col().padding(40.0).child(rune::col().w(300.0).child(para))
}

fn drawn(way: Way) -> rune::Runtime<Teams> {
    WAY.with(|w| w.set(way));
    let mut rt = testing::runtime_of(testing::fixtures(), proto_view);
    settle(&mut rt);
    rt
}

/// The pictures painted (images at least 19.5 pt across).
fn rooms(rt: &rune::Runtime<Teams>) -> Vec<[f32; 4]> {
    rt.instances.iter().filter(|i| i.params[1] == IMAGE && i.rect[2] >= 19.5).map(|i| i.rect).collect()
}

/// The text selected by a drag from `from` to `to` (x, on the line).
fn dragged(rt: &mut rune::Runtime<Teams>, from: f32, to: f32) -> String {
    let p = testing::element(rt, "proto").rect;
    let y = p[1] + p[3] / 2.0;
    rt.pointer_move(from, y);
    rt.pointer_down(from, y);
    rt.pointer_move(to, y);
    rt.frame(1.0 / 60.0);
    rt.pointer_up(to, y);
    rt.frame(1.0 / 60.0);
    let text = rt.selected_text().unwrap_or_default();
    for _ in 0..60 {
        rt.frame(1.0 / 60.0);
    }
    text
}

#[test]
fn a_drag_ending_inside_a_picture_takes_it_by_the_room_not_by_its_middle() {
    // The GPUI app: from the left, the picture once the drag passes its
    // middle; from the right, the picture once the drag passes its middle
    // the other way.
    let gpui = ["ab ", "ab 😆", "😆 cd", " cd"];
    let ends = |way: Way| {
        let mut rt = drawn(way);
        let p = testing::element(&rt, "proto").rect;
        let room = rooms(&rt)[0];
        let (left, right) = (p[0] + 1.0, p[0] + p[2] - 1.0);
        let (quarter, three) = (room[0] + room[2] * 0.25, room[0] + room[2] * 0.75);
        [dragged(&mut rt, left, quarter), dragged(&mut rt, left, three), dragged(&mut rt, right, quarter), dragged(&mut rt, right, three)]
    };
    // The room before the character: all of it is before the picture.
    assert_eq!(ends(Way::Before), ["ab ", "ab ", "😆 cd", "😆 cd"]);
    assert_ne!(ends(Way::Before), gpui);
    // The room after it: all of it is after the picture.
    assert_eq!(ends(Way::After), ["ab 😆", "ab 😆", " cd", " cd"]);
    assert_ne!(ends(Way::After), gpui);
    // Half a room each side: the room can't be narrower than the picture,
    // so the picture moves half a room right and the line grows by it.
    let rt = drawn(Way::Halves);
    let one = drawn(Way::Before);
    let (halves, before) = (rooms(&rt)[0], rooms(&one)[0]);
    assert!((halves[0] - before[0] - 10.0).abs() < 0.5, "the picture half a room right: {halves:?} against {before:?}");
    let last = |rt: &rune::Runtime<Teams>| rt.instances.iter().filter(|i| i.params[1] == GLYPH).map(|i| i.rect[0]).fold(f32::MIN, f32::max);
    assert!((last(&rt) - last(&one) - 10.0).abs() < 0.5, "the text after it ten points on: {} against {}", last(&rt), last(&one));
}

#[test]
fn a_picture_inside_a_link_is_no_part_of_it_and_the_pointer_is_the_i_beam_on_any() {
    let mut rt = drawn(Way::InLink);
    let room = rooms(&rt)[0];
    let (x, y) = (room[0] + room[2] / 2.0, room[1] + room[3] / 2.0);
    rt.pointer_move(x, y);
    rt.frame(1.0 / 60.0);
    // The GPUI app: the pointing hand and the link's press on the picture.
    assert_eq!(rt.cursor(), Cursor::Text, "the I-beam on the picture, not the link's hand");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);
    assert!(rt.state.notice_text().is_none(), "the press on the picture isn't the link's");
    // On the link's letters, it is.
    let p = testing::element(&rt, "proto").rect;
    rt.pointer_move(p[0] + 4.0, y);
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.cursor(), Cursor::Pointer);
    // Outside a link, the picture is the I-beam too; the GPUI app's is
    // the arrow.
    let mut rt = drawn(Way::Before);
    rt.pointer_move(x, y);
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.cursor(), Cursor::Text);
}

#[test]
fn a_field_draws_no_picture_for_an_inline_icon() {
    // The composer is a field: the picture before its emoji is dropped.
    let rt = drawn(Way::Field);
    assert!(rooms(&rt).is_empty(), "no picture in the field");
}
