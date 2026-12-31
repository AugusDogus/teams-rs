//! A picture pasted from the clipboard keeps its own format and is named
//! for it, as the GPUI app stages it (`clipboard_image`).

use rune::Runtime;
use teams_rune::testing::{self, DESIGN_REVIEW, fixture_me, fixtures, settle};
use teams_rune::{Pane, Teams};

fn shown(state: Teams) -> Runtime<Teams> {
    let mut rt = testing::runtime(state);
    settle(&mut rt);
    rt
}

fn composing() -> Runtime<Teams> {
    let mut s = fixtures();
    s.svc.offline_mode = teams_core::api::Mode::Live;
    s.m.write().me = fixture_me();
    s.open(Pane::Main, DESIGN_REVIEW, None);
    s.focus_composer(Pane::Main);
    shown(s)
}

#[test]
fn a_pasted_picture_keeps_its_own_format_and_its_formats_name() {
    let mut rt = composing();
    let gif = teams_rune::fixture_art::animated_gif("fx-paste", 24, 16, 3, 60);
    let board = rune::clipboard::memory();
    rt.use_clipboard(&board);
    board.set_offer(rune::ClipboardOffer::new().mime("image/gif", gif.clone()));
    rt.update(|_, tx| tx.request_paste());
    rt.frame(1.0 / 60.0);
    settle(&mut rt);
    let c = rt.state.composer(Pane::Main);
    assert_eq!(c.staged.images.len(), 1);
    assert_eq!(&*c.staged.images[0].bytes, gif.as_slice(), "its own bytes, still a GIF");
    assert_eq!(c.staged.images[0].name.own, "image.gif", "named for its format, as the GPUI app names it");
    assert_eq!(c.edit.text, "[image 1]", "its token at the caret");
    board.set_offer(rune::ClipboardOffer::new().mime("image/webp", vec![1]).text("A1"));
    rt.update(|_, tx| tx.request_paste());
    rt.frame(1.0 / 60.0);
    settle(&mut rt);
    assert!(rt.state.composer(Pane::Main).edit.text.ends_with("A1"));
    assert_eq!(rt.state.composer(Pane::Main).staged.images.len(), 1);
}

#[test]
fn a_clipboard_of_text_and_a_picture_pastes_as_gpui_reads_it() {
    // Cells copied from a sheet: text/plain and image/png. On Wayland gpui
    // reads the text first and the picture only when there is none, so the
    // GPUI app's box takes the text and stages nothing; on X11 it reads
    // the picture first.
    use teams_rune::clipboard_image::Order;
    let mut rt = composing();
    let picture = rune::ClipboardImage::from_png(teams_rune::fixture_art::landscape("fx-cells", 8, 4)).unwrap_or_else(|| panic!("a png"));
    let both = rune::ClipboardContent::new("A1\tB1").with_image(picture.clone());
    let taken = rt.update_if(move |s, _| s.paste_into_composer_as(Pane::Main, &both, Order::TextFirst));
    settle(&mut rt);
    assert!(taken, "the composer takes the text so it can recognize pasted mentions");
    assert!(rt.state.composer(Pane::Main).edit.text.contains("A1\tB1"));
    assert!(rt.state.composer(Pane::Main).staged.images.is_empty(), "on Wayland no picture staged");
    let both = rune::ClipboardContent::new("A1\tB1").with_image(picture.clone());
    let taken = rt.update_if(move |s, _| s.paste_into_composer_as(Pane::Main, &both, Order::PictureFirst));
    settle(&mut rt);
    assert!(taken && rt.state.composer(Pane::Main).staged.images.len() == 1, "on X11 the picture");
    // A picture alone stages either way.
    let alone = rune::ClipboardContent::new("").with_image(picture);
    rt.update_if(move |s, _| s.paste_into_composer_as(Pane::Main, &alone, Order::TextFirst));
    settle(&mut rt);
    assert_eq!(rt.state.composer(Pane::Main).staged.images.len(), 2);
}

#[test]
fn formatted_paste_preserves_css_pre_wrap_whitespace_while_normal_html_collapses() {
    let mut rt = composing();
    let pre_wrap = rune::ClipboardContent::new("Design  review\tchecklist")
        .with_html("<div style=\"white-space: pre-wrap\"><strong>Design  review\tchecklist</strong></div>");
    rt.paste_content(pre_wrap);
    settle(&mut rt);
    assert_eq!(rt.state.composer(Pane::Main).edit.text, "**Design  review\tchecklist**");

    rt.update(|s, _| s.composer_mut(Pane::Main).set_text(""));
    settle(&mut rt);
    let normal = rune::ClipboardContent::new("Design  review\tchecklist")
        .with_html("<div><strong>Design  review\tchecklist</strong></div>");
    rt.paste_content(normal);
    settle(&mut rt);
    assert_eq!(rt.state.composer(Pane::Main).edit.text, "**Design review checklist**");

    rt.update(|s, _| s.composer_mut(Pane::Main).set_text(""));
    settle(&mut rt);
    rt.paste_content(rune::ClipboardContent::new("Design  review\tchecklist"));
    settle(&mut rt);
    assert_eq!(rt.state.composer(Pane::Main).edit.text, "Design  review\tchecklist");
}
