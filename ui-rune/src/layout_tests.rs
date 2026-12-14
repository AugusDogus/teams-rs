//! Keep both windows usable across the fixture gallery at desktop and fractional scales.

use rune::{Env, Runtime};

use crate::Teams;
use crate::testing::{no_cache, runtime_with_spec};

fn fits([x, y, w, h]: [f32; 4], [left, top, width, height]: [f32; 4]) -> bool {
    w > 0.0 && h > 0.0 && x >= left - 0.5 && y >= top - 0.5
        && x + w <= left + width + 0.5 && y + h <= top + height + 0.5
}

fn check(rt: &Runtime<Teams>, case: &str) {
    let keys = rt.key_warnings().expect("key diagnostics enabled");
    let overflow = rt.overflow_warnings();
    assert!(keys.is_empty() && overflow.is_empty(), "{case}: {keys:?} {overflow:?}");

    let (w, h) = rt.viewport();
    let viewport = [0.0, 0.0, w, h];
    let elements = rt.elements();
    assert_eq!(elements.first().map(|e| e.rect), Some(viewport), "{case}: root");
    #[cfg(target_os = "linux")]
    assert!(rt.find("wc-close").is_some(), "{case}: no Close button");
    for e in &elements {
        let path = &e.path;
        let rect = e.rect;
        assert!(rect.into_iter().all(f32::is_finite) && rect[2] >= 0.0 && rect[3] >= 0.0, "{case}: {path} {rect:?}");
        if e.inert {
            continue;
        }
        // Scrolling content may extend beyond the window. Active fixed surfaces may not.
        let key = e.key.as_deref().unwrap_or_default();
        if matches!(e.role, "dialog" | "alertdialog" | "menu" | "toolbar")
            || matches!(key, "wc-close" | "call-leave" | "prejoin-join" | "sidebar-toggle" | "palette-keys" | "forward-send" | "forward-cancel" | "video-actions")
            || path.ends_with("/video-panel/video-controls")
        {
            assert!(fits(rect, viewport), "{case}: {path} outside window {rect:?}");
        }
        let parent = e.parent.map(|i| &elements[i]);
        if key == "content" && parent.is_some_and(|p| p.role == "listitem" && p.rect[3] > 0.0) {
            assert!(rect[3] > 0.0, "{case}: collapsed list title {path}");
        }
        if key == "composer" {
            let pane = parent.expect("composer pane").rect;
            assert!(fits(rect, pane) && fits(rect, viewport), "{case}: {path} {rect:?} outside pane {pane:?}");
        }
        if path.ends_with("/composer-text-area/scroll") {
            let composer = std::iter::successors(parent, |p| p.parent.map(|i| &elements[i]))
                .find(|p| p.key.as_deref() == Some("composer"))
                .unwrap_or_else(|| panic!("{case}: no composer above {path}")).rect;
            assert!(fits(rect, composer), "{case}: {path} {rect:?} outside composer {composer:?}");
        }
    }
}

fn layouts(scale: f32, dark: bool) {
    let theme = if dark { "dark" } else { "light" };
    let filter = std::env::var("TEAMS_TEST_SCENES").unwrap_or_default();
    let selected: Vec<_> = filter.split_whitespace().collect();
    let smoke = std::env::var_os("TEAMS_TEST_SMOKE").is_some();
    let mut count = 0;
    for (window, spec) in [("", crate::spec as fn() -> _), ("--window meeting ", crate::meeting_spec)] {
        let app = spec();
        let sizes = [app.min_size.expect("minimum size"), app.size, (720.0, 562.0)];
        for &(name, load) in app.scenes {
            if !selected.is_empty() && !selected.contains(&name) {
                continue;
            }
            for &(w, h) in &sizes[..if smoke { 2 } else { 3 }] {
                let case = format!("{window}--scene {name} --size {w}x{h} --scale {scale} --theme {theme}");
                let mut state = no_cache();
                load(&mut state);
                let mut rt = runtime_with_spec(state, (w, h), Env::new(dark, scale), spec());
                // A jump or an anchored time menu needs the first layout before it can land.
                if matches!(name, "showcase-unread" | "showcase-top" | "reactions" | "new-event-times") {
                    for _ in 0..60 {
                        rt.frame(1.0 / 60.0);
                    }
                }
                if name == "reactions" {
                    assert!(rt.find("reaction-people").is_some(), "{case}: missing reaction list");
                }
                assert_eq!(rt.viewport(), (w, h), "{case}");
                assert_eq!((rt.env().scale, rt.env().system_dark), (scale, dark), "{case}");
                check(&rt, &case);
                count += 1;
            }
        }
    }
    for name in selected {
        assert!(crate::spec().scenes.iter().chain(crate::meeting_spec().scenes).any(|s| s.0 == name), "unknown scene {name}");
    }
    assert!(count > 0);
    println!("{count} layouts at {scale}× in {theme}");
}

#[test]
fn light() { layouts(1.0, false); }

#[test]
fn dark() { layouts(1.0, true); }

#[test]
fn light_fractional() { layouts(1.25, false); }

#[test]
fn dark_fractional() { layouts(1.25, true); }

#[test]
fn light_hidpi() { layouts(2.0, false); }

#[test]
fn dark_hidpi() { layouts(2.0, true); }
