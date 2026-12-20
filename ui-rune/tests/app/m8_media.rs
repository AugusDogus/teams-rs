//! Rich media, offline, over the synthetic fixtures and art: a GIF from
//! elsewhere plays on the poll clock while in view and the window has the
//! focus, and stops when scrolled out of view; a lone emoji plays its
//! strip; the lightbox zooms about the pointer, pans by a drag and toggles
//! by a click; Copy image puts the picture on the clipboard as PNG; a link
//! preview is a card with its picture and site, and ours loses it by its
//! cross in the notes chat only.

use rune::{ElementInfo, MagnifyEvent, Runtime, WheelEvent};
use teams_core::util::LinkPreview;
use teams_rune::testing::{self, NOTES_GIF, art, element, lightbox, notes, settle, showcase, tap};
use teams_rune::{History, Layer, Pic, Teams};

const GIF_ROW: &str = "1761750300000";
const EMOJI_ROW: &str = "1761750600000";
const LINK_ROW: &str = "1761750000000";

fn shown(state: Teams) -> Runtime<Teams> {
    let mut rt = testing::runtime(state);
    settle(&mut rt);
    rt
}

/// The built elements under the one keyed `key`.
fn within(rt: &Runtime<Teams>, key: &str) -> Vec<ElementInfo> {
    let path = element(rt, key).path;
    rt.elements().into_iter().filter(|e| e.path == path || e.path.starts_with(&format!("{path}/"))).collect()
}

/// `pic` comes from the service as `bytes`, and its still and its frames
/// are decoded.
fn arrives(rt: &mut Runtime<Teams>, pic: Pic, bytes: Vec<u8>) {
    rt.update_if(move |s, _| s.on_picture(&pic, Ok(Some(bytes))));
    rt.state.m.read().media.wait_decoding();
    rt.frame(1.0 / 60.0);
}

fn frames(rt: &mut Runtime<Teams>, seconds: f64) {
    let steps = (seconds * 60.0).round() as usize;
    for _ in 0..steps {
        rt.frame(1.0 / 60.0);
    }
}

/// The notes chat with enough short messages after it that its first ones
/// can be scrolled out of view.
fn notes_then_fillers() -> Teams {
    let mut s = notes();
    if let Some(conv) = s.m.write().panes[0].conv.as_mut()
        && let History::Known(messages) = &mut conv.history
    {
        let template = messages[3].clone();
        for i in 0..80u64 {
            let mut m = template.clone();
            m.id = (1_761_760_000_000 + i * 60_000).to_string();
            m.html = format!("<p>Filler {i}</p>");
            messages.push(m);
        }
    }
    s.m.write().panes[0].rev += 1;
    s
}

#[test]
fn a_gif_plays_on_the_poll_clock_while_in_view_and_stops_once_scrolled_out() {
    let mut rt = shown(notes_then_fillers());
    let row = format!("m-{GIF_ROW}");
    rt.update(|_, tx| tx.scroll_into_view(row.clone()));
    settle(&mut rt);
    rt.update(|s, _| s.ui.focused = true);
    let gif = Pic::Remote(NOTES_GIF.to_owned());
    arrives(&mut rt, gif.clone(), art::animated_gif("fx-t", 240, 160, 4, 100));
    assert_eq!(rt.state.m.read().media.anims.frame(&gif), Some(0), "its frames came, the first shown");
    let drawn = within(&rt, &format!("m-{GIF_ROW}")).into_iter().find(|e| e.key.as_deref() == Some("pic0")).map(|e| e.role);
    assert_eq!(drawn, Some("image"));

    // Four frames a tenth of a second each, on the poll's clock.
    let mut seen = Vec::new();
    for _ in 0..30 {
        rt.frame(1.0 / 60.0);
        seen.push(rt.state.m.read().media.anims.frame(&gif).unwrap_or(usize::MAX));
    }
    seen.dedup();
    assert!(seen.len() >= 4 && seen.windows(2).all(|w| w[1] == (w[0] + 1) % 4), "it steps a frame at a time: {seen:?}");
    assert!(rt.wake_deadline().is_some(), "and asks to be woken for the next");

    // Out of focus it holds its frame.
    rt.update(|s, _| s.ui.focused = false);
    rt.frame(1.0 / 60.0);
    let held = rt.state.m.read().media.anims.frame(&gif);
    frames(&mut rt, 0.5);
    assert_eq!(rt.state.m.read().media.anims.frame(&gif), held, "not playing while the window hasn't the focus");
    rt.update(|s, _| s.ui.focused = true);
    frames(&mut rt, 0.25);
    assert_ne!(rt.state.m.read().media.anims.frame(&gif), held, "and goes on once it has");

    // Scrolled to the newest, far below: it stops, and nothing wakes the
    // window for it.
    rt.update(|_, tx| tx.scroll_to_bottom_instant(teams_rune::Pane::Main.transcript_key()));
    settle(&mut rt);
    assert!(!testing::keys(&rt, "m-").contains(&format!("m-{GIF_ROW}")), "the GIF's row is out of view");
    let at = rt.state.m.read().media.anims.frame(&gif);
    frames(&mut rt, 1.0);
    assert_eq!(rt.state.m.read().media.anims.frame(&gif), at, "it doesn't step out of view");
    assert!(!rt.state.m.read().media.anims.any_in_view());
    assert_eq!(rt.wake_deadline(), None, "nothing is due: the window idles");
}

