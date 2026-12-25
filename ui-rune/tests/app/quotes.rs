//! Quotes: answering a message point by point. A quote in a message and
//! one being typed are drawn in the quote's own colours; Ctrl+Shift+9 and
//! the box's menu make the lines touched a quote and take it off again;
//! words copied out of a message here and pasted into a box go in as a
//! quote, one undo from the words as pasted; what is sent is the official
//! client's own quote markup.

use rune::{ClipboardContent, Key, Mods, Runtime};
use teams_rune::look::Look;
use teams_rune::testing::{self, press, settle};
use teams_rune::{Pane, Teams};

const CTRL: Mods = super::PRIMARY;
const CTRL_SHIFT: Mods = Mods { shift: true, ..CTRL };

/// Scene `name`'s window, settled.
fn scene(name: &str) -> Runtime<Teams> {
    let make = testing::scenes().iter().find(|(n, _)| *n == name).map(|(_, f)| *f).unwrap_or_else(|| panic!("no {name} scene"));
    let mut s = testing::fixtures();
    make(&mut s);
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    rt
}

/// The box's text as its editor holds it.
fn text(rt: &Runtime<Teams>) -> String {
    rt.state.composer(Pane::Main).edit.text.clone()
}

/// The open menu's row whose label starts with `label`.
fn menu_row(rt: &Runtime<Teams>, label: &str) -> rune::ElementInfo {
    let rows: Vec<_> = rt.elements().into_iter().filter(|e| e.role == "menuitem").collect();
    let labels: Vec<_> = rows.iter().filter_map(|e| e.label.clone()).collect();
    rows.into_iter().find(|e| e.label.as_deref().is_some_and(|l| l.starts_with(label))).unwrap_or_else(|| panic!("no row {label:?} among {labels:?}"))
}

/// The box holding `words`, `a..b` of them selected.
fn typed(rt: &mut Runtime<Teams>, words: &str, a: usize, b: usize) {
    let words = words.to_owned();
    rt.update(move |s, _| {
        let c = s.composer_mut(Pane::Main);
        c.set_text(&words);
        c.edit.set_selection(a, b);
        s.restyle_composer(Pane::Main);
        s.focus_composer(Pane::Main);
    });
    rt.frame(1.0 / 60.0);
}

#[test]
fn a_quote_in_a_message_is_drawn_in_the_quotes_colours() {
    let rt = scene("quotes");
    let t = Look::current();
    // Our answer: three quotes, each with our words under it.
    let quotes: Vec<_> = rt.elements().into_iter().filter(|e| e.path.contains("/m-1793185620032/") && e.fill == t.quote_ground()).collect();
    assert_eq!(quotes.len(), 3, "each point quoted on the quote's ground");
    let words = |said: &str| rt.elements().into_iter().find(|e| e.path.contains("/m-1793185620032/") && e.text.as_deref() == Some(said)).unwrap_or_else(|| panic!("no {said:?}"));
    assert_eq!(words("1. Can the staging box go back to Tobias by noon?").text_color, Some(t.quote_ink()), "what is quoted, stepped back");
    assert_eq!(words("Yes, I'm off it.").text_color, Some(t.text), "what we said, in the message's own colour");
    assert_ne!(t.quote_ink(), t.text);
    // Both read on what they are drawn on.
    for dark in [true, false] {
        let t = Look::of_prefs(&Default::default(), dark, 1);
        let ground = testing::over(t.quote_ground(), t.message);
        assert!(testing::contrast(t.quote_ink(), ground) >= 4.5, "dark {dark}: quoted words at {:.2}:1", testing::contrast(t.quote_ink(), ground));
        assert!(testing::contrast(t.quote_edge(), ground) >= 3.0, "dark {dark}: the edge at {:.2}:1", testing::contrast(t.quote_edge(), ground));
    }
}

