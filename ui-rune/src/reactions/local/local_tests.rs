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
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new(&mut jpeg).encode_image(&image::RgbImage::new(16, 16)).unwrap();
    write("image.JPEG", &jpeg);
    // A supported extension gets the file inspected. The actual format comes from the bytes.
    write("f.jpg", &art::emoji(32));
    write("ignored.txt", &art::emoji(16));
    #[cfg(unix)]
    std::os::unix::fs::symlink(folder.path().join("a.png"), folder.path().join("link.png")).unwrap();
    let files = files::read(folder.path(), 1.0).unwrap();
    assert!(files.skipped);
    let rows: Vec<_> = files.entries.iter().map(|f| (f.name.as_str(), f.grid.frames.len())).collect();
    assert_eq!(rows, [("a.png", 1), ("b.GIF", 4), ("f.jpg", 1), ("image.JPEG", 1)]);
    let mut local = Local { tab: Some(0), reading: Some(0), ..Default::default() };
    let request = local.generation;
    local.close();
    assert!(!local.loaded(request, Ok(files)));
    assert!(!local.open());
    assert_eq!(local.matches("").count(), 4, "a read can finish while hidden");
    assert!(!local.loaded(request, Err("obsolete")));
    assert_eq!(local.matches("").count(), 4);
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
        s.load_local_emoji(folder.path().to_owned(), 1.0);
        s.switch_emoji_tab(true, tx);
        s.pick_first_local(tx);
    });
    rt.frame(0.01);
    assert!(rt.find("local-preview-art").is_some());
    let pixels = rt.state.ui.reacts.local.preview.as_ref().unwrap().art.pixels.clone();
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

#[test]
fn local_emoji_grid_plays_matches_only_and_releases_its_clock() {
    let folder = tempfile::tempdir().unwrap();
    for name in ["first", "second"] {
        std::fs::write(folder.path().join(format!("{name}.gif")), art::animated_gif(name, 128, 128, 4, 100)).unwrap();
    }
    std::fs::write(folder.path().join("still.png"), art::emoji(128)).unwrap();
    let mut rt = runtime(notes());
    settle(&mut rt);
    rt.update(|s, tx| {
        s.ui.focused = true;
        s.open_reaction_picker(Pane::Main, PickerFor::Message("1761750900000".into()), "sidebar-filter".into());
        s.load_local_emoji(folder.path().to_owned(), 1.0);
        assert_eq!(s.play_local_emoji(0.0, true), None, "preloading starts no animation");
        s.switch_emoji_tab(true, tx);
    });
    rt.frame(0.01);
    let Gallery::Ready { entries, .. } = &rt.state.ui.reacts.local.gallery else { panic!("missing grid") };
    let [a, b, still] = [0, 1, 2].map(|i| entries[i].grid.pixels.clone());
    let first = [&a, &b, &still].map(Pixels::signature);
    for _ in 0..10 {
        rt.frame(1.0 / 60.0);
    }
    assert_ne!(first[0], a.signature());
    assert_ne!(first[1], b.signature());
    assert_eq!(first[2], still.signature());
    rt.update(|s, _| s.ui.reacts.picker.search = TextEdit::new(" FIRST "));
    rt.frame(0.01);
    let paused = b.signature();
    let matched = a.signature();
    for _ in 0..12 {
        rt.frame(1.0 / 60.0);
    }
    assert_eq!(paused, b.signature());
    assert_ne!(matched, a.signature());
    rt.update(|s, _| s.ui.reacts.picker.search = TextEdit::new("still"));
    assert_eq!(rt.state.play_local_emoji(2.0, true), None);
    rt.update(|s, _| s.ui.reacts.picker.search = TextEdit::new(""));
    assert_eq!(rt.state.play_local_emoji(2.0, false), None);
    assert!(rt.state.play_local_emoji(2.0, true).is_some());
    rt.update(|s, tx| s.switch_emoji_tab(false, tx));
    assert_eq!(rt.state.play_local_emoji(3.0, true), None);
    rt.update(|s, tx| s.switch_emoji_tab(true, tx));
    assert!(rt.state.play_local_emoji(4.0, true).is_some());
    let Gallery::Ready { entries, .. } = &rt.state.ui.reacts.local.gallery else { panic!("missing cached grid") };
    assert_eq!(entries[0].grid.pixels.signature(), a.signature(), "same animation after switching back");
    rt.update(|s, _| s.close_layer(Layer::ReactionPicker));
    assert_eq!(rt.state.play_local_emoji(5.0, true), None);
}

#[test]
fn local_emoji_filter_detail_and_transparency_at_each_display_size() {
    let folder = tempfile::tempdir().unwrap();
    // Alternating opaque red and hidden blue columns should cover every
    // interior pixel about halfway, without stripes or a blue fringe.
    let stripes =
        image::RgbaImage::from_fn(128, 64, |x, _| if x % 2 == 0 { image::Rgba([255, 0, 0, 255]) } else { image::Rgba([0, 0, 255, 0]) });
    stripes.save(folder.path().join("stripes.png")).unwrap();
    for (scale, sizes) in [(1.0, [(26, 13), (15, 8), (64, 32)]), (2.0, [(52, 26), (30, 15), (128, 64)])] {
        let files = files::read(folder.path(), scale).unwrap();
        let face = &files.entries[0];
        for (stream, size) in [&face.grid, &face.chip, &face.cover].into_iter().zip(sizes) {
            assert_eq!((stream.width, stream.height), size);
            assert_eq!(stream.frames.len(), 1);
            if stream.width <= 52 {
                for pixel in stream.frames[0].0.as_chunks::<4>().0.iter().take(stream.width as usize - 3).skip(3) {
                    assert_eq!(&pixel[..3], &[255, 0, 0]);
                    assert!((125..=130).contains(&pixel[3]), "{pixel:?}");
                }
            }
        }
    }
}