#[test]
fn a_gif_stops_while_another_view_hides_the_transcript_and_plays_on_return() {
    let mut rt = shown(notes());
    let row = format!("m-{GIF_ROW}");
    rt.update(|_, tx| tx.scroll_into_view(row.clone()));
    settle(&mut rt);
    rt.update(|s, _| s.ui.focused = true);
    let gif = Pic::Remote(NOTES_GIF.to_owned());
    arrives(&mut rt, gif.clone(), art::animated_gif("fx-t", 240, 160, 4, 100));
    frames(&mut rt, 0.25);
    assert!(rt.state.m.read().media.anims.any_in_view(), "playing in the chat");

    // The calendar: the transcript isn't drawn, so nothing plays, and
    // nothing wakes the window for it.
    rt.update(|s, _| s.show_view(teams_model::AppView::Calendar));
    settle(&mut rt);
    let held = rt.state.m.read().media.anims.frame(&gif);
    frames(&mut rt, 1.0);
    assert_eq!(rt.state.m.read().media.anims.frame(&gif), held, "it doesn't step behind the calendar");
    assert!(!rt.state.m.read().media.anims.any_in_view());
    // Nothing wakes the window for the GIF; the calendar's now line asks
    // for its next minute, and nothing sooner.
    assert!(rt.wake_deadline().is_none_or(|d| d > 30.0), "the window idles: {:?}", rt.wake_deadline());

    // Back to the chat, it plays again.
    rt.update(|s, _| s.show_view(teams_model::AppView::Chat));
    frames(&mut rt, 0.25);
    assert!(rt.state.m.read().media.anims.any_in_view());
    assert_ne!(rt.state.m.read().media.anims.frame(&gif), held, "and steps");
}

#[test]
fn a_gif_stops_under_the_files_tab_and_once_its_thread_closes() {
    // The channel's Files tab over the transcript (the notes chat stands
    // in for a channel): its GIF stops, and plays again once the tab
    // closes, from the rows its list still shows.
    let mut rt = shown(notes());
    rt.update(|_, tx| tx.scroll_into_view(format!("m-{GIF_ROW}")));
    settle(&mut rt);
    rt.update(|s, _| s.ui.focused = true);
    let gif = Pic::Remote(NOTES_GIF.to_owned());
    arrives(&mut rt, gif.clone(), art::animated_gif("fx-t", 240, 160, 4, 100));
    frames(&mut rt, 0.25);
    assert!(rt.state.m.read().media.anims.any_in_view(), "playing in the chat");
    rt.update(|s, _| {
        s.ui.files = Some(teams_rune::FilesPanel { channel_id: "48:notes".to_owned(), drive_id: None, path: Vec::new(), entries: Vec::new(), listing: teams_rune::Listing::Listed })
    });
    settle(&mut rt);
    let held = rt.state.m.read().media.anims.frame(&gif);
    frames(&mut rt, 1.0);
    assert_eq!(rt.state.m.read().media.anims.frame(&gif), held, "it doesn't step under the tab");
    assert!(!rt.state.m.read().media.anims.any_in_view());
    assert_eq!(rt.wake_deadline(), None, "nothing wakes the window for it");
    rt.update(|s, _| s.ui.files = None);
    frames(&mut rt, 0.25);
    assert!(rt.state.m.read().media.anims.any_in_view(), "playing again");
    assert_ne!(rt.state.m.read().media.anims.frame(&gif), held, "and steps");

    // A thread holding the GIF, closed: it stops.
    let gif_message = rt.state.m.read().panes[0].conv.as_ref().and_then(|c| c.messages().iter().find(|m| m.id == GIF_ROW).cloned()).expect("the GIF's message");
    let mut s = testing::thread();
    if let Some(conv) = s.m.write().panes[teams_rune::Pane::Thread.ix()].conv.as_mut()
        && let History::Known(messages) = &mut conv.history
    {
        messages.push(gif_message);
    }
    s.m.write().panes[teams_rune::Pane::Thread.ix()].rev += 1;
    let mut rt = shown(s);
    rt.update(|s, _| s.ui.focused = true);
    arrives(&mut rt, gif.clone(), art::animated_gif("fx-t", 240, 160, 4, 100));
    frames(&mut rt, 0.25);
    assert!(rt.state.m.read().media.anims.any_in_view(), "playing in the thread");
    rt.update(|s, _| s.close_thread());
    settle(&mut rt);
    let held = rt.state.m.read().media.anims.frame(&gif);
    frames(&mut rt, 1.0);
    assert_eq!(rt.state.m.read().media.anims.frame(&gif), held, "it doesn't step once the thread is closed");
    assert!(!rt.state.m.read().media.anims.any_in_view());
}

