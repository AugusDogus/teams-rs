//! A selection over a message's picture, lone emoji or recording card
//! lights the whole piece, as the GPUI app's `CopyStandIn` does, where
//! rune tints only the glyphs of the text it copies as.

use rune::Runtime;
use teams_rune::testing::{self, element, settle};
use teams_rune::Teams;

fn shown(state: Teams) -> Runtime<Teams> {
    let mut rt = testing::runtime(state);
    settle(&mut rt);
    rt
}

/// The built elements under the element keyed `key` (its own path first).
fn under(rt: &Runtime<Teams>, key: &str) -> Vec<rune::ElementInfo> {
    let at = element(rt, key).path;
    rt.elements().into_iter().filter(|e| e.path == at || e.path.starts_with(&format!("{at}/"))).collect()
}

#[test]
fn a_selection_over_a_picture_lights_the_whole_of_it() {
    // The showcase's message with a picture not yet come: its blank box,
    // the label it copies as unseen in its middle.
    const PICTURE_ROW: &str = "1761664500000";
    let mut rt = shown(testing::showcase());
    let row = format!("m-{PICTURE_ROW}");
    rt.update(|_, tx| tx.scroll_into_view(format!("m-{PICTURE_ROW}")));
    settle(&mut rt);
    let in_row = |rt: &Runtime<Teams>, key: &str| under(rt, &row).into_iter().find(|e| e.key.as_deref() == Some(key));
    let frame = in_row(&rt, "pic0").unwrap_or_else(|| panic!("no picture in {row}"));
    assert!(in_row(&rt, "stand-in-lit").is_none(), "not lit before a selection");
    // A drag across its label, as a person sweeps a selection over it.
    let label = in_row(&rt, "i0").unwrap_or_else(|| panic!("no label")).rect;
    let y = label[1] + label[3] / 2.0;
    rt.pointer_move(label[0] + 1.0, y);
    rt.pointer_down(label[0] + 1.0, y);
    rt.pointer_move(label[0] + label[2] - 1.0, y);
    rt.frame(1.0 / 60.0);
    rt.pointer_up(label[0] + label[2] - 1.0, y);
    settle(&mut rt);
    let lit = in_row(&rt, "stand-in-lit").unwrap_or_else(|| panic!("the picture isn't lit"));
    let near = |a: [f32; 4], b: [f32; 4]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 0.5);
    assert!(near(lit.rect, frame.rect), "the whole picture lit: {:?} over {:?}", lit.rect, frame.rect);
    assert!(in_row(&rt, "i0").and_then(|l| l.selected).is_some(), "its label is what is selected, and copies");
    // A press elsewhere in the transcript (its margin) clears the
    // selection, and the light with it.
    let list = element(&rt, "transcript").rect;
    let (x, y) = (list[0] + 4.0, list[1] + list[3] / 2.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(&mut rt);
    assert!(in_row(&rt, "stand-in-lit").is_none(), "out once the selection goes");
}

#[test]
fn a_drag_down_that_ends_in_a_pictures_top_quarter_lights_and_copies_it() {
    // The GPUI app's `CopyStandIn` is reached once the selection's end is
    // anywhere inside it; rune ends a drag between text bands at the band
    // above, so the picture's label isn't selected.
    const PICTURE_ROW: &str = "1761664500000";
    let mut rt = shown(testing::showcase());
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    let row = format!("m-{PICTURE_ROW}");
    rt.update(|_, tx| tx.scroll_into_view(format!("m-{PICTURE_ROW}")));
    settle(&mut rt);
    let in_row = |rt: &Runtime<Teams>, key: &str| under(rt, &row).into_iter().find(|e| e.key.as_deref() == Some(key));
    let frame = in_row(&rt, "pic0").unwrap_or_else(|| panic!("no picture in {row}")).rect;
    let text = in_row(&rt, "b0.0").unwrap_or_else(|| panic!("no text above the picture")).rect;
    // From the first letter of the text above it into the picture's top
    // quarter, left of its label.
    let (x0, y0) = (text[0] + 1.0, text[1] + text[3] / 2.0);
    let (x1, y1) = (frame[0] + 12.0, frame[1] + frame[3] * 0.2);
    rt.pointer_move(x0, y0);
    rt.pointer_down(x0, y0);
    rt.pointer_move(x1, y1);
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    rt.pointer_up(x1, y1);
    settle(&mut rt);
    assert!(in_row(&rt, "i0").and_then(|l| l.selected).is_none(), "rune's selection ends before the picture's label");
    let lit = in_row(&rt, "stand-in-lit").unwrap_or_else(|| panic!("the picture isn't lit"));
    assert!((lit.rect[1] - frame[1]).abs() < 0.5 && (lit.rect[3] - frame[3]).abs() < 0.5, "lit whole: {:?} over {frame:?}", lit.rect);
    rt.key(rune::KeyEvent { key: rune::Key::Command('c'), mods: rune::Mods { cmd: true, ..rune::Mods::default() } });
    rt.frame(1.0 / 60.0);
    let copied = clipboard.text().map(|t| t.to_string()).unwrap_or_default();
    assert!(copied.contains("The new avatar sizes") && copied.contains("[Image]"), "the text and the picture's placeholder: {copied:?}");
}