#[test]
fn the_shortcut_quotes_the_lines_touched_and_takes_the_quote_off_again() {
    let mut rt = scene("compose");
    typed(&mut rt, "one\ntwo\nmine", 1, 6);
    press(&mut rt, Key::Command('9'), CTRL_SHIFT);
    assert_eq!(text(&rt), "> one\n> two\nmine");
    assert_eq!(rt.state.composer(Pane::Main).edit.range(), (0, 11), "the quoted lines stay selected");
    // What goes out: the official client's quote, then our words.
    assert_eq!(teams_core::util::compose_html(&text(&rt)), "<blockquote><p>one<br>two</p></blockquote><p>mine</p>");
    // One undo takes the quote off.
    press(&mut rt, Key::Command('z'), CTRL);
    assert_eq!(text(&rt), "one\ntwo\nmine");
    // The other key, on the caret's line alone; again takes it off.
    typed(&mut rt, "one\ntwo", 5, 5);
    press(&mut rt, Key::Command('>'), CTRL_SHIFT);
    assert_eq!(text(&rt), "one\n> two");
    press(&mut rt, Key::Command('.'), CTRL_SHIFT);
    assert_eq!(text(&rt), "one\ntwo");
}

#[test]
fn words_copied_from_a_message_paste_as_a_quote_one_undo_from_plain() {
    let mut rt = scene("compose");
    let list = teams_rune::testing::QUOTED_LIST;
    // Copied out of a message here (the menu's Copy message; a
    // selection's copy notes itself the same way).
    rt.update(|s, _| s.note_copied_from_message(list));
    typed(&mut rt, "On these:", 9, 9);
    rt.paste_content(ClipboardContent::new(list));
    settle(&mut rt);
    let quoted = "On these:\n> 1. Can the staging box go back to Tobias by noon?\n> 2. Who is on call over the break?\n> 3. Is the contrast fix in this release?\n";
    assert_eq!(text(&rt), quoted);
    assert_eq!(rt.state.composer(Pane::Main).edit.range(), (quoted.len(), quoted.len()), "the caret on the line under it");
    // One undo: the words as any paste leaves them.
    press(&mut rt, Key::Command('z'), CTRL);
    assert_eq!(text(&rt), format!("On these:{list}"));

    // Words from somewhere else are pasted as they are.
    typed(&mut rt, "", 0, 0);
    rt.paste_content(ClipboardContent::new("two lines\nfrom elsewhere"));
    settle(&mut rt);
    assert_eq!(text(&rt), "two lines\nfrom elsewhere");
    // And so is a link or a name copied out of a message to be used.
    rt.update(|s, _| s.note_copied_from_message("https://example.com/runbook"));
    typed(&mut rt, "see ", 4, 4);
    rt.paste_content(ClipboardContent::new("https://example.com/runbook"));
    settle(&mut rt);
    assert_eq!(text(&rt), "see https://example.com/runbook");
    // A sentence is quoted.
    rt.update(|s, _| s.note_copied_from_message("Who is on call over the break?"));
    typed(&mut rt, "", 0, 0);
    rt.paste_content(ClipboardContent::new("Who is on call over the break?"));
    settle(&mut rt);
    assert_eq!(text(&rt), "> Who is on call over the break?\n");
}

#[test]
fn ctrl_shift_v_pastes_the_clipboards_words_with_no_quote_made_of_them() {
    // Augie, 2026-12-11: a message he was told to copy went into the box
    // "as a quote thing instead of letting me just paste the raw text ...
    // which is fine if we want to paste quotes, but ... I should be able
    // to paste ... with Ctrl-Shift-V to get the raw text pasted."
    let mut rt = scene("compose");
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    let both = |rt: &mut Runtime<Teams>| {
        typed(rt, "", 0, 0);
        press(rt, Key::Command('v'), CTRL);
        settle(rt);
        let pasted = text(rt);
        typed(rt, "", 0, 0);
        press(rt, Key::Command('V'), CTRL_SHIFT);
        settle(rt);
        (pasted, text(rt))
    };
    // A quote copied from a page (a rendered markdown quote): Ctrl+V keeps
    // it a quote, Ctrl+Shift+V takes the words alone.
    let words = "Thanks, that works for me.\nI will send the list tomorrow.";
    clipboard.set_content(ClipboardContent::new(words).with_html("<blockquote><p>Thanks, that works for me.</p><p>I will send the list tomorrow.</p></blockquote>"));
    let (pasted, plain) = both(&mut rt);
    assert!(pasted.starts_with("> Thanks, that works for me."), "{pasted}");
    assert_eq!(plain, words);
    // Markdown copied as it is written, its `> ` with it.
    clipboard.set_content(ClipboardContent::new("> Thanks, that works for me.\n>\n> I will send the list tomorrow.\nand a line after"));
    let (pasted, plain) = both(&mut rt);
    assert_eq!(pasted, "> Thanks, that works for me.\n>\n> I will send the list tomorrow.\nand a line after");
    assert_eq!(plain, "Thanks, that works for me.\n\nI will send the list tomorrow.\nand a line after");
    // Words copied out of a message here.
    let list = teams_rune::testing::QUOTED_LIST;
    rt.update(|s, _| s.note_copied_from_message(list));
    clipboard.set_content(ClipboardContent::new(list));
    let (pasted, plain) = both(&mut rt);
    assert!(pasted.starts_with("> 1. Can the staging box"), "{pasted}");
    assert_eq!(plain, list);
    // Formatted words: Ctrl+V keeps the formatting as the box writes it,
    // Ctrl+Shift+V the words. And it goes in at the caret, one undo out.
    clipboard.set_content(ClipboardContent::new("really bold").with_html("<p>really <strong>bold</strong></p>"));
    let (pasted, plain) = both(&mut rt);
    assert_eq!((pasted.as_str(), plain.as_str()), ("really **bold**", "really bold"));
    typed(&mut rt, "say: ", 5, 5);
    press(&mut rt, Key::Command('V'), CTRL_SHIFT);
    settle(&mut rt);
    assert_eq!(text(&rt), "say: really bold");
    press(&mut rt, Key::Command('z'), CTRL);
    assert_eq!(text(&rt), "say: ");
}

