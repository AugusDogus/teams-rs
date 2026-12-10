//! Where the hand shows. A press on a button, a row or a tab shows the
//! pointing hand (`Cx::press_cursor`, set in `view::window_appearance`);
//! what takes a press only to keep it from what is under it, or to close
//! what is open over it (a menu's panel, a dialog's, a scrim, the call's
//! stage), keeps the arrow.

use rune::Cursor;
use teams_rune::Teams;
use teams_rune::testing;

/// Scene `name`'s window, some frames in.
fn scene(name: &str) -> rune::Runtime<Teams> {
    let make = testing::scenes().iter().find(|(n, _)| *n == name).map(|(_, f)| *f).unwrap_or_else(|| panic!("no {name} scene"));
    let mut s = testing::fixtures();
    make(&mut s);
    let mut rt = testing::runtime(s);
    // Not `settle`: a scene that is loading something never does.
    for _ in 0..40 {
        rt.frame(1.0 / 60.0);
    }
    rt
}

const STEP: f32 = 20.0;

/// The cells of a `STEP` grid over the window where the hand shows.
fn hands(rt: &mut rune::Runtime<Teams>) -> (usize, usize, Vec<bool>) {
    let [w, h] = [1100.0f32, 760.0];
    let (cols, rows) = ((w / STEP) as usize, (h / STEP) as usize);
    let mut grid = vec![false; cols * rows];
    for j in 0..rows {
        for i in 0..cols {
            rt.pointer_move(i as f32 * STEP + STEP / 2.0, j as f32 * STEP + STEP / 2.0);
            grid[j * cols + i] = rt.cursor() == Cursor::Pointer;
        }
    }
    (cols, rows, grid)
}

/// The cursor with the pointer at (`x`, `y`).
fn at(rt: &mut rune::Runtime<Teams>, x: f32, y: f32) -> Cursor {
    rt.pointer_move(x, y);
    rt.cursor()
}

/// The cursor with the pointer in the middle of the element keyed `key`.
fn over(rt: &mut rune::Runtime<Teams>, key: &str) -> Cursor {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no element keyed {key}"));
    at(rt, x, y)
}

#[test]
fn the_hand_is_over_what_a_press_works_and_the_arrow_over_what_only_takes_one() {
    // A chat: its row and a button under the hand; the transcript's own
    // ground (which takes a press so that a drag over it selects) under
    // the arrow, and a message's words under the I-beam.
    let mut rt = scene("chat");
    assert_eq!(over(&mut rt, "c-19:fx-me_fx-mira@unq.gbl.spaces"), Cursor::Pointer, "a sidebar row");
    assert_eq!(over(&mut rt, "open-settings"), Cursor::Pointer, "a kit button");
    let list = testing::element(&rt, "messages").rect;
    assert_eq!(at(&mut rt, list[0] + 4.0, 300.0), Cursor::Default, "the transcript beside its messages");
    let words = rt
        .elements()
        .into_iter()
        .find(|e| e.path.contains("/messages/m-") && e.text.as_deref() == Some("Matches the reference build."))
        .unwrap_or_else(|| panic!("a message's words in view"));
    assert_eq!(at(&mut rt, words.rect[0] + 6.0, words.rect[1] + words.rect[3] / 2.0), Cursor::Text, "a message's words: {}", words.path);

    // A call: the stage, a press on which closes the bar's open menu,
    // under the arrow; Leave under the hand.
    let mut rt = scene("call-1");
    let stage = testing::element(&rt, "call-stage").rect;
    assert_eq!(at(&mut rt, stage[0] + 6.0, stage[1] + 6.0), Cursor::Default, "the call's stage");
    assert_eq!(over(&mut rt, "call-leave"), Cursor::Pointer, "Leave");

    // The palette: its scrim (a press closes it) and its panel (a press
    // is its own) under the arrow, a result under the hand.
    let mut rt = scene("search-query");
    assert_eq!(at(&mut rt, 20.0, 700.0), Cursor::Default, "the palette's scrim");
    assert_eq!(over(&mut rt, "sr-p-fx-ruth"), Cursor::Pointer, "a result's row");
    let panel = testing::element(&rt, "palette").rect;
    assert_eq!(at(&mut rt, panel[0] + panel[2] - 3.0, panel[1] + panel[3] - 3.0), Cursor::Default, "the palette's own edge");

    // A menu: its row under the hand.
    let mut rt = scene("msg-menu");
    assert_eq!(over(&mut rt, "msg-menu-reply"), Cursor::Pointer, "a menu's row");
    assert_eq!(at(&mut rt, 20.0, 700.0), Cursor::Default, "the window under the menu");

    // A picture opened: the dark around it, a press on which closes it.
    let mut rt = scene("lightbox");
    assert_eq!(at(&mut rt, 6.0, 6.0), Cursor::Default, "the dark around an opened picture");
}

