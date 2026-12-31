//! A shared text file's and workbook's cards in a message and their
//! viewers, offline on invented files: the cards show the first lines and
//! the first rows once the files have come, say why when they can't (an
//! offline window asks for nothing), and a press opens the whole file over
//! the window; the text viewer copies the file and closes on Escape; the
//! sheet viewer keeps its row numbers while the cells go sideways and its
//! letters while the rows go down, the wheel moving one way at a time, and
//! a tab shows another sheet from its start.

use rune::{ElementInfo, Key, KeyEvent, Mods, Runtime, WheelEvent};
use teams_model::sheet::Workbook;
use teams_rune::{Teams, Viewed};
use teams_rune::testing::{element, find_label, runtime, settle, tap, tap_label};
use teams_rune::viewers::scenes::{PICTURE_MSG, PICTURE_URL, PLAN_URL, SHARED_MSG, SHEET_URL, picture_and_pdf, plan_text, shared};
use teams_rune::viewers::{Fetched, FilePreview};

fn card_key(n: usize) -> String {
    format!("file-{SHARED_MSG}-{n}")
}

/// The texts drawn under `key`'s element, by its path.
fn texts_under(rt: &Runtime<Teams>, key: &str) -> Vec<String> {
    let path = element(rt, key).path;
    rt.elements().into_iter().filter(|e| e.path.starts_with(&path)).filter_map(|e| e.text).collect()
}

/// The first element drawn whose text is `words` and whose path holds
/// `within`.
fn text_at(rt: &Runtime<Teams>, within: &str, words: &str) -> ElementInfo {
    rt.elements()
        .into_iter()
        .find(|e| e.path.contains(within) && e.text.as_deref() == Some(words))
        .unwrap_or_else(|| panic!("no {words:?} in {within}"))
}

fn shown() -> Runtime<Teams> {
    let mut rt = runtime(shared());
    settle(&mut rt);
    rt
}

#[test]
fn a_text_files_card_shows_its_first_lines_and_opens_the_whole_file() {
    let mut rt = shown();
    let code = texts_under(&rt, &card_key(0)).join("\n");
    assert!(code.contains("# Rollout plan") && code.contains("5. Move the fixture ring 5") && code.ends_with('…'), "{code}");
    assert!(!code.contains("6. Move"), "eight lines, no more: {code}");
    let open = find_label(&rt, "button", "Open rollout-plan.md").expect("preview button");
    assert!(!open.focusable, "the header already opens the file from the keyboard");
    assert!(!element(&rt, "f0").path.starts_with(&open.path), "selectable code stays outside the button");
    tap(&mut rt, &card_key(0));
    settle(&mut rt);
    assert!(rt.state.ui.layers.text_viewer.is_some(), "the viewer opens");
    assert_eq!(element(&rt, "text-viewer-count").text.as_deref(), Some("Markdown · 45 lines"));
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    tap(&mut rt, "text-viewer-copy");
    assert_eq!(clipboard.text().map(|t| t.to_string()), Some(plan_text()), "Copy copies the whole file");
    rt.key(KeyEvent { key: Key::Escape, mods: Mods::default() });
    rt.frame(1.0 / 60.0);
    assert!(rt.state.ui.layers.text_viewer.is_none(), "Escape closes it");
}

#[test]
fn a_long_file_builds_only_the_lines_in_view() {
    let mut s = shared();
    let text: String = (0..5000).map(|i| format!("line {i}\n")).collect();
    let lines = std::rc::Rc::new(text.lines().map(str::to_owned).collect());
    s.m.write().previews.insert(PLAN_URL, FilePreview::Text { text: std::rc::Rc::from(text), lines, truncated: true });
    let mut rt = runtime(s);
    settle(&mut rt);
    tap(&mut rt, &card_key(0));
    settle(&mut rt);
    let built = rt.elements().into_iter().filter(|e| e.path.contains("text-viewer-rows/l")).filter(|e| e.text.is_some()).count();
    assert!(built > 20 && built < 400, "{built} lines built of 5000");
    assert!(texts_under(&rt, "text-viewer").iter().any(|t| t == "first 256 KB"), "a cut file says so");
}