#[test]
fn the_boxs_menu_quotes_and_names_what_it_will_do() {
    let mut s = testing::fixtures();
    let make = testing::scenes().iter().find(|(n, _)| *n == "compose").map(|(_, f)| *f).unwrap_or_else(|| panic!("no compose scene"));
    make(&mut s);
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    typed(&mut rt, "one\ntwo", 0, 7);
    let shift = Mods { shift: true, ..Mods::default() };
    let pick = |rt: &mut Runtime<Teams>, label: &str| {
        press(rt, Key::Function(10), shift);
        settle(rt);
        let row = menu_row(rt, label).rect;
        let (x, y) = (row[0] + row[2] / 2.0, row[1] + row[3] / 2.0);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        settle(rt);
    };
    pick(&mut rt, "Quote");
    assert_eq!(text(&rt), "> one\n> two");
    assert!(rt.state.ui.menus.field_menu.is_none(), "the menu gone");
    // Named for what it does to lines that are a quote already.
    pick(&mut rt, "Remove Quote");
    assert_eq!(text(&rt), "one\ntwo");
}

#[test]
fn a_message_copied_from_its_menu_pastes_as_a_quote_of_it() {
    let mut rt = scene("quotes");
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    typed(&mut rt, "", 0, 0);
    // Sloane's list, by its menu's Copy message.
    let list = rt.elements().into_iter().find(|e| e.text.as_deref() == Some("Who is on call over the break?") && e.path.contains("/m-1793185500031/")).unwrap_or_else(|| panic!("the list's second point"));
    let (x, y) = (list.rect[0] + 4.0, list.rect[1] + list.rect[3] / 2.0);
    rt.pointer_move(x, y);
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    settle(&mut rt);
    testing::tap(&mut rt, "msg-menu-copy-message");
    let copied = clipboard.text().map(|t| t.to_string()).unwrap_or_else(|| panic!("nothing copied"));
    rt.update(|s, _| s.focus_composer(Pane::Main));
    rt.paste_content(ClipboardContent::new(copied.as_str()));
    settle(&mut rt);
    let lines: Vec<String> = text(&rt).lines().map(str::to_owned).collect();
    assert!(lines.iter().all(|line| line.starts_with("> ") || line == ">"), "every line the quote's: {lines:?}");
    for point in ["1. Can the staging box go back to Tobias by noon?", "2. Who is on call over the break?", "3. Is the contrast fix in this release?"] {
        assert!(lines.iter().any(|line| line == &format!("> {point}")), "{point:?} quoted with its number, in {lines:?}");
    }
}