/// Every stretch of the window under the hand that is larger than a
/// control or a row is: its box in points, and what is at its middle.
/// For a look after adding a surface that takes presses.
#[test]
#[ignore = "a survey, read by eye: cargo test --test app cursors -- --ignored --nocapture"]
fn survey_where_the_hand_shows() {
    for (name, _) in testing::scenes() {
        let mut rt = scene(name);
        let (cols, rows, grid) = hands(&mut rt);
        let mut seen = vec![false; grid.len()];
        let mut lines = Vec::new();
        for start in 0..grid.len() {
            if !grid[start] || seen[start] {
                continue;
            }
            let (mut stack, mut cells) = (vec![start], Vec::new());
            seen[start] = true;
            while let Some(at) = stack.pop() {
                cells.push(at);
                let (i, j) = (at % cols, at / cols);
                for (di, dj) in [(-1i32, 0i32), (1, 0), (0, -1), (0, 1)] {
                    let (ni, nj) = (i as i32 + di, j as i32 + dj);
                    if ni < 0 || nj < 0 || ni >= cols as i32 || nj >= rows as i32 {
                        continue;
                    }
                    let next = nj as usize * cols + ni as usize;
                    if grid[next] && !seen[next] {
                        seen[next] = true;
                        stack.push(next);
                    }
                }
            }
            let (x0, x1) = (cells.iter().map(|c| c % cols).min().unwrap_or(0), cells.iter().map(|c| c % cols).max().unwrap_or(0));
            let (y0, y1) = (cells.iter().map(|c| c / cols).min().unwrap_or(0), cells.iter().map(|c| c / cols).max().unwrap_or(0));
            // Taller than two rows and wider than a button, or a
            // whole band.
            if (y1 - y0 >= 3 && x1 - x0 >= 5) || cells.len() >= 60 {
                let mid = cells[cells.len() / 2];
                let (mx, my) = ((mid % cols) as f32 * STEP + STEP / 2.0, (mid / cols) as f32 * STEP + STEP / 2.0);
                let top = rt.elements_at(mx, my).into_iter().next().map(|p| format!("{p:?}")).unwrap_or_default();
                let top = top.split("path: \"").nth(1).and_then(|p| p.split('"').next()).unwrap_or_default();
                let top: String = top.chars().rev().take(110).collect::<Vec<_>>().into_iter().rev().collect();
                lines.push(format!("  {}..{} x {}..{} ({} cells) at {mx},{my}: {top}", x0 as f32 * STEP, (x1 + 1) as f32 * STEP, y0 as f32 * STEP, (y1 + 1) as f32 * STEP, cells.len()));
            }
        }
        if !lines.is_empty() {
            println!("{name}\n{}", lines.join("\n"));
        }
    }
}

/// A small translucent fill drawn over words that are not its own, at
/// rest or with the pointer anywhere on a grid: the words show through it
/// (the activity card's dismiss, 2026-12-10). Each such pair once a scene:
/// the wash, and the words under it. For a look after adding a control
/// that floats over a row.
#[test]
#[ignore = "a survey, read by eye: cargo test --test app cursors::survey_washes -- --ignored --nocapture"]
fn survey_washes_over_words() {
    const GRID: f32 = 44.0;
    let over = |a: [f32; 4], b: [f32; 4]| {
        let w = (a[0] + a[2]).min(b[0] + b[2]) - a[0].max(b[0]);
        let h = (a[1] + a[3]).min(b[1] + b[3]) - a[1].max(b[1]);
        if w > 0.0 && h > 0.0 { w * h } else { 0.0 }
    };
    for (name, _) in testing::scenes() {
        let mut rt = scene(name);
        let mut seen = std::collections::BTreeSet::new();
        let mut points = vec![None];
        let (mut x, mut y) = (GRID / 2.0, GRID / 2.0);
        while y < 760.0 {
            points.push(Some((x, y)));
            x += GRID;
            if x >= 1100.0 {
                x = GRID / 2.0;
                y += GRID;
            }
        }
        for point in points {
            if let Some((x, y)) = point {
                rt.pointer_move(x, y);
                rt.frame(1.0 / 60.0);
                rt.frame(0.2);
            }
            let all = rt.elements();
            for (i, wash) in all.iter().enumerate() {
                let area = wash.visible[2] * wash.visible[3];
                if !(0.04..0.96).contains(&wash.fill.a) || wash.opacity < 0.5 || area < 60.0 || area > 9000.0 || wash.exiting {
                    continue;
                }
                for words in &all[..i] {
                    let Some(said) = words.text.as_deref().filter(|said| !said.trim().is_empty()) else { continue };
                    if wash.path.starts_with(&words.path) || words.path.starts_with(&wash.path) || words.opacity < 0.5 {
                        continue;
                    }
                    // The words as drawn: their box, as wide as their glyphs.
                    let mut glyphs = words.visible;
                    if let (Some(size), false) = (words.text_size, words.truncate && words.text_cut) {
                        glyphs[2] = glyphs[2].min(size[0]);
                    }
                    if over(wash.visible, glyphs) >= 0.2 * area {
                        let tail = |path: &str| path.rsplit('/').take(2).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("/");
                        let said: String = said.chars().take(28).collect();
                        if seen.insert((tail(&wash.path), said.clone())) {
                            println!("{name}: {} ({:.0}x{:.0}, alpha {:.2}) over {said:?} ({})", tail(&wash.path), wash.visible[2], wash.visible[3], wash.fill.a, tail(&words.path));
                        }
                    }
                }
            }
        }
    }
}
