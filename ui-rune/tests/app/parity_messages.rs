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
    // Someone else's keeps their name (the showcase's reply quotes Felix).
    let mut rt = scene("pictures");
    reveal(&mut rt, "1761577800000");
    assert_eq!(part_of(&rt, "1761577800000", "q.who").text.as_deref(), Some("Felix Calder"));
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
        let local = "2026-10-28T11:30:00Z".parse::<chrono::DateTime<chrono::Local>>().expect("fixture timestamp");
        assert_eq!(time.text, Some(local.format("%-I:%M").to_string()), "{layout}");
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
fn a_reaction_on_the_last_message_uses_the_space_above_the_composer() {
    const LAST: &str = "1761665700000";
    for bubbles in [false, true] {
        let mut rt = scene_with("showcase", |s| {
            s.note_typing(testing::SHOWCASE, "8:orgid:fx-sam", "Felix Calder", false);
            s.m.write().prefs.own_bubbles = Some(bubbles);
            if let Some(teams_rune::History::Known(messages)) = s.m.write().panes[0].conv.as_mut().map(|c| &mut c.history) {
                messages.last_mut().expect("last message").reactions.clear();
            }
        });
        let body = part_of(&rt, LAST, "b0.0").rect;
        rt.update(|s, _| {
            let mut m = s.m.write();
            if let Some(teams_rune::History::Known(messages)) = m.panes[0].conv.as_mut().map(|c| &mut c.history) {
                messages.last_mut().expect("last message").reactions.push(("laugh".into(), 1, false));
            }
            m.panes[0].rev += 1;
        });
        settle(&mut rt);
        let chip = part_of(&rt, LAST, &format!("rx-{LAST}-laugh")).rect;
        assert_eq!(part_of(&rt, LAST, "b0.0").rect, body, "bubbles {bubbles}: the words stay put");
        assert!(chip[1] + chip[3] < element(&rt, "composer").rect[1], "the reaction stays clear of the box");
        rt.update(|s, _| { s.note_typing(testing::SHOWCASE, "fx-mira", "Sloane Avery", true); });
        settle(&mut rt);
        let chip = part_of(&rt, LAST, &format!("rx-{LAST}-laugh")).rect;
        assert!(chip[1] + chip[3] <= element(&rt, "typing-tab").rect[1], "the typing tab still fits");
    }
}