#[test]
fn a_lone_emoji_plays_its_strip_in_its_slot() {
    let mut rt = shown(notes());
    rt.update(|s, _| s.ui.focused = true);
    let pic = Pic::Emoji("laugh".to_owned());
    assert!(!rt.state.m.write().media.anims.want_strip(&pic), "its strip was asked for when its row came into view");
    rt.update_if(move |s, _| {
        s.m.write().media.strip_fetched(&Pic::Emoji("laugh".to_owned()), Ok(art::emoji_strip(40, 6)));
        false
    });
    rt.state.m.read().media.wait_decoding();
    rt.frame(1.0 / 60.0);
    let slot = within(&rt, &format!("m-{EMOJI_ROW}")).into_iter().find(|e| e.key.as_deref() == Some("emoji-art")).map(|e| (e.role, e.rect));
    assert_eq!(slot.map(|(role, r)| (role, r[2], r[3])), Some(("image", 40.0, 40.0)), "in its 40 pt slot");
    let first = rt.state.m.read().media.anims.frame(&pic);
    frames(&mut rt, 0.1);
    assert_ne!(rt.state.m.read().media.anims.frame(&pic), first, "40 ms a frame");
}

#[test]
fn the_lightbox_zooms_about_the_pointer_pans_by_a_drag_and_toggles_by_a_click() {
    let mut rt = shown(lightbox());
    let fitted = element(&rt, "lightbox-img").rect;
    // A point of the picture under the pointer, a quarter in from its left.
    let (x, y) = (fitted[0] + fitted[2] * 0.25, fitted[1] + fitted[3] * 0.5);
    let u = (x - fitted[0]) / fitted[2];
    rt.wheel_event(WheelEvent::new(0.0, 100.0).at(x, y).precise(true));
    settle(&mut rt);
    let zoomed = element(&rt, "lightbox-img").rect;
    assert_eq!(rt.state.ui.layers.lightbox.as_ref().map(|l| l.view.zoom), Some(2.0), "a hundred points away (a trackpad's) zooms twice");
    assert!((zoomed[2] - fitted[2] * 2.0).abs() < 0.5 && (zoomed[3] - fitted[3] * 2.0).abs() < 0.5, "{zoomed:?} from {fitted:?}");
    let still = zoomed[0] + zoomed[2] * u;
    assert!((still - x).abs() < 0.5, "the point under the pointer stays under it: {still} vs {x}");

    // A drag pans, and isn't a click.
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    for i in 1..=6 {
        rt.pointer_move(x + 5.0 * i as f32, y + 3.0 * i as f32);
        rt.frame(1.0 / 60.0);
    }
    rt.pointer_up(x + 30.0, y + 18.0);
    settle(&mut rt);
    let panned = element(&rt, "lightbox-img").rect;
    assert!((panned[0] - zoomed[0] - 30.0).abs() < 0.5 && (panned[1] - zoomed[1] - 18.0).abs() < 0.5, "{panned:?} from {zoomed:?}");
    assert_eq!(rt.state.ui.layers.lightbox.as_ref().map(|l| l.view.zoom), Some(2.0), "a drag doesn't toggle");

    // A click toggles back to the fit, centred.
    tap(&mut rt, "lightbox-img");
    settle(&mut rt);
    assert_eq!(element(&rt, "lightbox-img").rect, fitted);
    // A pinch zooms too, and the wheel toward the user back out.
    rt.magnify_event(MagnifyEvent::new(0.5).at(550.0, 380.0));
    settle(&mut rt);
    assert_eq!(rt.state.ui.layers.lightbox.as_ref().map(|l| l.view.zoom), Some(1.5));
    rt.wheel_event(WheelEvent::new(0.0, -400.0).at(550.0, 380.0));
    settle(&mut rt);
    assert_eq!(element(&rt, "lightbox-img").rect, fitted, "never smaller than the fit");
}