#[test]
fn a_workbooks_viewer_keeps_its_row_numbers_and_letters_while_the_cells_move() {
    let mut rt = shown();
    let card = texts_under(&rt, &card_key(1));
    assert!(card.iter().any(|t| t == "Squad 1") && card.iter().any(|t| t == "60 rows · 26 columns · 2 sheets"), "{card:?}");
    tap(&mut rt, &card_key(1));
    settle(&mut rt);
    let at = |rt: &Runtime<Teams>| {
        let number = text_at(rt, "sheet-rows-list/r1/", "2").rect;
        let cell = text_at(rt, "sheet-rows-list/r1/", "Squad 1").rect;
        let letter = text_at(rt, "sheet-head", "A").rect;
        (number, cell, letter)
    };
    let (number, cell, letter) = at(&rt);
    let rows = element(&rt, "sheet-rows").rect;
    let (x, y) = (rows[0] + rows[2] / 2.0, rows[1] + rows[3] / 2.0);

    // Sideways: the cells and their letters move, the numbers stay.
    rt.wheel_event(WheelEvent::new(-200.0, 0.0).at(x, y));
    rt.frame(0.25);
    let (n2, c2, l2) = at(&rt);
    assert_eq!(n2[0], number[0], "the row number stays");
    assert!((cell[0] - c2[0] - 200.0).abs() < 0.5, "the cells moved 200: {cell:?} {c2:?}");
    assert!((letter[0] - l2[0] - 200.0).abs() < 0.5, "and their letters with them: {letter:?} {l2:?}");
    assert_eq!(c2[1], cell[1], "not down");

    // Down: the rows move, the letters stay. (The wheel glides, as the
    // GPUI app's: the rows move on the frames after the one that takes it.)
    rt.wheel_event(WheelEvent::new(0.0, -120.0).at(x, y));
    rt.frame(0.25);
    rt.frame(0.25);
    let head = text_at(&rt, "sheet-head", "A").rect;
    assert_eq!(head[1], letter[1], "the letters stay at the top");
    let moved = rt.elements().into_iter().find(|e| e.path.contains("sheet-rows-list/r1/") && e.text.as_deref() == Some("2")).map(|e| e.rect[1]);
    assert!(moved.is_none_or(|top| top < number[1] - 100.0), "the rows went up: {moved:?}");
    let sideways = rt.state.ui.layers.sheet_viewer.as_ref().map(|v| v.x.get()[0]);
    assert_eq!(sideways, Some(-200.0), "and not sideways");

    // A gesture mostly down moves only down.
    rt.wheel_event(WheelEvent::new(-30.0, -80.0).at(x, y));
    rt.frame(0.25);
    assert_eq!(rt.state.ui.layers.sheet_viewer.as_ref().map(|v| v.x.get()[0]), Some(-200.0), "one axis at a time");

    // Shift turns the wheel sideways, never past the last column.
    let shift = Mods { shift: true, ..Mods::default() };
    rt.wheel_event(WheelEvent::new(0.0, -100_000.0).at(x, y).mods(shift));
    rt.frame(0.25);
    let max = rt.state.ui.layers.sheet_viewer.as_ref().map(|v| v.max_x.get()).unwrap_or_default();
    assert!(max > 200.0, "the sheet is wider than the window: {max}");
    assert_eq!(rt.state.ui.layers.sheet_viewer.as_ref().map(|v| v.x.get()[0]), Some(-max), "to its last column and no further");
}

#[test]
fn a_tab_shows_another_sheet_from_its_start() {
    let mut rt = shown();
    tap(&mut rt, &card_key(1));
    settle(&mut rt);
    rt.update(|s, _| {
        if let Some(v) = s.ui.layers.sheet_viewer.as_ref() {
            v.x.set([-120.0, 0.0]);
        }
    });
    // The tabs are a kit segmented control, its segments found by name.
    let second = rt.state.ui.layers.sheet_viewer.as_ref().and_then(|v| v.book.sheets.get(1).map(|s| s.name.clone())).unwrap_or_default();
    tap_label(&mut rt, "radio", &second);
    settle(&mut rt);
    let v = rt.state.ui.layers.sheet_viewer.as_ref().map(|v| (v.sheet_ix, v.x.get()[0]));
    assert_eq!(v, Some((1, 0.0)));
    assert!(texts_under(&rt, "sheet-rows").iter().any(|t| t == "Numbers are invented."));
    assert_eq!(element(&rt, "sheet-viewer-note").text.as_deref(), Some("2 rows · 1 columns"));
}