#[test]
fn seen_moving_to_a_newer_message_keeps_the_previous_line_until_another_message_arrives() {
    const NEWER: &str = "1793187660000";
    for layout in LAYOUTS {
        let mut rt = scene_with(layout, |s| {
            let mut model = s.m.write();
            let conv = model.panes[0].conv.as_mut().expect("design review");
            conv.reads.until = FORCED.parse().ok();
            if let teams_rune::History::Known(messages) = &mut conv.history {
                let last = messages.last_mut().expect("our second message");
                last.pending = false;
                last.id = NEWER.to_owned();
            }
        });
        let row = format!("m-{FORCED}");
        let before = element(&rt, &row).rect[3];
        assert_eq!(words(&rt, &part_of(&rt, FORCED, "receipt")), "Seen");
        rt.update_if(|s, _| s.on_receipts(Pane::Main, testing::DESIGN_REVIEW, Ok(vec![("fx-mira".into(), 1_793_187_660_000)])));
        settle(&mut rt);
        assert!(part(&rt, FORCED, "receipt").is_none());
        assert!(words(&rt, &part_of(&rt, NEWER, "receipt")).starts_with("Seen"));
        assert_eq!(element(&rt, &row).rect[3], before, "{layout}: nothing moves");
        rt.update(|s, _| {
            let mut model = s.m.write();
            if let Some(teams_rune::History::Known(messages)) = model.panes[0].conv.as_mut().map(|c| &mut c.history) {
                let mut next = messages.last().expect("last message").clone();
                next.id = "1793187720000".into();
                messages.push(next);
            }
            model.panes[0].rev += 1;
        });
        settle(&mut rt);
        assert!(element(&rt, &row).rect[3] < before - 10.0, "{layout}: the old line closes");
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
        let link = part_of(&rt, LINKS, "link-open");
        assert_eq!(link.role, "link");
        assert!(link.focusable);
        let title = row_elements(&rt, LINKS).into_iter()
            .find(|e| e.path.starts_with(&link.path) && e.key.as_deref() == Some("label")).expect("Kit link title");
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
fn a_screenshot_uses_its_own_size_but_a_photograph_keeps_its_declared_size() {
    const ID: &str = "1761664800000";
    let mut rt = scene("showcase");
    let frame = |rt: &Runtime<Teams>| part_of(rt, ID, "pic0").rect;
    let size = |rt: &Runtime<Teams>| [frame(rt)[2], frame(rt)[3]];
    assert_eq!(size(&rt), [240.0, 160.0], "space reserved while it loads");
    for (page, height, expected) in [(false, 320, [240.0, 160.0]), (true, 320, [480.0, 320.0]), (true, 70, [480.0, 84.0])] {
        let image = image::RgbImage::from_fn(480, height, |x, y| {
            if page && y % 20 > 2 { image::Rgb([245, 245, 245]) } else { image::Rgb([x as u8, y as u8, (x + y) as u8]) }
        });
        let mut bytes = Vec::new();
        image.write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png).expect("fixture PNG");
        rt.update_if(move |s, _| s.on_picture(&teams_rune::Pic::Message("fx-img-2".into()), Ok(Some(bytes))));
        // The decoder supplies the image, then the worker samples it.
        for _ in 0..2 {
            rt.state.m.read().media.wait_decoding();
            settle(&mut rt);
        }
        assert_eq!(size(&rt), expected, "page {page}, height {height}");
    }
}

#[test]
fn a_mention_of_us_is_told_from_the_rest() {
    // The renderer's rule, on the scene's message: our name is boxed,
    // Clara's is the name in the mention's tone alone.
    let rt = scene("parity-messages");
    let me = rt.state.m.read().me.name.clone();
    assert_eq!(me, "Theo Hartley");
    let html = rt.state.m.read().panes[0].conv.as_ref().and_then(|c| c.messages().iter().find(|m| m.id == QUOTES_ME).map(|m| m.html.clone())).unwrap_or_default();
    assert_eq!(teams_rune::html_view::own_mentions(&html, &me), vec!["Theo Hartley".to_owned()]);
    assert!(teams_rune::html_view::own_mentions(&html, "").is_empty(), "none while our name isn't known");
}

#[test]
fn a_links_address_is_shown_whole_by_it_while_the_pointer_is_on_it() {
    let mut rt = scene("parity-messages-flat");
    reveal(&mut rt, QUOTES_ME);
    let body = part_of(&rt, QUOTES_ME, "b0.0");
    // Its second line begins inside the address.
    assert!(body.rect[3] > 40.0, "the address wraps: {:?}", body.rect);
    let (x, y) = (body.rect[0] + 40.0, body.rect[1] + body.rect[3] * 0.75);
    rt.pointer_move(x - 2.0, y);
    settle(&mut rt);
    rt.pointer_move(x, y);
    settle(&mut rt);
    let tip = element(&rt, "link-tip");
    assert_eq!(tip.backdrop_blur, 3.0);
    assert_eq!(words(&rt, &tip), LONG_ADDRESS);
    // By the link, inside the transcript, clear of the pointer's line.
    let pane = element(&rt, "pane-main").rect;
    assert!(tip.rect[0] >= pane[0] && tip.rect[0] + tip.rect[2] <= pane[0] + pane[2], "{:?} in {pane:?}", tip.rect);
    assert!(tip.rect[1] >= y + 12.0 || tip.rect[1] + tip.rect[3] <= y - 12.0, "{:?} off the line at {y}", tip.rect);
    // Along the link it stays put.
    rt.pointer_move(x + 30.0, y);
    settle(&mut rt);
    assert_eq!(element(&rt, "link-tip").rect, tip.rect);
    rt.update(|s, _| s.m.write().prefs.streamer_mode = true);
    settle(&mut rt);
    assert!(rt.find("link-tip").is_none(), "hide the address in streamer mode");
    rt.update(|s, _| s.m.write().prefs.streamer_mode = false);
    settle(&mut rt);
    // Off the text it goes.
    rt.pointer_move(5.0, 5.0);
    settle(&mut rt);
    assert!(rt.find("link-tip").is_none());
}

#[test]
fn a_videos_controls_are_there_before_it_plays() {
    use teams_rune::rec_scenes::notes_with_media;
    let mut rt = testing::runtime(notes_with_media());
    settle(&mut rt);
    testing::tap(&mut rt, "file-1761751000000-0");
    settle(&mut rt);
    // Offline nothing is fetched and the tile says so: the strip is there
    // all the same, at nothing of nothing, as the GPUI app's.
    assert!(rt.find("video-status").is_some() && rt.find("video-controls").is_some());
    assert_eq!(element(&rt, "video-time").text.as_deref(), Some("0:00 / 0:00"));
}

/// The fixtures' channel: Oliver's post with three replies, Camille's with
/// none, ours with one, and the scene's post with a bold first line.
const INCIDENT_POST: &str = "1761740000000";
const QUIET_POST: &str = "1761743600000";
const OUR_POST: &str = "1761747200000";
const TITLED_POST: &str = "1761750800000";
const CHANNELS: [&str; 2] = ["parity-channel", "parity-channel-flat"];

#[test]
fn a_posts_footer_says_view_n_replies_with_who_answered_and_when() {
    for layout in CHANNELS {
        let mut rt = scene(layout);
        reveal(&mut rt, INCIDENT_POST);
        let pill = part_of(&rt, INCIDENT_POST, &format!("th-{INCIDENT_POST}"));
        assert_eq!(pill.role, "button", "{layout}");
        assert!(pill.label.as_deref().is_some_and(|l| l.starts_with("View 3 replies, last reply ")), "{layout}: {:?}", pill.label);
        assert_eq!(part_of(&rt, INCIDENT_POST, "replies").text.as_deref(), Some("View 3 replies"), "{layout}");
        assert!(part_of(&rt, INCIDENT_POST, "last-reply").text.as_deref().is_some_and(|t| t.starts_with("Last reply ")), "{layout}");
        // The faces of who answered, the latest first, each once.
        let faces = part_of(&rt, INCIDENT_POST, "repliers");
        // (Their initials, no pictures having come: Theo Hartley, Oliver
        // Sterling, Clara Whitmore.)
        let who: Vec<String> = rt.elements().into_iter().filter(|e| e.path.starts_with(&format!("{}/", faces.path))).filter_map(|e| e.text).collect();
        assert_eq!(who, vec!["TH", "OS", "CW"], "{layout}");
        // Under the post's words, inside its card, its glyph at their edge.
        let body = part_of(&rt, INCIDENT_POST, "b0.0");
        assert!(pill.rect[1] >= body.rect[1] + body.rect[3], "{layout}: under the words");
        assert!((pill.rect[0] + 8.0 - body.rect[0]).abs() < 1.0, "{layout}: its glyph at the words' edge: {:?} {:?}", pill.rect, body.rect);
        // A post no one has answered offers to start it, quietly: no
        // faces, no time.
        reveal(&mut rt, QUIET_POST);
        assert_eq!(part_of(&rt, QUIET_POST, "replies").text.as_deref(), Some("Reply"), "{layout}");
        assert!(part(&rt, QUIET_POST, "repliers").is_none() && part(&rt, QUIET_POST, "last-reply").is_none(), "{layout}");
        // One reply is counted as one.
        reveal(&mut rt, OUR_POST);
        assert_eq!(part_of(&rt, OUR_POST, "replies").text.as_deref(), Some("View 1 reply"), "{layout}");
    }
}

#[test]
fn a_channels_post_is_a_card_under_its_author_with_its_bold_first_line_as_its_title() {
    for layout in CHANNELS {
        let mut rt = scene(layout);
        let t = teams_rune::look::Look::current();
        for post in [INCIDENT_POST, OUR_POST, TITLED_POST] {
            reveal(&mut rt, post);
            // The card: the post's ground, holding its author, its words
            // and its footer, as wide as the column.
            let card = row_elements(&rt, post).into_iter().find(|e| e.fill == t.kit.c.layer_01 && e.radius == 10.0).unwrap_or_else(|| panic!("{layout}: no card for {post}"));
            let inside = |e: &ElementInfo| e.rect[0] >= card.rect[0] && e.rect[0] + e.rect[2] <= card.rect[0] + card.rect[2] + 0.5 && e.rect[1] >= card.rect[1] && e.rect[1] + e.rect[3] <= card.rect[1] + card.rect[3] + 0.5;
            assert!(inside(&part_of(&rt, post, "hdr")) && inside(&part_of(&rt, post, "b0.0")) && inside(&part_of(&rt, post, &format!("th-{post}"))), "{layout}: {post}'s parts in its card");
            assert!(card.rect[2] > 600.0, "{layout}: the column's width, {}", card.rect[2]);
        }
        // Ours is in the feed with everyone's, headed "You": never a
        // bubble on the right.
        assert_eq!(part_of(&rt, OUR_POST, "hdr").text.as_deref(), Some("You"), "{layout}");
        let (ours, theirs) = (part_of(&rt, OUR_POST, "b0.0"), part_of(&rt, TITLED_POST, "b0.0"));
        assert!((ours.rect[0] - theirs.rect[0]).abs() < 0.5, "{layout}: down the same column");
        // A bold first line alone on its line is the post's title, a line
        // of its own, heavier, the body after it.
        assert_eq!(theirs.text.as_deref(), Some("Release notes for today"), "{layout}");
        assert_eq!(part_of(&rt, TITLED_POST, "b0.1").text.as_deref(), Some("The build is out and the docs are current."), "{layout}");
    }
}

#[test]
fn what_a_forward_carries_is_boxed_under_who_it_is_from() {
    const FORWARD: &str = "1793187300044";
    for layout in LAYOUTS {
        let mut rt = scene(layout);
        let t = teams_rune::look::Look::current();
        reveal(&mut rt, FORWARD);
        // The message sent with it, then the box: who it is from (the
        // Forward glyph, their face, their name, when), what was
        // forwarded, and its file.
        let (ours, theirs) = (part_of(&rt, FORWARD, "b0.0"), part_of(&rt, FORWARD, "b1.0"));
        assert_eq!(ours.text.as_deref(), Some("For Thursday."), "{layout}");
        assert_eq!(theirs.text.as_deref(), Some("The palette notes are final: two greys go, the accent stays."), "{layout}");
        let head = part_of(&rt, FORWARD, "forwarded");
        assert_eq!(part_of(&rt, FORWARD, "forwarded-name").text.as_deref(), Some("Camille Durand"), "{layout}");
        assert!(part(&rt, FORWARD, "forwarded-time").is_some(), "{layout}");
        assert!(rt.elements().iter().any(|e| e.path.starts_with(&format!("{}/", head.path)) && e.text.as_deref() == Some("CD")), "{layout}: their face (their initials, no picture having come)");
        let boxed = row_elements(&rt, FORWARD).into_iter().filter(|e| e.fill == t.inset && e.radius == 8.0).max_by(|a, b| a.rect[3].total_cmp(&b.rect[3])).unwrap_or_else(|| panic!("{layout}: no box"));
        let inside = |e: &ElementInfo| e.rect[1] >= boxed.rect[1] && e.rect[1] + e.rect[3] <= boxed.rect[1] + boxed.rect[3] + 0.5 && e.rect[0] >= boxed.rect[0];
        assert!(inside(&head) && inside(&theirs), "{layout}: the heading and the words in the box");
        assert!(ours.rect[1] + ours.rect[3] <= boxed.rect[1], "{layout}: the sender's own words over it");
        assert!(head.rect[1] < theirs.rect[1], "{layout}: headed by who it is from");
        let file = row_elements(&rt, FORWARD).into_iter().find(|e| e.text.as_deref() == Some("palette-notes.pdf")).unwrap_or_else(|| panic!("{layout}: no file"));
        assert!(inside(&file), "{layout}: its file in the box, under its words");
        assert!(file.rect[1] > theirs.rect[1], "{layout}");
        // No arrow drawn as a letter anywhere.
        assert!(!row_elements(&rt, FORWARD).iter().filter_map(|e| e.text.as_deref()).any(|t| t.contains('↪')), "{layout}");
    }
    // A forward whose body has no quote of its own (the showcase's): the
    // same line heads the message.
    let mut rt = scene("pictures");
    reveal(&mut rt, "1761664200000");
    let head = part_of(&rt, "1761664200000", "forwarded");
    let body = part_of(&rt, "1761664200000", "b0.0");
    assert!(head.rect[1] + head.rect[3] <= body.rect[1] + 12.0 && head.rect[1] < body.rect[1], "over the message: {:?} {:?}", head.rect, body.rect);
    assert_eq!(part_of(&rt, "1761664200000", "forwarded-name").text.as_deref(), Some("Camille Durand"));
}

#[test]
fn a_meetings_call_is_one_line_once_ended_and_says_started_with_join_while_it_runs() {
    const STARTED: &str = "1761579000000";
    const ENDED: &str = "1761580500000";
    let mut rt = scene("showcase");
    reveal(&mut rt, ENDED);
    // Its started line folds into the ended one.
    assert!(part(&rt, STARTED, "call-line").is_none(), "the started line of a call that ended draws nothing");
    let started = element(&rt, &format!("m-{STARTED}"));
    assert!(started.rect[3] < 1.0, "and takes no room: {:?}", started.rect);
    let line = part_of(&rt, ENDED, "call-line");
    assert_eq!(part_of(&rt, ENDED, "call-name").text.as_deref(), Some("Meeting ended"));
    // From its start to its end, and how long it ran.
    let span = part_of(&rt, ENDED, "call-span").text.unwrap_or_default();
    let end = chrono::DateTime::parse_from_rfc3339("2025-10-27T15:55:00.000Z").map(|d| d.with_timezone(&chrono::Local)).unwrap_or_else(|e| panic!("{e}"));
    let start = end - chrono::Duration::seconds(1436);
    assert_eq!(span, format!("{} – {}", start.format("%-I:%M"), end.format("%-I:%M %p")));
    assert_eq!(part_of(&rt, ENDED, "call-length").text.as_deref(), Some("23m 56s"));
    assert!(part(&rt, ENDED, "call-recording").is_none() && part(&rt, ENDED, "transcript-join").is_none(), "no recording of it here, nothing to join");
    // Across the column, its pieces centred.
    let column = element(&rt, &format!("m-{ENDED}")).rect;
    let name = part_of(&rt, ENDED, "call-name").rect;
    assert!(line.rect[2] > 400.0 && name[0] > column[0] + 100.0, "centred across the column: {name:?} in {column:?}");
}

#[cfg(feature = "calls")]
#[test]
fn a_running_meetings_line_has_its_time_in_words_and_join_and_an_ended_one_its_recording() {
    // Running a little over twelve minutes (the `meeting-running` scene).
    let mut rt = scene("meeting-running");
    for _ in 0..70 {
        rt.frame(1.0 / 60.0);
    }
    let live = rt.state.m.read().call.live_meeting.as_ref().map(|l| l.started_ms.to_string()).unwrap_or_else(|| panic!("no running meeting"));
    reveal(&mut rt, &live);
    assert_eq!(part_of(&rt, &live, "call-name").text.as_deref(), Some("Meeting started"));
    assert_eq!(part_of(&rt, &live, "call-live").text.as_deref(), Some("12 min"), "for how long, in words, as the header says it");
    let join = part_of(&rt, &live, "transcript-join");
    assert_eq!(words(&rt, &join), "Join");

    // An ended call recorded on this computer leads to its recording.
    let mut rt = scene_with("showcase", |s| {
        let recorded = |id: &str, thread: Option<&str>, started: &str, transcript: bool| teams_core::recordings::Entry {
            id: id.to_owned(),
            dir: std::path::PathBuf::from("/nowhere").join(id),
            title: "Showcase".to_owned(),
            thread: thread.map(str::to_owned),
            me: "Theo Hartley".to_owned(),
            started: started.to_owned(),
            ended: None,
            participants: Vec::new(),
            seconds: 1436,
            has_share: false,
            has_transcript: transcript,
        };
        // One of another chat at the same time, and this chat's.
        s.ui.recordings.entries = vec![recorded("other", Some("19:fx-other@thread.v2"), "2025-10-27T15:32:00.000Z", false), recorded("fx-rec", Some(testing::SHOWCASE), "2025-10-27T15:31:10.000Z", true)];
    });
    reveal(&mut rt, "1761580500000");
    let recording = part_of(&rt, "1761580500000", "call-recording");
    assert_eq!(words(&rt, &recording), "Recording and transcript");
}

#[test]
fn a_days_label_is_a_pill_on_its_rule_and_stays_at_the_top_once_the_rule_has_scrolled_away() {
    let mut rt = scene("showcase");
    // The fade under the header is there whatever is scrolled.
    assert!(rt.find("top-fade").is_some());
    // At its newest, the first message in view is well into Oct 28: that
    // day is pinned at the top, on what floats (opaque or glass), clear
    // of the header.
    let pill = element(&rt, "top-day");
    assert_eq!(pill.backdrop_blur, 3.0);
    assert_eq!(words(&rt, &pill), "Oct 28, 2025");
    let pane = element(&rt, "pane-main").rect;
    assert!((pill.rect[0] + pill.rect[2] / 2.0 - (pane[0] + pane[2] / 2.0)).abs() < 1.0, "centred: {:?} in {pane:?}", pill.rect);
    assert!((pill.rect[1] - pane[1] - 6.0).abs() < 1.0 && (pill.rect[3] - 22.0).abs() < 0.5, "6 pt under the header, 22 tall: {:?}", pill.rect);
    assert!(pill.fill.a > 0.0, "on a ground of its own: the messages scroll behind it");
    // At the very top the first message heads its day under its own
    // divider: nothing is pinned, and the divider's label is the same
    // pill on its rule.
    rt.update(|s, tx| {
        s.jump_to_message(Pane::Main, "1761577200000");
        s.advance_jumps(tx);
    });
    settle(&mut rt);
    rt.update(|_, tx| tx.scroll_into_view("m-1761577200000".to_owned()));
    settle(&mut rt);
    assert!(rt.find("top-day").is_none(), "the day's own divider is in view");
    let divider = part_of(&rt, "1761577200000", "day");
    assert_eq!(words(&rt, &divider), "Oct 27, 2025");
    let label = part_of(&rt, "1761577200000", "day-label");
    assert!((label.rect[0] + label.rect[2] / 2.0 - (divider.rect[0] + divider.rect[2] / 2.0)).abs() < 1.0, "in the rule's middle");
}

#[test]
fn the_day_pins_as_its_divider_scrolls_off_with_the_first_message_still_in_view() {
    const FIRST: &str = "1761577200000";
    let mut rt = scene("showcase-top");
    let [x, y, w, h] = element(&rt, "transcript").rect;
    let at = (x + w / 2.0, y + h / 2.0);
    rt.pointer_move(at.0, at.1);
    frames(&mut rt, 0.1);
    assert!(rt.find("top-day").is_none());
    for delta in [-45.0, 45.0] {
        rt.wheel_event(rune::WheelEvent::new(0.0, delta).at(at.0, at.1).precise(true));
        frames(&mut rt, 0.1);
        let row = element(&rt, &format!("m-{FIRST}")).rect;
        assert!(row[1] + row[3] > y + 30.0, "still reading the first message");
        let divider = part_of(&rt, FIRST, "day").rect;
        if delta < 0.0 {
            assert!(divider[1] + divider[3] < y, "the divider {divider:?} has left the viewport starting at {y}");
            let day = element(&rt, "top-day");
            assert_eq!(words(&rt, &day), "Oct 27, 2025");
            assert_eq!(day.opacity, 1.0, "visible on the very first wheel event");
        } else {
            assert!((divider[1] - y).abs() < 0.5, "divider {divider:?} at the viewport starting at {y}");
            assert!(rt.find("top-day").is_none(), "row {row:?} at the viewport top {y} needs no pill");
        }
    }
    // A programmatic jump back to the beginning also removes the pill.
    for offset in [45.0, 0.0] {
        rt.update(|_, tx| tx.scroll_to_instant(Pane::Main.transcript_key(), 0.0, offset));
        settle(&mut rt);
        assert_eq!(rt.find("top-day").is_some(), offset > 0.0, "jump to {offset}");
    }
}

/// `secs` of frames, sixty a second.
fn frames(rt: &mut Runtime<Teams>, secs: f64) {
    for _ in 0..(secs * 60.0).round() as usize {
        rt.frame(1.0 / 60.0);
    }
}

#[test]
fn the_days_pill_shows_only_while_the_transcript_scrolls_and_fades_with_its_scrollbar() {
    const HOLD: f64 = 0.75;
    const FADE: f64 = 0.35;
    let mut rt = scene("showcase");
    frames(&mut rt, 0.1);
    // At rest the line under it is whole (Augie, 2026-12-12: the pill sat
    // over the top message of every still).
    assert_eq!(element(&rt, "top-day").opacity, 0.0, "hidden at rest");
    let (x, y) = rt.find("pane-main").unwrap_or_default();
    rt.pointer_move(x, y);
    rt.wheel(x, y, 120.0);
    frames(&mut rt, 2.0 / 60.0);
    // One element throughout: the jump button coming in before it doesn't
    // make it anew, faded in from nothing.
    assert_eq!(element(&rt, "top-day").opacity, 1.0, "shown as the scroll starts");
    frames(&mut rt, 0.1);
    let pill = element(&rt, "top-day");
    assert_eq!(pill.backdrop_blur, 3.0);
    assert_eq!(words(&rt, &pill), "Oct 28, 2025");
    assert_eq!(pill.opacity, 1.0, "shown while scrolled");
    frames(&mut rt, HOLD - 0.15);
    assert_eq!(element(&rt, "top-day").opacity, 1.0, "held");
    frames(&mut rt, 0.15 + FADE / 3.0);
    let bar = rt.elements().into_iter().find(|e| e.path.contains("/pane-main/") && e.path.ends_with("/transcript-scroll-area/scroll-bar")).expect("main transcript scrollbar");
    assert!(bar.opacity > 0.0 && bar.opacity < 1.0, "fading: {}", bar.opacity);
    assert!((element(&rt, "top-day").opacity - bar.opacity).abs() < 0.01, "same fade");
    frames(&mut rt, FADE);
    assert_eq!(element(&rt, "top-day").opacity, 0.0, "faded with the scrollbar");
}

/// Scene `name` in a window `size`, settled.
fn scene_sized(name: &str, size: (f32, f32)) -> Runtime<Teams> {
    let make = testing::scenes().iter().find(|(n, _)| *n == name).map(|(_, f)| *f).unwrap_or_else(|| panic!("no {name} scene"));
    let mut s = testing::fixtures();
    make(&mut s);
    let mut rt = testing::runtime_sized(s, size);
    settle(&mut rt);
    rt
}

/// The header's parts keep to the bar: its actions inside it at its right
/// edge, what is beside the title ending before them.
fn header_holds(rt: &Runtime<Teams>, what: &str) {
    let bar = element(rt, "toolbar").rect;
    let trailing = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("trailing") && e.path.contains("toolbar")).unwrap_or_else(|| panic!("{what}: no trailing slot"));
    let heading = element(rt, "heading").rect;
    assert!(trailing.rect[0] >= bar[0] && trailing.rect[0] + trailing.rect[2] <= bar[0] + bar[2] + 0.5, "{what}: the actions in the bar: {:?} in {bar:?}", trailing.rect);
    assert!(heading[0] + heading[2] <= trailing.rect[0] + 0.5, "{what}: the title's side ends before the actions: {heading:?} {:?}", trailing.rect);
    // Every word of the header is inside the bar.
    for e in rt.elements().into_iter().filter(|e| e.path.contains("toolbar") && e.text.is_some()) {
        assert!(e.visible[2] > 0.0 && e.rect[0] >= bar[0] - 0.5 && e.rect[0] + e.rect[2] <= bar[0] + bar[2] + 0.5, "{what}: {:?} in the bar: {:?} in {bar:?}", e.text, e.rect);
    }
}

