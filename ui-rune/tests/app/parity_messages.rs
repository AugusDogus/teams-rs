//! The message area held against the GPUI app's (the parity pass of
//! 2026-12-10, items T3 to T25 of its list): what is shown and when,
//! its wording, its order, and which states it has, on the fixtures'
//! chats with the invented messages of `transcript::scenes`.

use rune::{ElementInfo, Key, KeyEvent, Mods, Runtime};
use teams_rune::testing::{self, element, settle};
use teams_rune::{Pane, Teams};

/// The `parity-messages` scene's messages (`transcript::scenes`).
const QUOTES_ME: &str = "1793185800040";
const RUN_LATER: &str = "1793187000041";
const LINKS: &str = "1793187120042";
const FORCED: &str = "1793187600043";
const ON_ITS_WAY: &str = "pending-1793187660000";
const LONG_ADDRESS: &str = "https://design-review-preview-build-fixtures.example.com/chat/00000000-0000-4000-8000-0000000e7d7f";
const SHORT_ADDRESS: &str = "design-review-preview-build-fixtures.example.com/chat/…e7d7f";

/// Scene `name`'s window, settled, after `change` to its state.
fn scene_with(name: &str, change: impl FnOnce(&mut Teams)) -> Runtime<Teams> {
    let make = testing::scenes().iter().find(|(n, _)| *n == name).map(|(_, f)| *f).unwrap_or_else(|| panic!("no {name} scene"));
    let mut s = testing::fixtures();
    make(&mut s);
    change(&mut s);
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    rt
}

fn scene(name: &str) -> Runtime<Teams> {
    scene_with(name, |_| {})
}

/// Both message layouts: bubbles, and the flat column.
const LAYOUTS: [&str; 2] = ["parity-messages", "parity-messages-flat"];

/// Bring message `id`'s row into view and let it settle.
fn reveal(rt: &mut Runtime<Teams>, id: &str) {
    let key = format!("m-{id}");
    rt.update(|_, tx| tx.scroll_into_view(key.clone()));
    settle(rt);
}

/// The built elements of message `id`'s row.
fn row_elements(rt: &Runtime<Teams>, id: &str) -> Vec<ElementInfo> {
    let row = element(rt, &format!("m-{id}")).path;
    rt.elements().into_iter().filter(|e| e.path == row || e.path.starts_with(&format!("{row}/"))).collect()
}

/// The element keyed `key` in message `id`'s row, if it is built.
fn part(rt: &Runtime<Teams>, id: &str, key: &str) -> Option<ElementInfo> {
    row_elements(rt, id).into_iter().find(|e| e.key.as_deref() == Some(key))
}

fn part_of(rt: &Runtime<Teams>, id: &str, key: &str) -> ElementInfo {
    part(rt, id, key).unwrap_or_else(|| panic!("no {key} in m-{id}"))
}

/// The texts under `e`, run together.
fn words(rt: &Runtime<Teams>, e: &ElementInfo) -> String {
    rt.elements().into_iter().filter(|x| x.path == e.path || x.path.starts_with(&format!("{}/", e.path))).filter_map(|x| x.text).collect::<Vec<_>>().join(" ")
}

/// The pointer over the middle of `e`, and the frames after it.
fn hover(rt: &mut Runtime<Teams>, e: &ElementInfo) {
    rt.pointer_move(e.rect[0] + e.rect[2] / 2.0, e.rect[1] + e.rect[3] / 2.0);
    settle(rt);
}

#[test]
fn a_quote_of_our_own_message_is_headed_you() {
    for layout in LAYOUTS {
        let mut rt = scene(layout);
        reveal(&mut rt, QUOTES_ME);
        assert_eq!(part_of(&rt, QUOTES_ME, "q.who").text.as_deref(), Some("You"), "{layout}");
    }
    // Someone else's keeps their name (the showcase's reply quotes Sam).
    let mut rt = scene("pictures");
    reveal(&mut rt, "1761577800000");
    assert_eq!(part_of(&rt, "1761577800000", "q.who").text.as_deref(), Some("Sam Adeyemi"));
}

#[test]
fn a_message_on_its_way_is_faint_with_no_line_where_the_chat_has_no_receipts() {
    for layout in LAYOUTS {
        // No read position known (a channel, the notes chat): no Sending
        // line to come and go, the words faint instead.
        let mut rt = scene(layout);
        reveal(&mut rt, ON_ITS_WAY);
        assert!(part(&rt, ON_ITS_WAY, "receipt").is_none(), "{layout}: no line");
        let body = part_of(&rt, ON_ITS_WAY, "b0.0");
        assert!((body.opacity - 0.55).abs() < 0.01, "{layout}: faint, {}", body.opacity);
        // Where Sent will take its place, it says Sending and is whole.
        let mut rt = scene_with(layout, |s| {
            if let Some(conv) = s.m.write().panes[Pane::Main.ix()].conv.as_mut() {
                conv.reads.until = Some(0);
            }
        });
        reveal(&mut rt, ON_ITS_WAY);
        let receipt = part_of(&rt, ON_ITS_WAY, "receipt");
        assert_eq!(words(&rt, &receipt), "Sending", "{layout}");
        assert!((part_of(&rt, ON_ITS_WAY, "b0.0").opacity - 1.0).abs() < 0.01, "{layout}: whole");
    }
}