#[test]
fn a_workbook_as_it_comes_is_read_and_drawn() {
    let mut s = shared();
    let bytes = include_bytes!("../../../assets/test/mini.xlsx").to_vec();
    let book = Workbook::parse(bytes).unwrap_or_else(|e| panic!("{e:#}"));
    s.on_file_preview(SHEET_URL, Ok(Some(Fetched::Sheet(book))));
    let mut rt = runtime(s);
    settle(&mut rt);
    let card = texts_under(&rt, &card_key(1));
    assert!(card.iter().any(|t| t == "Ship the MCP") && card.iter().any(|t| t == "Task"), "{card:?}");
    tap(&mut rt, &card_key(1));
    settle(&mut rt);
    let first = rt.state.ui.layers.sheet_viewer.as_ref().and_then(|v| v.book.sheets.first().map(|s| s.name.clone())).unwrap_or_default();
    assert!(find_label(&rt, "radio", &first).is_some_and(|tab| tab.path.contains("sheet-tabs")), "a tab for its first sheet");
    assert!(texts_under(&rt, "sheet-tabs").iter().any(|t| t == "Priorities"));
}

#[test]
fn a_card_says_why_it_shows_nothing_and_offline_nothing_is_asked() {
    let mut s = shared();
    // As they were before anything came: the window offline asks for
    // neither.
    s.m.write().previews = Default::default();
    let mut rt = runtime(s);
    settle(&mut rt);
    for n in [0, 1] {
        let kind = texts_under(&rt, &card_key(n));
        assert!(kind.iter().any(|t| t.ends_with("· Not fetched: this window is offline")), "{kind:?}");
    }
    rt.update_if(|s, _| s.on_file_preview(PLAN_URL, Ok(None)));
    settle(&mut rt);
    assert!(texts_under(&rt, &card_key(0)).iter().any(|t| t == "MD · Too big to show here"));
    rt.update_if(|s, _| s.on_file_preview(SHEET_URL, Err(anyhow::anyhow!("share item request failed"))));
    settle(&mut rt);
    assert!(texts_under(&rt, &card_key(1)).iter().any(|t| t == "XLSX · Couldn't fetch: share item request failed"));
    let unreadable = Workbook::parse(b"not a workbook".to_vec()).err().map(|e| format!("{e:#}")).unwrap_or_default();
    rt.update_if(|s, _| s.on_file_preview(SHEET_URL, Ok(Some(Fetched::Unreadable(unreadable.clone())))));
    settle(&mut rt);
    let why = format!("XLSX · Couldn't read the spreadsheet: {unreadable}");
    assert!(texts_under(&rt, &card_key(1)).contains(&why), "{why}");
    // A press on a card with nothing to show opens nothing over the window
    // (its link goes to the browser, which a test has none of).
    tap(&mut rt, &card_key(0));
    assert!(rt.state.ui.layers.text_viewer.is_none() && rt.state.ui.layers.sheet_viewer.is_none());
}

#[test]
fn every_shared_file_has_a_card_with_save_and_a_picture_shows_and_opens_in_the_lightbox() {
    let mut rt = runtime(picture_and_pdf());
    settle(&mut rt);
    let card = |n: usize| format!("file-{PICTURE_MSG}-{n}");
    // Any other kind: its name and kind beside Save, nothing under them.
    assert_eq!(texts_under(&rt, &card(1)), ["fixture-brief.pdf", "PDF"]);
    assert!(rt.find(&format!("file-dl-{PICTURE_MSG}-1")).is_some());
    // A picture, in its box.
    let picture = element(&rt, &format!("file-picture-{PICTURE_MSG}-0"));
    assert_eq!((picture.rect[2], picture.rect[3]), (360.0, 240.0));
    assert_eq!(texts_under(&rt, &card(0)), ["fixture-diagram.png", "PNG"]);
    tap(&mut rt, &card(0));
    settle(&mut rt);
    assert_eq!(rt.state.ui.layers.lightbox.as_ref().map(|l| l.of.clone()), Some(Viewed::File(PICTURE_URL.to_owned())));
    assert!(rt.find("lightbox-img").is_some(), "the picture over the window");
}