#[test]
fn a_persons_header_has_presence_by_the_name_and_labelled_call_and_add_people_at_the_edge() {
    let rt = scene("parity-person-header");
    let (title, presence) = (element(&rt, "chat-title").rect, element(&rt, "dm-presence").rect);
    assert_eq!(element(&rt, "dm-presence-label").text.as_deref(), Some("Available"));
    assert!(presence[0] >= title[0] + title[2] && presence[0] - (title[0] + title[2]) < 40.0, "by the name: {presence:?} after {title:?}");
    let (call, add) = (element(&rt, "dm-call-btn"), element(&rt, "dm-add-people-btn"));
    assert_eq!((words(&rt, &call).as_str(), words(&rt, &add).as_str()), ("Call", "Add people"), "labelled");
    assert!(call.rect[0] > presence[0] + presence[2] + 100.0 && add.rect[0] >= call.rect[0] + call.rect[2], "at the bar's right edge, Call first: {:?} {:?}", call.rect, add.rect);
    header_holds(&rt, "a person's");
    // Narrow, they are their glyphs alone, their labels their tooltips,
    // and nothing runs over the title or off the bar.
    let rt = scene_sized("parity-person-header", (720.0, 600.0));
    let (call, add) = (element(&rt, "dm-call-btn"), element(&rt, "dm-add-people-btn"));
    assert_eq!((words(&rt, &call).as_str(), call.help.as_deref(), add.help.as_deref()), ("", Some("Call"), Some("Add people")));
    header_holds(&rt, "a person's, narrow");
}