#[test]
fn a_forced_colour_is_noted_under_the_message_with_what_it_means_and_remove() {
    for layout in LAYOUTS {
        let mut rt = scene(layout);
        reveal(&mut rt, FORCED);
        let note = part_of(&rt, FORCED, "forced-colors");
        assert_eq!(words(&rt, &note), "Has a forced colour (#f9f8fb) Remove", "{layout}");
        let help = note.help.clone().unwrap_or_default();
        assert!(help.starts_with("Others see this message in that colour") && help.ends_with("which notifies the people it mentions again."), "{layout}: {help}");
        // Under the words, not among them.
        let body = part_of(&rt, FORCED, "b0.0");
        assert!(note.rect[1] >= body.rect[1] + body.rect[3], "{layout}: under the words: {:?} {:?}", note.rect, body.rect);
        let remove = part_of(&rt, FORCED, "forced-colors-remove");
        assert_eq!((remove.role, remove.label.as_deref()), ("button", Some("Remove forced colours")), "{layout}");
    }
    // Someone else's has no Remove and says whose doing it is; ours on its
    // way has none yet.
    let mut rt = scene_with("parity-messages", |s| {
        let mut model = s.m.write();
        if let Some(teams_rune::History::Known(messages)) = model.panes[Pane::Main.ix()].conv.as_mut().map(|c| &mut c.history) {
            for m in messages.iter_mut().filter(|m| m.id == QUOTES_ME || m.id == ON_ITS_WAY) {
                m.forced_colors = vec!["#f9f8fb".to_owned(), "#101010".to_owned()];
            }
        }
        model.panes[Pane::Main.ix()].rev += 1;
    });
    reveal(&mut rt, QUOTES_ME);
    let note = part_of(&rt, QUOTES_ME, "forced-colors");
    assert_eq!(words(&rt, &note), "Has a forced colour (#f9f8fb and 1 more)");
    assert_eq!(note.help.as_deref(), Some("The sender gave this message that colour. It is not drawn here."));
    assert!(part(&rt, QUOTES_ME, "forced-colors-remove").is_none());
    reveal(&mut rt, ON_ITS_WAY);
    assert!(part(&rt, ON_ITS_WAY, "forced-colors").is_some() && part(&rt, ON_ITS_WAY, "forced-colors-remove").is_none(), "none while it is on its way");
}

#[test]
fn a_runs_later_message_shows_its_time_under_the_pointer_only() {
    for layout in LAYOUTS {
        let mut rt = scene(layout);
        reveal(&mut rt, RUN_LATER);
        rt.pointer_move(5.0, 5.0);
        settle(&mut rt);
        let time = part_of(&rt, RUN_LATER, "run-time");
        assert_eq!(time.text.as_deref(), Some("11:30"), "{layout}");
        assert!(time.opacity < 0.01, "{layout}: unseen at rest, {}", time.opacity);
        let body = part_of(&rt, RUN_LATER, "b0.0");
        hover(&mut rt, &body);
        assert!(part_of(&rt, RUN_LATER, "run-time").opacity > 0.99, "{layout}: shown under the pointer");
    }
}

#[test]
fn reactions_sit_under_the_message_not_over_its_foot() {
    for layout in LAYOUTS {
        let mut rt = scene(layout);
        reveal(&mut rt, FORCED);
        let chip = part_of(&rt, FORCED, &format!("rx-{FORCED}-like"));
        let body = part_of(&rt, FORCED, "b0.0");
        let note = part_of(&rt, FORCED, "forced-colors");
        // Under the words and what is noted under them; in a bubble, clear
        // of its padding too (8 pt under its words).
        assert!(chip.rect[1] >= note.rect[1] + note.rect[3], "{layout}: {:?} under {:?}", chip.rect, note.rect);
        assert!(chip.rect[1] >= body.rect[1] + body.rect[3] + if layout.ends_with("flat") { 0.0 } else { 8.0 }, "{layout}");
    }
}

#[test]
fn a_long_bare_address_is_drawn_short_shown_whole_under_the_pointer_and_copied_whole() {
    for layout in LAYOUTS {
        let mut rt = scene(layout);
        reveal(&mut rt, QUOTES_ME);
        let body = part_of(&rt, QUOTES_ME, "b0.0");
        let text = body.text.clone().unwrap_or_default();
        assert!(text.contains(SHORT_ADDRESS) && !text.contains(LONG_ADDRESS), "{layout}: {text}");
        assert!(rt.find("link-tip").is_none(), "{layout}: no address until the pointer is on a link");
        // The whole message copies the address itself.
        let clipboard = rune::clipboard::memory();
        rt.use_clipboard(&clipboard);
        let key = format!("m-{QUOTES_ME}/b0.0");
        let len = text.len();
        rt.update(move |_, tx| tx.select_text(key.clone(), 0..len));
        rt.frame(1.0 / 60.0);
        rt.key(KeyEvent { key: Key::Command('c'), mods: Mods { cmd: true, ..Mods::default() } });
        rt.frame(1.0 / 60.0);
        let copied = clipboard.text().map(|t| t.to_string()).unwrap_or_default();
        assert!(copied.contains(LONG_ADDRESS) && !copied.contains('…'), "{layout}: {copied}");
    }
}

