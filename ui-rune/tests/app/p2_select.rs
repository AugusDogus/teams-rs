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