#[test]
fn a_groups_header_has_call_and_its_members_count_which_lists_them_beside_the_messages() {
    let mut rt = scene("compose");
    let (call, members) = (element(&rt, "group-call-btn"), element(&rt, "members-count"));
    assert_eq!((words(&rt, &call).as_str(), words(&rt, &members).as_str()), ("Call", "4 members"));
    assert!(call.rect[0] + call.rect[2] <= members.rect[0] + 0.5, "Call first among the actions");
    assert!(rt.find("meeting-details").is_none() && rt.find("meeting-next").is_none(), "a group has no meeting to show");
    header_holds(&rt, "a group's");
    // The count opens the list beside the messages, and closes it.
    assert!(rt.find("members-panel").is_none());
    testing::tap(&mut rt, "members-count");
    settle(&mut rt);
    let (panel, main) = (element(&rt, "members-panel").rect, element(&rt, "pane-main").rect);
    assert!((panel[2] - 240.0).abs() < 0.5 && (main[0] + main[2] - panel[0]).abs() < 1.0, "240 wide, beside the transcript: {panel:?} {main:?}");
    assert!(rt.state.ui.layers.members_menu.is_none(), "not the menu");
    assert!(rt.state.m.read().people.visible.iter().any(|id| id == "fx-lena"), "their presence asked for as it opened");
    testing::tap(&mut rt, "members-count");
    settle(&mut rt);
    assert!(rt.find("members-panel").is_none(), "closed by the same button");
    // In a window with no room for both, it opens the members menu.
    let mut rt = scene_sized("compose", (700.0, 600.0));
    header_holds(&rt, "a group's, narrow");
    testing::tap(&mut rt, "members-count");
    settle(&mut rt);
    assert!(rt.find("members-panel").is_none() && rt.state.ui.layers.members_menu.is_some());
}