#[test]
fn a_title_and_site_preview_is_one_row_and_nothing_where_the_words_give_the_address() {
    for layout in LAYOUTS {
        let mut rt = scene(layout);
        reveal(&mut rt, LINKS);
        // The first link's address is in the message's words: no preview.
        assert!(part(&rt, LINKS, "link-0").is_none(), "{layout}");
        let row = part_of(&rt, LINKS, "link-1");
        assert!((row.rect[3] - 28.0).abs() < 1.0, "{layout}: one 28 pt row, {}", row.rect[3]);
        assert!(row.rect[2] <= 420.5, "{layout}: no wider than 420, {}", row.rect[2]);
        let title = part_of(&rt, LINKS, "link-title");
        let site = part_of(&rt, LINKS, "link-site");
        assert_eq!(site.text.as_deref(), Some("docs.example.com"), "{layout}");
        assert!(title.text.as_deref().is_some_and(|t| t.starts_with("Design review handbook")), "{layout}");
        // The long title gives way to the site, which stays whole in the row.
        assert!(site.rect[0] + site.rect[2] <= row.rect[0] + row.rect[2] && title.rect[0] + title.rect[2] <= site.rect[0], "{layout}: {:?} {:?} in {:?}", title.rect, site.rect, row.rect);
    }
    // With a description it is a card again (the notes chat's preview).
    let rt = scene("notes");
    let card = element(&rt, "link-0");
    assert!(card.rect[3] > 60.0 && (card.rect[2] - 360.0).abs() < 1.0, "{:?}", card.rect);
}

#[test]
fn a_picture_is_as_wide_as_the_reading_width_allows_with_a_hairline_and_a_mark_that_it_opens() {
    const PICTURE: &str = "1761664500000";
    for flat in [false, true] {
        let mut rt = scene_with("pictures", |s| s.m.write().prefs.own_bubbles = Some(!flat));
        reveal(&mut rt, PICTURE);
        rt.pointer_move(5.0, 5.0);
        settle(&mut rt);
        // 600 by 300 declared: the reading width (less a bubble's padding)
        // holds it, where 380 by 320 cut it to 380.
        let frame = part_of(&rt, PICTURE, "pic0");
        let widest = if flat { 560.0 } else { 536.0 };
        assert!((frame.rect[2] - widest).abs() < 0.5 && (frame.rect[3] - widest / 2.0).abs() < 0.5, "flat {flat}: {:?}", frame.rect);
        let mark = part_of(&rt, PICTURE, "pic-open0");
        assert!(mark.opacity < 0.01, "flat {flat}: the mark is unseen at rest");
        hover(&mut rt, &frame);
        let mark = part_of(&rt, PICTURE, "pic-open0");
        assert!(mark.opacity > 0.99, "flat {flat}: and shown under the pointer");
        assert!(mark.rect[0] + mark.rect[2] <= frame.rect[0] + frame.rect[2] && mark.rect[1] >= frame.rect[1], "flat {flat}: in its corner");
    }
}

#[test]
fn a_picture_keeps_to_a_narrow_pane() {
    const PICTURE: &str = "1761664500000";
    let make = testing::scenes().iter().find(|(n, _)| *n == "pictures").map(|(_, f)| *f).unwrap_or_else(|| panic!("no pictures scene"));
    let mut s = testing::fixtures();
    make(&mut s);
    let mut rt = testing::runtime_sized(s, (640.0, 700.0));
    settle(&mut rt);
    reveal(&mut rt, PICTURE);
    let pane = element(&rt, "pane-main").rect;
    let frame = part_of(&rt, PICTURE, "pic0");
    assert!(frame.rect[0] + frame.rect[2] <= pane[0] + pane[2] - 20.0, "inside the pane's gutter: {:?} in {pane:?}", frame.rect);
    assert!((frame.rect[2] / frame.rect[3] - 2.0).abs() < 0.02, "in proportion: {:?}", frame.rect);
}

#[test]
fn a_mention_of_us_is_told_from_the_rest() {
    // The renderer's rule, on the scene's message: our name is boxed,
    // Lena's is the name in the mention's tone alone.
    let rt = scene("parity-messages");
    let me = rt.state.m.read().me.name.clone();
    assert_eq!(me, "Alex Brandt");
    let html = rt.state.m.read().panes[0].conv.as_ref().and_then(|c| c.messages().iter().find(|m| m.id == QUOTES_ME).map(|m| m.html.clone())).unwrap_or_default();
    assert_eq!(teams_rune::html_view::own_mentions(&html, &me), vec!["Alex Brandt".to_owned()]);
    assert!(teams_rune::html_view::own_mentions(&html, "").is_empty(), "none while our name isn't known");
}
