use crate::Prefs;

use crate::html_view::parse::parse;
use crate::look::Look;

use super::{Ctx, blocks};

#[test]
fn inline_links_attach_hover_and_pressed_paint() {
    let look = Look::of_prefs(&Prefs::default(), true, 1);
    let mut cx = Ctx::new(&look, look.text, "link-test");
    let root = blocks(&parse("<p>See <a href=\"https://example.com/docs\">the docs</a> now.</p>"), &mut cx);
    let mut found_links = Vec::new();
    collect_links(&root, &mut found_links);
    assert_eq!(found_links.len(), 1);
    let link = &found_links[0];
    assert_eq!(link.id, "https://example.com/docs");
    assert!(link.hover.bg.is_some());
    assert!(link.hover.underline.is_some());
    let Some(pressed) = link.pressed.as_ref() else {
        panic!("expected pressed link paint");
    };
    assert!(pressed.bg.is_some());
    assert!(pressed.underline.is_some());
    assert_ne!(link.hover.bg, pressed.bg);
}

fn collect_links(el: &rune::El, out: &mut Vec<rune::Link>) {
    if let Some(t) = el.text.as_ref() {
        out.extend(t.cold.links.iter().cloned());
    }
    for child in &el.children {
        collect_links(child, out);
    }
}