#[test]
fn copy_image_puts_the_picture_on_the_clipboard_from_its_menu() {
    let mut rt = shown(lightbox());
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    let r = element(&rt, "lightbox-img").rect;
    let (x, y) = (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    settle(&mut rt);
    assert_eq!(rt.state.ui.layers.top(), Some(Layer::ImageMenu), "a right click opens its menu over the lightbox");
    testing::tap_label(&mut rt, "menuitem", "Copy image");
    settle(&mut rt);
    assert_eq!(rt.state.ui.layers.top(), Some(Layer::Lightbox), "the menu closes");
    assert!(rt.state.notice_text().is_some_and(|t| t.contains("offline")), "offline with nothing cached, it says why: {:?}", rt.state.notice_text());
    assert!(clipboard.content().is_none());

    // The service's full size, as a JPEG would come: made PNG off the UI
    // thread, then on the clipboard.
    let mut jpeg = std::io::Cursor::new(Vec::new());
    let picture = image::load_from_memory(&art::landscape("fx-img-1", 300, 150)).map(|i| i.to_rgb8());
    assert!(picture.is_ok_and(|p| p.write_to(&mut jpeg, image::ImageFormat::Jpeg).is_ok()));
    let bytes = jpeg.into_inner();
    rt.update_if(move |s, _| s.on_image_for_copy("fx-img-1", Ok((bytes, true))));
    rt.state.m.read().media.wait_decoding();
    // The web worker's wake must request the poll without another input.
    assert!(rt.update_if(|s, _| s.take_decoded_pictures()));
    rt.frame(1.0 / 60.0);
    let copied = clipboard.content().and_then(|c| c.image().map(|i| (i.size(), i.png().starts_with(b"\x89PNG"))));
    assert_eq!(copied, Some(((300, 150), true)));
    assert_eq!(rt.state.notice_text(), Some("Image copied"));
}

#[test]
fn a_masked_link_loses_its_picture_and_leaves_remove_clear_of_the_title() {
    let mut s = notes();
    s.ui.shell.pane.set_width(338.0);
    let title = "Offsite agenda and workshop schedule ".repeat(5);
    if let Some(History::Known(messages)) = s.m.write().panes[0].conv.as_mut().map(|c| &mut c.history) {
        messages.iter_mut().find(|m| m.id == LINK_ROW).expect("notes preview").links[0].title = title.clone();
    }
    let mut rt = testing::runtime_sized(s, testing::min_size().unwrap_or((720.0, 480.0)));
    rt.update(|_, tx| tx.scroll_into_view(format!("m-{LINK_ROW}")));
    settle(&mut rt);
    arrives(&mut rt, Pic::LinkThumb("https://www.example.com/offsite.png".into()), art::landscape("fx-offsite", 720, 320));
    settle(&mut rt);
    assert!(within(&rt, "link-open").iter().any(|e| e.role == "image"));
    rt.update(|s, _| s.m.write().prefs.streamer_mode = true);
    settle(&mut rt);
    let body = within(&rt, "link-open");
    assert!(!body.iter().any(|e| e.role == "image"));
    let words = body.iter().find(|e| e.text.as_deref() == Some(title.as_str())).expect("title").rect;
    let remove = element(&rt, "link-x-0").rect;
    assert!(words[0] + words[2] <= remove[0], "{words:?} beside {remove:?}");
    assert!(!element(&rt, "link-open").description.unwrap_or_default().contains("example.com"));
}

#[test]
fn a_link_preview_is_a_card_and_ours_loses_it_by_its_cross_in_the_notes_chat_only() {
    let mut rt = shown(notes());
    let card = within(&rt, &format!("m-{LINK_ROW}"));
    let texts: Vec<String> = card.iter().filter_map(|e| e.text.clone()).collect();
    assert!(texts.iter().any(|t| t == "Offsite agenda") && texts.iter().any(|t| t == "example.com"), "{texts:?}");
    let thumb = Pic::LinkThumb("https://www.example.com/offsite.png".to_owned());
    assert!(rt.state.m.read().media.holds(&thumb), "its picture is asked for");
    arrives(&mut rt, thumb, art::landscape("fx-offsite", 720, 320));
    settle(&mut rt);
    let link = within(&rt, &format!("m-{LINK_ROW}")).into_iter().find(|e| e.key.as_deref() == Some("link-0")).map(|e| e.rect);
    let picture = within(&rt, "link-0").into_iter().find(|e| e.role == "image").map(|e| e.rect);
    let (Some(link), Some(picture)) = (link, picture) else { panic!("no card {link:?} or picture {picture:?}") };
    assert!(picture[3] == 160.0 && picture[2] >= link[2] - 2.0 && picture[1] - link[1] <= 1.0, "its picture across the card's top, 160 pt tall: {picture:?} in {link:?}");

    // The composer over the transcript's foot leaves the card's top above
    // the list's: brought into view, its cross is pressed.
    rt.update(|_, tx| tx.scroll_into_view(format!("m-{LINK_ROW}")));
    settle(&mut rt);
    // The kit's icon button, saying what it does, out of the Tab order.
    let cross = testing::element(&rt, "link-x-0");
    let open = testing::element(&rt, "link-open");
    assert_eq!((open.role, open.label.as_deref(), open.focusable), ("link", Some("Offsite agenda"), true));
    assert!(!cross.path.starts_with(&open.path), "Remove is outside the link");
    assert_eq!((cross.role, cross.label.as_deref(), cross.help.as_deref()), ("button", Some("Remove preview"), Some("Remove preview")));
    assert!(!cross.focusable, "a press on it leaves the box typing");
    rt.update(|_, tx| tx.focus("link-open", true));
    settle(&mut rt);
    testing::press(&mut rt, rune::Key::Enter, rune::Mods::default());
    assert_eq!(rt.take_url_requests(), ["https://www.example.com/offsite"]);
    tap(&mut rt, "link-open");
    assert_eq!(rt.take_url_requests(), ["https://www.example.com/offsite"]);
    tap(&mut rt, "link-x-0");
    assert!(rt.take_url_requests().is_empty(), "Remove never opens the page");
    settle(&mut rt);
    let m = |rt: &Runtime<Teams>| rt.state.m.read().panes[0].conv.as_ref().and_then(|c| c.messages().iter().find(|m| m.id == LINK_ROW).cloned());
    assert_eq!(m(&rt).map(|m| m.links.len()), Some(0), "the card goes");
    let raw: Option<serde_json::Value> = m(&rt).and_then(|m| serde_json::from_str(m.links_raw.as_deref()?).ok());
    assert_eq!(raw.map(|r| r[0]["previewenabled"].clone()), Some(serde_json::Value::Bool(false)), "the property goes back with it turned off");

    // Elsewhere nothing changes, and the toast says why.
    let mut s = showcase();
    s.m.write().me = testing::fixture_me();
    if let Some(conv) = s.m.write().panes[0].conv.as_mut()
        && let History::Known(messages) = &mut conv.history
        && let Some(ours) = messages.iter_mut().find(|m| m.from_me)
    {
        ours.links = vec![LinkPreview { url: "https://www.example.com/x".into(), title: "X".into(), description: String::new(), image_url: String::new() }];
        ours.links_raw = Some(r#"[{"url":"https://www.example.com/x"}]"#.into());
    }
    let mut rt = shown(s);
    let ours = rt.state.m.read().panes[0].conv.as_ref().and_then(|c| c.messages().iter().find(|m| m.from_me).map(|m| m.id.clone())).unwrap_or_default();
    rt.update(|_, tx| tx.scroll_into_view(format!("m-{ours}")));
    settle(&mut rt);
    tap(&mut rt, "link-x-0");
    settle(&mut rt);
    let left = rt.state.m.read().panes[0].conv.as_ref().and_then(|c| c.messages().iter().find(|m| m.id == ours).map(|m| m.links.len()));
    assert_eq!(left, Some(1), "nothing changed");
    assert!(rt.state.notice_text().is_some_and(|t| t.starts_with("Preview not removed")), "{:?}", rt.state.notice_text());
}