#[test]
fn the_members_panel_yields_to_a_narrow_transcript_without_forgetting_the_preference() {
    let mut rt = scene_sized("parity-members", (720.0, 480.0));
    assert!(rt.find("members-panel").is_none());
    assert!(rt.state.members_panel_on());
    rt.set_viewport((1100.0, 760.0), 1.0);
    settle(&mut rt);
    assert!(rt.find("members-panel").is_some());
}

#[test]
fn the_members_panel_lists_who_is_around_first_with_presence_and_leads_to_the_menu() {
    for dark in [true, false] {
        let make = testing::scenes().iter().find(|(n, _)| *n == "parity-members").map(|(_, f)| *f).unwrap_or_else(|| panic!("no scene"));
        let mut s = testing::fixtures();
        make(&mut s);
        let mut rt = testing::runtime_with(s, dark);
        settle(&mut rt);
        let panel = element(&rt, "members-panel");
        let said: Vec<String> = rt.elements().into_iter().filter(|e| e.path.starts_with(&format!("{}/", panel.path))).filter_map(|e| e.text).filter(|t| t.chars().count() > 2).collect();
        // Us first among who is around, then by name; who is busy says
        // so; who is not around after, with no status.
        assert_eq!(said, ["ONLINE  ·  3", "Theo Hartley", "you", "Clara Whitmore", "Busy", "Sloane Avery", "OFFLINE  ·  1", "Felix Calder"], "dark {dark}");
        // A row lights under the pointer, and its cut name is its tooltip.
        let lena = element(&rt, "person-anchor-panel-fx-lena");
        assert_eq!((lena.role, lena.help.as_deref()), ("listitem", Some("Clara Whitmore")), "dark {dark}");
        hover(&mut rt, &lena);
        assert!(element(&rt, "person-anchor-panel-fx-lena").hover > 0.0, "dark {dark}: lit under the pointer");
        // Its own button opens the members menu (add, name, leave).
        let manage = element(&rt, "members-panel-menu");
        assert_eq!(manage.help.as_deref(), Some("Manage members"), "dark {dark}");
        assert!(manage.rect[0] >= panel.rect[0] && manage.rect[0] + manage.rect[2] <= panel.rect[0] + panel.rect[2], "dark {dark}: in the panel's corner");
        testing::tap(&mut rt, "members-panel-menu");
        settle(&mut rt);
        assert!(rt.state.ui.layers.members_menu.is_some() && rt.find("members-leave").is_some(), "dark {dark}");
    }
    // A thread opened in that place takes it: the panel gives way.
    let mut rt = scene("parity-channel");
    rt.update(|s, _| {
        s.m.write().prefs.extra.insert("members_panel".to_owned(), serde_json::Value::Bool(true));
    });
    settle(&mut rt);
    assert!(rt.find("members-panel").is_none(), "a channel lists no members beside it");
}