#[test]
fn a_drafts_words_are_previewed_as_they_would_be_sent() {
    // A draft that answers a list point by point: the points quotes, our
    // words plain, not `> ` lines among others in one colour.
    let mut feed = teams_model::suggested::Feed::parse(include_str!("../fixtures/drafts/design-review.json")).unwrap_or_else(|e| panic!("draft fixture: {e}"));
    let mut second = feed.drafts[0].clone();
    let first = feed.drafts[0].id.clone();
    feed.drafts[0].text = "> 1. Who is on call?\nRhys.\n> 2. Is the fix in?\nNo.".into();
    second.id = "another".into();
    feed.drafts.push(second);
    let mut s = testing::fixtures();
    s.open(Pane::Main, testing::DESIGN_REVIEW, None);
    s.focus_composer(Pane::Main);
    let mut rt = testing::runtime(s);
    rt.update(move |s, _| s.receive_draft_feed(feed));
    settle(&mut rt);
    // Two drafts: the list, opened, shows the first one's words.
    rt.update(move |s, _| {
        let c = s.composer_mut(Pane::Main);
        c.suggestions_folded = false;
        c.previewed_suggestion = Some(first.clone());
    });
    settle(&mut rt);
    let t = Look::current();
    let preview = testing::element(&rt, "suggested-preview");
    let inside: Vec<_> = rt.elements().into_iter().filter(|e| e.path.starts_with(&format!("{}/", preview.path))).collect();
    assert_eq!(inside.iter().filter(|e| e.fill == t.quote_ground()).count(), 2, "each point a quote");
    let words = |said: &str| inside.iter().find(|e| e.text.as_deref() == Some(said)).unwrap_or_else(|| panic!("no {said:?} in the preview"));
    assert_eq!(words("1. Who is on call?").text_color, Some(t.quote_ink()));
    assert_eq!(words("Rhys.").text_color, Some(t.text));
    assert!(!inside.iter().any(|e| e.text.as_deref().is_some_and(|text| text.contains("> "))), "no marker left as text");
}

#[test]
fn red_words_are_drawn_red_in_a_message_and_in_the_box_and_the_shortcut_marks_them() {
    // Ours, sent: an item as it was written, our answer under it in the
    // official client's font colour.
    let mut rt = testing::runtime(testing::quotes_of("1. Top\n  1. Under\n  ==Yes, by noon.==\n  2. Next\n  ==No.=="));
    settle(&mut rt);
    let sent = rt.state.message_in(Pane::Main, "1793185620032").unwrap_or_else(|| panic!("our message"));
    assert!(sent.html.contains("<span style=\"color:#B6424C\">Yes, by noon.</span>"), "{}", sent.html);
    assert!(sent.html.contains("&nbsp;&nbsp;1. Under"), "the nesting kept: {}", sent.html);
    assert!(teams_core::util::forced_colors(&sent.html).is_empty(), "no note about a forced colour");
    for dark in [true, false] {
        let t = Look::of_prefs(&Default::default(), dark, 1);
        assert!(testing::contrast(t.danger, t.message) >= 4.5, "dark {dark}: red on a bubble at {:.2}:1", testing::contrast(t.danger, t.message));
    }
    let words = rt.elements().into_iter().find(|e| e.path.contains("/m-1793185620032/") && e.text.as_deref().is_some_and(|w| w.contains("Yes, by noon."))).unwrap_or_else(|| panic!("the message's words"));
    assert!(words.text.as_deref().is_some_and(|w| w.contains("\u{a0}\u{a0}1. Under")), "the indent drawn: {:?}", words.text);
    // A run in another colour gives the text a second glyph colour.
    let inks = |rt: &Runtime<Teams>, [x, y, w, h]: [f32; 4]| crate::window_paint(rt)
        .filter(|i| i.kind() == Some(rune::render::Kind::Glyph) && i.rect[0] >= x - 1.0 && i.rect[0] <= x + w && i.rect[1] >= y - 1.0 && i.rect[1] <= y + h)
        .map(|i| i.fill.map(f32::to_bits)).collect::<std::collections::HashSet<_>>().len();
    assert_eq!(inks(&rt, words.rect), 2, "the answers in red, the rest in the text's colour");

    // Typed: Ctrl+Shift+R wraps the selection.
    let mut rt = scene("compose");
    typed(&mut rt, "item\nanswer", 5, 11);
    press(&mut rt, Key::Command('r'), CTRL_SHIFT);
    assert_eq!(text(&rt), "item\n==answer==");
    settle(&mut rt);
    assert!(inks(&rt, testing::element(&rt, "composer-input").rect) >= 2, "red in the box too");
}
