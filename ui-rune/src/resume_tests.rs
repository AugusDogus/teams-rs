use super::*;
use crate::testing::{self, settle, showcase};

#[test]
fn maximizing_and_minimizing_preserve_the_normal_frame() {
    let normal = WindowPlacement { position: (-1400, 10), content_size: (1200, 800), scale: 1.5, ..Default::default() };
    let previous = Frame::capture(normal, None);
    let maximized = WindowPlacement { maximized: true, content_size: (2560, 1440), ..normal };
    let frame = Frame::capture(maximized, previous).expect("maximized");
    assert_eq!(frame.placement(), WindowPlacement { maximized: true, ..normal });
    let minimized = WindowPlacement { minimized: true, ..normal };
    assert_eq!(Frame::capture(minimized, Some(frame)), Some(frame));
    let restored = WindowPlacement { restore: Some(((2, 3), (750, 600))), ..maximized };
    let frame = Frame::capture(restored, Some(frame)).expect("restore");
    assert_eq!((frame.position, frame.size), ((2, 3), (750, 600)));
    assert!(Frame::capture(WindowPlacement::default(), None).is_none());
}

#[test]
fn selection_requires_the_same_draft_and_valid_byte_boundaries() {
    let mut s = showcase();
    let edit = &mut s.composer_mut(MAIN).edit;
    edit.insert("a🦀b");
    edit.set_selection(5, 1);
    let saved = Selection::capture(&s).expect("selection");
    s.composer_mut(MAIN).edit.set_selection(0, 0);
    Selection { focus: 2, ..saved.clone() }.apply(&mut s);
    assert_eq!(s.composer(MAIN).edit.focus, 0);
    saved.apply(&mut s);
    assert_eq!((s.composer(MAIN).edit.anchor, s.composer(MAIN).edit.focus), (5, 1));
    s.composer_mut(MAIN).edit.set_selection(0, 0);
    s.composer_mut(MAIN).edit.insert("x");
    saved.apply(&mut s);
    assert_eq!(s.composer(MAIN).edit.anchor, 1);
}

#[test]
fn following_latest_and_explicit_navigation_cancel_history_restoration() {
    let mut s = showcase();
    Resume::load(&s.svc.cache, "tenant", "theo").attach(&mut s, true);
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    rt.update(|s, tx| s.remember_window(tx, true));
    let chat = rt.state.ui.resume.as_ref().and_then(|r| r.last.chat.as_ref()).expect("open chat");
    assert!(chat.anchor.is_none());
    rt.update(|s, tx| {
        s.resume_message("older", -12.0);
        s.list_to_end(crate::scrollbar::Surface::Transcript(MAIN), tx);
        assert!(!s.jumping(MAIN));
        s.resume_message("older", -12.0);
        s.select(MAIN, testing::DESIGN_REVIEW, tx);
        assert!(!s.jumping(MAIN));
    });
}

#[test]
fn reopens_the_same_visible_message_only_for_the_same_account() {
    let mut s = showcase();
    Resume::load(&s.svc.cache, "tenant", "theo").attach(&mut s, true);
    let mut rt = testing::runtime_sized(s, (960.0, 540.0));
    settle(&mut rt);
    rt.update(|_, tx| tx.scroll_to_instant(MAIN.transcript_key(), 0.0, 145.0));
    settle(&mut rt);
    rt.update(|s, tx| s.remember_window(tx, true));
    let saved = rt.state.ui.resume.as_ref().expect("profile").last.clone();
    let (id, offset) = saved.chat.as_ref().and_then(|c| c.anchor.clone()).expect("visible anchor");
    let mut cache = rt.state.svc.cache.clone();
    cache.save(FILE, &Snapshot::Window(saved)).expect("fixture");
    assert!(Resume::load(&cache, "other", "theo").chat().is_none());
    assert!(Resume::load(&cache, "tenant", "other").chat().is_none());
    let resume = Resume::load(&cache, "tenant", "theo");
    assert_eq!(resume.chat().as_deref(), Some(testing::SHOWCASE));
    let mut s = Teams::from_cache(cache, resume.chat());
    let override_cache = s.svc.cache.clone();
    resume.attach(&mut s, true);
    let mut reopened = testing::runtime_sized(s, (960.0, 540.0));
    settle(&mut reopened);
    assert!(!reopened.state.jumping(MAIN));
    assert_eq!(reopened.state.flash_of(MAIN, &id), None);
    let row = testing::element(&reopened, &format!("m-{id}")).rect;
    let view = testing::element(&reopened, "transcript").rect;
    assert!((row[1] - view[1] - offset).abs() < 1.1, "{row:?} {view:?} {offset}");
    let mut explicit = showcase();
    Resume::load(&override_cache, "tenant", "theo").attach(&mut explicit, false);
    assert!(!explicit.jumping(MAIN));
}