#[test]
fn a_meetings_header_says_when_it_next_is_with_join_and_meeting_details() {
    let mut rt = scene("parity-meeting-header");
    // Five minutes before it starts: when, and the way in.
    assert_eq!(element(&rt, "meeting-next").text.as_deref(), Some("Next: today, 10:25 AM"));
    let (join, details, members) = (element(&rt, "meeting-join-soon"), element(&rt, "meeting-details"), element(&rt, "members-count"));
    assert_eq!((words(&rt, &join).as_str(), words(&rt, &details).as_str(), words(&rt, &members).as_str()), ("Join", "Meeting details", "3 members"));
    assert!(rt.find("group-call-btn").is_none(), "a meeting's chat has Join, not a group's Call");
    assert!(join.rect[0] + join.rect[2] <= details.rect[0] + 0.5 && details.rect[0] + details.rect[2] <= members.rect[0] + 0.5, "Join, Meeting details, members");
    header_holds(&rt, "a meeting's");
    // Meeting details opens its event.
    testing::tap(&mut rt, "meeting-details");
    settle(&mut rt);
    assert_eq!(rt.state.ui.layers.event_modal.as_ref().map(|m| m.event.subject.as_str()), Some("Weekly planning"));
    // Narrow, the actions are their glyphs and the bar still holds.
    let rt = scene_sized("parity-meeting-header", (760.0, 600.0));
    assert_eq!(element(&rt, "meeting-details").help.as_deref(), Some("Meeting details"));
    header_holds(&rt, "a meeting's, narrow");
    // More than ten minutes off there is no Join yet, and once it is over
    // nothing is next.
    let rt = scene_with("parity-meeting-header", |s| {
        for e in s.m.write().calendar.events.iter_mut() {
            e.start = e.start.map(|at| at + chrono::Duration::hours(26));
            e.end = e.end.map(|at| at + chrono::Duration::hours(26));
        }
    });
    assert_eq!(element(&rt, "meeting-next").text.as_deref(), Some("Next: tomorrow, 12:25 PM"));
    assert!(rt.find("meeting-join-soon").is_none() && rt.find("meeting-details").is_some());
    let rt = scene_with("parity-meeting-header", |s| {
        for e in s.m.write().calendar.events.iter_mut() {
            e.start = e.start.map(|at| at - chrono::Duration::hours(3));
            e.end = e.end.map(|at| at - chrono::Duration::hours(3));
        }
    });
    assert!(rt.find("meeting-next").is_none() && rt.find("meeting-join-soon").is_none() && rt.find("meeting-details").is_some(), "the last there was is still its details");
}

