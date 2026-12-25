//! Message HTML read as the GPUI app's renderer reads it: the synthetic
//! fixtures in `tests/fixtures/html` parsed into block trees, and the
//! trees drawn in a transcript (texts, markers, cells side by side).

use rune::render::Kind;
use teams_rune::html_view::{Block, EmojiArt, Inline, Mark, parse};
use teams_rune::testing::{self, element, settle};
use teams_rune::{History, Pane};

fn para(text: &str) -> Block {
    Block::Para(Inline { text: text.into(), marks: Vec::new() })
}

fn marked(text: &str, marks: Vec<(std::ops::Range<usize>, Mark)>) -> Inline {
    Inline { text: text.into(), marks }
}

#[test]
fn a_table_has_its_header_row_first_and_drops_empty_cells() {
    let blocks = parse(include_str!("../fixtures/html/table.html"));
    assert_eq!(
        blocks,
        vec![
            para("Release checklist:"),
            Block::Table(vec![
                vec![marked("Step", vec![]), marked("Owner", vec![])],
                vec![marked("Freeze branch", vec![(7..13, Mark::Bold)]), marked("Sloane", vec![])],
                vec![marked("Tag build", vec![])],
            ]),
        ]
    );
}

#[test]
fn headings_keep_their_levels() {
    let blocks = parse(include_str!("../fixtures/html/headings.html"));
    let levels: Vec<(u8, &str)> = blocks
        .iter()
        .filter_map(|b| match b {
            Block::Heading(l, i) => Some((*l, i.text.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(levels, vec![(1, "Title"), (2, "Plan"), (3, "Three"), (4, "Four"), (5, "Five"), (6, "Six")]);
    assert_eq!(blocks.last(), Some(&para("Body text")));
}

#[test]
fn mark_takes_its_colour_from_its_attribute_or_style() {
    let blocks = parse(include_str!("../fixtures/html/mark.html"));
    assert_eq!(
        blocks,
        vec![Block::Para(marked(
            "plain orange green",
            vec![(0..5, Mark::Highlight(None)), (6..12, Mark::Highlight(Some(0xFF8800))), (13..18, Mark::Highlight(Some(0x00FF00)))]
        ))]
    );
}

#[test]
fn ordered_lists_nest_with_their_items() {
    let blocks = parse(include_str!("../fixtures/html/ol.html"));
    let nested = Block::List { start: Some(1), items: vec![vec![para("Two A")], vec![para("Two B")]] };
    assert_eq!(
        blocks,
        vec![
            Block::List { start: Some(1), items: vec![vec![para("One")], vec![para("Two"), nested], vec![para("Three")]] },
            Block::List { start: None, items: vec![vec![para("Dot"), Block::List { start: None, items: vec![vec![para("Circle")]] }]] },
        ]
    );
}

#[test]
fn ordered_lists_take_their_start_from_the_message() {
    assert_eq!(
        parse("<ol start='9'><li>Nine</li><li>Ten</li></ol><ol start='x'><li>One</li></ol>"),
        vec![
            Block::List { start: Some(9), items: vec![vec![para("Nine")], vec![para("Ten")]] },
            Block::List { start: Some(1), items: vec![vec![para("One")]] },
        ]
    );
}

#[test]
fn code_keeps_its_whitespace_and_inline_code_is_marked() {
    let blocks = parse(include_str!("../fixtures/html/code.html"));
    assert_eq!(
        blocks,
        vec![
            Block::Para(marked("Use cargo test:", vec![(4..14, Mark::Code)])),
            Block::Code { language: Some("sh".into()), code: "cargo test\n  --release && echo <done>".into() },
            para("after"),
        ]
    );
}

#[test]
fn a_quote_holds_its_paragraphs_and_a_rule_stands_alone() {
    let blocks = parse(include_str!("../fixtures/html/quote.html"));
    assert_eq!(
        blocks,
        vec![
            Block::Quote(vec![para("Ship small."), Block::Para(marked("Ship often.", vec![(5..10, Mark::Italic)]))]),
            Block::Rule,
            para("after the rule"),
        ]
    );
}

#[test]
fn inline_marks_links_and_mentions() {
    let blocks = parse(include_str!("../fixtures/html/inline.html"));
    let text = "plain bold italic under struck a link Lila Reyes";
    assert_eq!(
        blocks,
        vec![Block::Para(marked(
            text,
            vec![
                (6..10, Mark::Bold),
                (11..17, Mark::Italic),
                (18..23, Mark::Underline),
                (24..30, Mark::Strike),
                (31..37, Mark::Link("https://example.com/x".into())),
                (38..48, Mark::Mention("3".into())),
            ]
        ))]
    );
}

#[test]
fn breaks_and_blank_lines_close_as_in_a_browser() {
    let blocks = parse(include_str!("../fixtures/html/breaks.html"));
    assert_eq!(blocks, vec![para("one\ntwo"), para(" "), para("\u{a0}"), para("three four"), para("five\n\u{a0}")]);
}

#[test]
fn an_emoji_picture_reads_as_its_character() {
    // Marked with its art (the frame its markup names) and size, for the
    // view to draw the picture over it; a custom emoji whose art wasn't
    // cached is its name as text.
    let frame = "https://statics.teams.cdn.office.net/evergreen-assets/personal-expressions/v2/assets/emoticons/smile/default/20_f.png";
    let smile = Mark::Emoji(EmojiArt::Emoticon(frame.into()), 20.0);
    assert_eq!(parse(include_str!("../fixtures/html/emoji.html")), vec![Block::Para(marked("hi 🙂 and :custom:", vec![(3..7, smile)]))]);
}

/// A window with one chat whose messages are the fixtures, open in the
/// main pane, at its first message.
fn fixtures_drawn() -> rune::Runtime<teams_rune::Teams> {
    drawn(&[
        include_str!("../fixtures/html/table.html"),
        include_str!("../fixtures/html/headings.html"),
        include_str!("../fixtures/html/ol.html"),
        include_str!("../fixtures/html/code.html"),
        include_str!("../fixtures/html/quote.html"),
    ])
}

/// A window with one chat whose messages are `files`, a minute apart,
/// open in the main pane, at its first message.
fn drawn(files: &[&str]) -> rune::Runtime<teams_rune::Teams> {
    let messages: Vec<serde_json::Value> = files
        .iter()
        .enumerate()
        .map(|(i, html)| {
            serde_json::json!({
                "id": (1_700_000_000_000u64 + i as u64 * 60_000).to_string(),
                "sender": "Clara Whitmore", "sender_id": "fx-lena", "html": html,
                "time": "Oct 27, 10:00 AM", "iso": "2025-10-27T15:00:00.000Z",
                "from_me": false, "reactions": [], "images": [],
            })
        })
        .collect();
    let mut s = testing::fixtures();
    let messages = serde_json::from_value(serde_json::Value::Array(messages)).expect("the fixtures make messages");
    s.open(Pane::Main, testing::DESIGN_REVIEW, None);
    if let Some(conv) = s.m.write().panes[0].conv.as_mut() {
        conv.history = History::Known(messages);
    }
    s.m.write().panes[0].rev += 1;
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    rt
}

/// The texts of message row `n` (0-based) of [`fixtures_drawn`], built.
fn texts_of(rt: &mut rune::Runtime<teams_rune::Teams>, n: u64) -> Vec<rune::ElementInfo> {
    let key = format!("m-{}", 1_700_000_000_000u64 + n * 60_000);
    rt.update(|_, tx| tx.scroll_into_view(key.clone()));
    settle(rt);
    let row = element(rt, &key).path;
    rt.elements().into_iter().filter(|e| e.path.starts_with(&row) && e.text.is_some()).collect()
}

#[test]
fn a_tables_cells_sit_side_by_side_under_its_header() {
    let mut rt = fixtures_drawn();
    let texts = texts_of(&mut rt, 0);
    let at = |t: &str| texts.iter().find(|e| e.text.as_deref() == Some(t)).map(|e| e.rect).unwrap_or_else(|| panic!("no {t}: {texts:?}"));
    let (step, owner, freeze, mira) = (at("Step"), at("Owner"), at("Freeze branch"), at("Sloane"));
    assert!((step[1] - owner[1]).abs() < 0.5 && owner[0] > step[0], "a row: {step:?} {owner:?}");
    assert!(freeze[1] > step[1] && (freeze[0] - step[0]).abs() < 0.5, "a column: {step:?} {freeze:?}");
    assert!((mira[0] - owner[0]).abs() < 0.5);
    // The cells are keyed as the first piece's texts, for copying.
    assert!(texts.iter().any(|e| e.key.as_deref() == Some("b0.1") && e.text.as_deref() == Some("Step")));
}

#[test]
fn headings_are_drawn_larger_by_level() {
    let mut rt = fixtures_drawn();
    let texts = texts_of(&mut rt, 1);
    let height = |t: &str| texts.iter().find(|e| e.text.as_deref() == Some(t)).map(|e| e.rect[3]).unwrap_or_else(|| panic!("no {t}"));
    assert!(height("Title") > height("Plan") && height("Plan") > height("Three") && height("Three") > height("Body text"));
}

#[test]
fn list_items_carry_their_markers() {
    let mut rt = fixtures_drawn();
    let texts: Vec<String> = texts_of(&mut rt, 2).into_iter().filter_map(|e| e.text).collect();
    for marker in ["1. ", "2. ", "3. ", "A. ", "B. ", "• ", "◦ "] {
        assert!(texts.iter().any(|t| t == marker), "{marker:?} in {texts:?}");
    }
}

#[test]
fn a_code_block_shows_its_language_its_copy_and_its_code() {
    let mut rt = fixtures_drawn();
    let texts: Vec<String> = texts_of(&mut rt, 3).into_iter().filter_map(|e| e.text).collect();
    assert!(texts.iter().any(|t| t == "Sh"), "{texts:?}");
    assert!(texts.iter().any(|t| t == "Copy"));
    assert!(texts.iter().any(|t| t == "cargo test\n  --release && echo <done>"));
}

#[test]
fn a_quote_is_drawn_on_its_own_ground() {
    let mut rt = fixtures_drawn();
    let texts = texts_of(&mut rt, 4);
    let small = texts.iter().find(|e| e.text.as_deref() == Some("Ship small.")).map(|e| e.rect).unwrap_or_default();
    let after = texts.iter().find(|e| e.text.as_deref() == Some("after the rule")).map(|e| e.rect).unwrap_or_default();
    // Inset by the 4 pt edge and 15 pt of padding.
    assert!(small[0] >= after[0] + 18.0, "{small:?} {after:?}");
}

/// The paint of text glyphs (rune's glyph kind) inside `r`.
fn glyphs_inside(rt: &rune::Runtime<teams_rune::Teams>, r: [f32; 4]) -> Vec<[f32; 4]> {
    let inside = |g: [f32; 4]| g[0] + g[2] / 2.0 >= r[0] && g[0] + g[2] / 2.0 <= r[0] + r[2] && g[1] + g[3] / 2.0 >= r[1] && g[1] + g[3] / 2.0 <= r[1] + r[3];
    crate::window_paint(rt).filter(|i| i.kind() == Some(Kind::Glyph) && inside(i.rect)).map(|i| i.rect).collect()
}

/// main's 2bd7a56 fixed the GPUI app's inline flow, which wrapped a
/// paragraph with inline runs for the window's default text (16 px) and
/// drew it at the paragraph's own (14 px): short, ragged lines. Here a
/// paragraph is one rich text whose style (14 pt on 22.6, not rune's 13 pt
/// default) is its own, wrapped and drawn with it: the box it was measured
/// for holds exactly the lines drawn, one every 22.6 points, none past its
/// width, each but the last filled to within a word of it.
#[test]
fn a_paragraph_with_inline_runs_is_drawn_on_the_lines_it_was_measured_for() {
    let words = "<b>bold</b> plain <i>tilted</i> <a href=\"https://example.com/x\">a link</a> <code>code</code> \u{1f642} words";
    let html = format!("<p>{}</p>", [words; 8].join(" and "));
    let mut rt = drawn(&[&html]);
    let texts = texts_of(&mut rt, 0);
    let para = texts.iter().find(|e| e.key.as_deref() == Some("b0.0")).unwrap_or_else(|| panic!("no paragraph: {texts:?}"));
    let [x, y, w, h] = para.rect;
    let line = teams_rune::html_view::TEXT.line_px();
    let lines = (h / line).round();
    assert!(lines >= 3.0 && (h - lines * line).abs() < 0.5, "a box of whole {line} pt lines, several: {:?}", para.rect);
    let glyphs = glyphs_inside(&rt, para.rect);
    let last = lines as usize - 1;
    let mut rows = vec![Vec::new(); last + 1];
    for g in &glyphs {
        let at = ((g[1] + g[3] / 2.0 - y) / line).floor() as usize;
        rows[at.min(last)].push(*g);
    }
    for (n, row) in rows.iter().enumerate() {
        assert!(!row.is_empty(), "line {n} of {lines} drawn");
        let right = row.iter().map(|g| g[0] + g[2]).fold(f32::MIN, f32::max);
        assert!(right <= x + w + 1.0, "line {n} within the measured width: {right} > {}", x + w);
        if n < last {
            assert!(right >= x + w - 60.0, "line {n} filled to within a word of the width: {right} of {}", x + w);
        }
    }
}

#[test]
fn wide_code_pages_sideways_and_keeps_the_full_text_selectable() {
    let code = "let value = 42; ".repeat(20);
    let mut rt = drawn(&[&format!("<pre><code>{code}</code></pre>")]);
    let line = |rt: &rune::Runtime<teams_rune::Teams>| {
        rt.elements().into_iter().find(|e| e.text.as_deref().is_some_and(|t| t.trim_end() == code.trim_end())).unwrap()
    };
    let start = line(&rt);
    assert!(start.rect[2] > start.visible[2]);
    testing::tap(&mut rt, "overflow-end");
    settle(&mut rt);
    let moved = line(&rt);
    assert!(moved.rect[0] < start.rect[0] - 50.0);
    assert_eq!(moved.text, start.text);
    let [x, y, w, h] = moved.visible;
    let (x, y) = (x + w / 2.0, y + h / 2.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_move(x + 80.0, y);
    rt.frame(1.0 / 60.0);
    assert!(line(&rt).selected.is_some_and(|word| !word.is_empty() && code.contains(&word)));
    rt.pointer_up(x + 80.0, y);
    settle(&mut rt);
    testing::tap(&mut rt, "overflow-start");
    settle(&mut rt);
    assert!((line(&rt).rect[0] - start.rect[0]).abs() < 0.5);
}

#[test]
fn a_workflows_card_survives_message_filtering_and_draws_in_the_transcript() {
    use base64::Engine as _;
    let card = serde_json::json!({"attachments":[{"content":{
        "type":"AdaptiveCard","body":[{"type":"TextBlock","text":"New reply"},
            {"type":"FactSet","facts":[{"title":"Reply from","value":"Clara Whitmore"}]}],
        "actions":[{"type":"Action.OpenUrl","title":"View reply","url":"https://larkspur.example/reply"}]
    }}]});
    let swift = base64::engine::general_purpose::STANDARD.encode(card.to_string());
    let message = teams_core::api::models::Message {
        id: "1700000000000".into(),
        kind: Some("Message".into()),
        messagetype: Some("RichText/Media_Card".into()),
        content: Some(format!(r#"<URIObject type="SWIFT.1"><Swift b64="{swift}"/></URIObject>"#)),
        ..Default::default()
    };
    let messages = teams_model::vm::build_message_list("me", vec![message]);
    assert_eq!(messages.len(), 1);
    let mut rt = drawn(&[&messages[0].html]);
    let text = texts_of(&mut rt, 0).into_iter().filter_map(|e| e.text).collect::<Vec<_>>().join(" ");
    for part in ["New reply", "Reply from", "Clara Whitmore", "View reply"] {
        assert!(text.contains(part), "{text}");
    }
}

/// A message is somebody else's: however deep its tags go, it is drawn, on
/// far less stack than Linux gives. (A debug build's quotes need two
/// megabytes, nested as deep as they may go.)
#[test]
fn a_message_nested_thousands_deep_is_drawn() {
    let nested = ["<i>", "<blockquote>", "<div>", "<table><tr><td>", "<span>"].map(|tags| tags.repeat(5_000));
    // A table opened where few more levels fit keeps its words too.
    let late_table = (56..66).map(|n| "<div>".repeat(n) + "<table><tbody><tr><td>");
    for tags in nested.into_iter().chain(late_table) {
        let html = tags + "deep</b>";
        std::thread::Builder::new()
            .stack_size(2 << 20)
            .spawn(move || {
                let mut s = teams_rune::testing::notes();
                if let Some(teams_rune::History::Known(messages)) = s.m.write().conv_mut(teams_rune::Pane::Main).map(|conv| &mut conv.history)
                    && let Some(newest) = messages.last_mut()
                {
                    newest.html = html;
                }
                let mut rt = teams_rune::testing::runtime(s);
                teams_rune::testing::settle(&mut rt);
                assert!(rt.elements().iter().any(|e| e.text.as_deref().is_some_and(|text| text.contains("deep"))));
            })
            .expect("a thread")
            .join()
            .expect("drawn");
    }
}
