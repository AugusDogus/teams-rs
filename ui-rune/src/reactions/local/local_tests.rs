use super::*;
use crate::testing::{art, notes, runtime, settle};

#[test]
fn local_emoji_files_are_bounded_sorted_and_validated() {
    let folder = tempfile::tempdir().unwrap();
    let write = |name: &str, bytes: &[u8]| std::fs::write(folder.path().join(name), bytes).unwrap();
    write("b.GIF", &art::animated_gif("fx", 24, 24, 4, 100));
    write("a.png", &art::emoji(128));
    write("c.png", b"broken");
    write("d.gif", &vec![0; super::super::new_emoji::MAX_BYTES + 1]);
    write("e.png", &art::landscape("fx", 513, 16));
    write("f.jpg", &art::emoji(32));
    #[cfg(unix)]
    std::os::unix::fs::symlink(folder.path().join("a.png"), folder.path().join("link.png")).unwrap();
    let files = files::read(folder.path()).unwrap();
    assert!(files.skipped);
    let rows: Vec<_> = files.entries.iter().map(|f| (f.name.as_str(), f.decoded.frames.len())).collect();
    assert_eq!(rows, [("a.png", 1), ("b.GIF", 4)]);
    let mut local = Local { gallery: Gallery::Reading, ..Default::default() };
    let request = local.generation;
    local.close();
    assert!(!local.loaded(request, Ok(files)));
    assert!(!local.open());
}

#[test]
fn local_emoji_motion_follows_the_visible_message_and_animation_preference() {
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join("sample.gif"), art::animated_gif("sample", 32, 32, 4, 100)).unwrap();
    let mut rt = runtime(notes());
    settle(&mut rt);
    rt.update(move |s, tx| {
        s.ui.focused = true;
        s.open_reaction_picker(Pane::Main, PickerFor::Message("1761750900000".into()), "sidebar-filter".into());
        s.load_local_emoji(folder.path().to_owned());
        s.pick_first_local(tx);
    });
    rt.frame(0.01);
    assert!(rt.find("local-preview-art").is_some());
    let pixels = rt.state.ui.reacts.local.preview.as_ref().unwrap().pixels.clone();
    let first = pixels.to_rgba().unwrap();
    for _ in 0..10 {
        rt.frame(1.0 / 60.0);
    }
    let second = pixels.to_rgba().unwrap();
    assert!(first != second, "the visible GIF advances in the focused window");
    assert!(rt.wake_deadline().is_some());
    rt.update(|s, _| s.m.write().prefs.animate_media = false);
    for _ in 0..10 {
        rt.frame(1.0 / 60.0);
    }
    assert!(pixels.to_rgba().unwrap() == second);
    rt.update(|s, _| {
        s.m.write().prefs.animate_media = true;
        s.open(Pane::Main, crate::testing::DESIGN_REVIEW, None);
    });
    for _ in 0..10 {
        rt.frame(1.0 / 60.0);
    }
    assert!(rt.find("local-preview-art").is_none());
    assert!(pixels.to_rgba().unwrap() == second);
}