#[cfg(feature = "calls")]
#[test]
fn a_running_meetings_header_says_live_and_for_how_long_with_who_is_in_it() {
    let mut rt = scene("meeting-running");
    for _ in 0..70 {
        rt.frame(1.0 / 60.0);
    }
    let live = element(&rt, "meeting-live");
    assert_eq!(words(&rt, &live), "Live · 12 min");
    assert!(rt.find("meeting-next").is_none(), "the clock and Join say that it is on");
    let (join, members) = (element(&rt, "join-meeting"), element(&rt, "members-count"));
    assert_eq!(words(&rt, &join), "Join");
    // Who is in it, in the members' place: their faces and their number.
    assert_eq!(element(&rt, "meeting-count").text.as_deref(), Some("3 in call"));
    assert!(testing::keys(&rt, "meeting-faces").len() == 1 && element(&rt, "meeting-faces").path.starts_with(&members.path));
    assert!(join.rect[0] + join.rect[2] <= members.rect[0] + 0.5);
    header_holds(&rt, "a running meeting's");

    rt.set_viewport((720.0, 480.0), 1.0);
    settle(&mut rt);
    assert_eq!(element(&rt, "meeting-count").text.as_deref(), Some("3"));
    assert_eq!(element(&rt, "members-count").help.as_deref(), Some("In the call"));
    assert!(element(&rt, "chat-title").rect[2] >= 64.0);
    header_holds(&rt, "a running meeting's, narrow");
}

#[test]
fn a_posts_footer_keeps_to_its_card_beside_an_open_thread() {
    let mut rt = scene("thread");
    reveal(&mut rt, INCIDENT_POST);
    let t = teams_rune::look::Look::current();
    let card = row_elements(&rt, INCIDENT_POST).into_iter().find(|e| e.fill == t.kit.c.layer_01 && e.radius == 10.0).unwrap_or_else(|| panic!("no card"));
    let pill = part_of(&rt, INCIDENT_POST, &format!("th-{INCIDENT_POST}"));
    // Washed in the accent while its thread is open, and inside the card
    // however narrow the channel is beside the thread.
    assert!(pill.fill.a > 0.0, "lit while its thread is open");
    assert!(pill.rect[0] + pill.rect[2] <= card.rect[0] + card.rect[2] + 0.5, "{:?} in {:?}", pill.rect, card.rect);
    assert_eq!(part_of(&rt, INCIDENT_POST, "replies").text.as_deref(), Some("View 3 replies"), "the count whole");
}