#[test]
fn download_saves_the_file_where_this_copy_writes_files_and_is_held_elsewhere() {
    // The card's button and both viewers' Download save the file they
    // show, as the GPUI app's download_file_card; offline nothing is
    // fetched and the notice says so, naming the file.
    let mut rt = shown();
    // In view first: the transcript under the toolbar band is shorter than
    // the card's message.
    let button = format!("file-dl-{SHARED_MSG}-0");
    let k = button.clone();
    rt.update(move |_, tx| tx.scroll_into_view(k.clone()));
    settle(&mut rt);
    tap(&mut rt, &button);
    let notice = rt.state.notice_text().unwrap_or_default().to_owned();
    assert!(notice.starts_with("rollout-plan.md wasn't saved") && notice.contains("offline"), "{notice}");
    assert!(rt.state.ui.layers.text_viewer.is_none(), "the card's press isn't the button's");
    tap(&mut rt, &card_key(0));
    settle(&mut rt);
    tap(&mut rt, "text-viewer-dl");
    assert!(rt.state.notice_text().is_some_and(|n| n.starts_with("rollout-plan.md wasn't saved")), "{:?}", rt.state.notice_text());
    rt.key(KeyEvent { key: Key::Escape, mods: Mods::default() });
    rt.frame(1.0 / 60.0);
    tap(&mut rt, &card_key(1));
    settle(&mut rt);
    tap(&mut rt, "sheet-viewer-dl");
    assert!(rt.state.notice_text().is_some_and(|n| n.starts_with("capacity.xlsx wasn't saved")), "{:?}", rt.state.notice_text());
}

#[test]
fn streamer_mode_hides_file_download_errors_in_the_header_and_body() {
    let mut s = shared();
    s.m.write().previews.insert(PLAN_URL, FilePreview::Unavailable("Could not download private.md".into()));
    let mut rt = runtime(s);
    settle(&mut rt);
    assert!(texts_under(&rt, &card_key(0)).iter().any(|text| text.contains("private.md")));
    rt.update(|s, _| s.m.write().prefs.streamer_mode = true);
    settle(&mut rt);
    for e in rt.elements() {
        for value in [e.text, e.label, e.description, e.accessible_name, e.help].into_iter().flatten() {
            assert!(!value.contains("private.md"), "{value}");
        }
    }
}

#[test]
fn the_file_header_opens_from_the_keyboard_and_loading_reserves_the_preview_height() {
    let mut s = shared();
    s.m.write().previews.insert(PLAN_URL, FilePreview::Loading);
    let mut rt = runtime(s);
    settle(&mut rt);
    let h = element(&rt, &card_key(0)).rect[3];
    assert!(element(&rt, "preview-loading").rect[3] > 200.0);
    assert_eq!(element(&rt, "preview-loading").label.as_deref(), Some("Loading preview"));
    assert!(!texts_under(&rt, &card_key(0)).iter().any(|t| t == "Loading preview…"));
    rt.update(|s, _| s.m.write().previews.insert(PLAN_URL, FilePreview::Unavailable("Too big".into())));
    settle(&mut rt);
    assert!(rt.find("preview-loading").is_none());
    assert_eq!(element(&rt, &card_key(0)).rect[3], h);

    let mut rt = shown();
    rt.update(|_, tx| tx.scroll_into_view(card_key(0)));
    settle(&mut rt);
    rt.update(|_, tx| tx.focus_in(card_key(0), "trigger", true));
    settle(&mut rt);
    assert!(rt.elements().iter().any(|e| e.focused && e.label.as_deref() == Some("rollout-plan.md")));
    rt.key(KeyEvent { key: Key::Enter, mods: Mods::default() });
    settle(&mut rt);
    assert!(rt.state.ui.layers.text_viewer.is_some());
    assert!(rt.state.notice_text().is_none());
}