#[test]
fn a_message_with_a_list_keeps_its_hover_bar_at_its_bubble() {
    const LIST: &str = "1761577200000";
    let mut rt = scene("showcase-top");
    reveal(&mut rt, LIST);
    let body = part_of(&rt, LIST, "b0.0");
    hover(&mut rt, &body);
    let bar = element(&rt, &format!("bar-{LIST}"));
    let column = element(&rt, &format!("m-{LIST}")).rect;
    // At the bubble's corner (560 wide at most), not the column's far edge.
    assert!(bar.rect[0] + bar.rect[2] <= body.rect[0] - 12.0 + 560.0 + 24.0, "{:?} by the bubble from {:?}", bar.rect, body.rect);
    assert!(bar.rect[0] + bar.rect[2] < column[0] + column[2] - 60.0, "{:?} short of the column's edge {column:?}", bar.rect);
}

#[test]
fn a_short_list_in_the_flat_column_has_its_hover_bar_by_its_words() {
    const LIST: &str = "1761577200000";
    let mut rt = scene_with("showcase-top", |s| {
        let mut model = s.m.write();
        model.prefs.own_bubbles = Some(false);
        if let Some(teams_rune::History::Known(messages)) = model.panes[0].conv.as_mut().map(|c| &mut c.history) {
            messages[0].html = "<ul><li>One short line</li><li>Two</li></ul>".into();
        }
    });
    reveal(&mut rt, LIST);
    let body = part_of(&rt, LIST, "b0.0");
    assert!(body.rect[3] < 30.0, "the item fits on one line");
    rt.pointer_move(body.rect[0] + 4.0, body.rect[1] + 4.0);
    let key = format!("bar-{LIST}");
    let first = (0..5).find_map(|_| {
        rt.frame(1.0 / 60.0);
        rt.find(&key).map(|_| element(&rt, &key).rect)
    }).expect("bar on hover");
    settle(&mut rt);
    let bar = element(&rt, &key);
    assert_eq!(first, bar.rect, "the toolbar must be in place on its first frame");
    assert!((bar.rect[0] - body.rect[0]).abs() < 24.0, "bar {:?} over the list {:?}", bar.rect, body.rect);
}

#[test]
fn nested_list_items_wrap_inside_the_narrowest_transcript() {
    const LIST: &str = "1761577200000";
    for bubbles in [false, true] {
        let mut s = testing::showcase();
        s.ui.shell.pane.set_width(338.0);
        s.m.write().prefs.own_bubbles = Some(bubbles);
        if let Some(teams_rune::History::Known(messages)) = s.m.write().panes[0].conv.as_mut().map(|c| &mut c.history) {
            messages[0].html = "<ol><li>One<ul><li>The second item is long enough for a whole paragraph with several lines of text.</li></ul></li></ol>".into();
        }
        let mut rt = testing::runtime_sized(s, testing::min_size().unwrap_or((720.0, 480.0)));
        settle(&mut rt);
        reveal(&mut rt, LIST);
        let view = element(&rt, "transcript").rect;
        let first = part_of(&rt, LIST, "b0.0").rect;
        let nested = part_of(&rt, LIST, "b0.1").rect;
        assert!(nested[0] > first[0] && nested[3] > first[3], "nested, wrapped item {nested:?} after {first:?}");
        assert!(nested[0] + nested[2] <= view[0] + view[2], "list item {nested:?} inside {view:?}");
    }
}

#[test]
fn streamer_mode_scrubs_names_from_compact_and_expanded_link_previews() {
    let mut rt = scene_with("parity-messages", |s| {
        let mut m = s.m.write();
        let conv = m.panes[0].conv.as_mut().expect("design review");
        let teams_rune::History::Known(messages) = &mut conv.history else { panic!("fixture messages") };
        let links = &mut messages.iter_mut().find(|m| m.id == LINKS).expect("links").links;
        links[1].title = "Handbook by Clara Whitmore".into();
        links.push(teams_core::util::LinkPreview {
            url: "https://larkspur.example/review".into(),
            title: "Review with Clara Whitmore".into(),
            description: "Ask Clara Whitmore for details".into(),
            ..Default::default()
        });
    });
    reveal(&mut rt, LINKS);
    let count = |rt: &Runtime<Teams>| row_elements(rt, LINKS).iter()
        .filter(|e| e.text.as_deref().is_some_and(|text| matches!(text, "Handbook by Clara Whitmore" | "Review with Clara Whitmore" | "Ask Clara Whitmore for details"))).count();
    assert_eq!(count(&rt), 3);
    rt.update(|s, _| s.m.write().prefs.streamer_mode = true);
    settle(&mut rt);
    reveal(&mut rt, LINKS);
    for e in row_elements(&rt, LINKS) {
        for word in [e.text, e.label, e.help, e.accessible_name, e.description].into_iter().flatten() {
            assert!(!word.contains("Clara Whitmore"), "{word}");
        }
    }
    assert!(row_elements(&rt, LINKS).iter().any(|e| e.text.as_deref().is_some_and(|w| w.starts_with("Ask "))));
}

#[test]
fn a_meeting_with_one_other_person_still_has_its_way_in() {
    let rt = scene_with("parity-meeting-header", |s| {
        for row in s.m.write().sidebar.rows_of_mut("19:meeting_fx-weekly-planning@thread.v2") {
            row.member_ids.truncate(1);
        }
    });
    assert!(rt.find("meeting-next").is_some());
    assert!(rt.find("meeting-join-soon").is_some() && rt.find("meeting-details").is_some());
}
