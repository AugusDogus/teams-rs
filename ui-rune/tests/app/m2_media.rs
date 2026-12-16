//! Pictures, offline, over the synthetic fixtures and synthetic art
//! (`testing::art`): what the service would send is fed through the named
//! method the network calls (`on_picture`), and the decoder is waited for
//! as a scene waits for it. A loaded avatar takes the initials' place in
//! the sidebar and the transcript; a failed fetch keeps the initials and
//! isn't asked again until its time; the memory bound lets the pictures
//! used longest ago go; a message's picture fills the box kept for it and
//! opens in the lightbox; the GPUI app's image cache is read, never
//! written.

use std::path::{Path, PathBuf};

use rune::{ElementInfo, Key, Mods, Runtime};
use teams_rune::media::RETRY_AFTER;
use teams_rune::testing::{self, art, element, fixture_me, fixtures, no_cache, press, settle, showcase, tap};
use teams_rune::{Cache, Limits, Media, Pane, Pic, Region, Teams};

const MIRA: &str = "19:fx-me_fx-mira@unq.gbl.spaces";
const TOMAS: &str = "19:fx-me_fx-tomas@unq.gbl.spaces";
/// The last chat Recent lists.
const LAST_RECENT: &str = "19:fx-me_fx-yara@unq.gbl.spaces";
/// A message of Sloane's in her chat, and the showcase's picture and lone
/// emoji.
const MIRA_RUN_START: &str = "1793241900024";
const MIRA_PICTURE: &str = "1761664800000";
const MIRA_EMOJI: &str = "1761665100000";

fn signed_in(mut s: Teams) -> Teams {
    s.m.write().me = fixture_me();
    s
}

fn shown(state: Teams) -> Runtime<Teams> {
    let mut rt = testing::runtime(state);
    settle(&mut rt);
    rt
}

/// `pic` comes from the service as `bytes`, and is decoded.
fn arrives(rt: &mut Runtime<Teams>, pic: Pic, bytes: Vec<u8>) {
    rt.update_if(move |s, _| s.on_picture(&pic, Ok(Some(bytes))));
    rt.state.m.read().media.wait_decoding();
    settle(rt);
}

/// The built elements under the one keyed `key`.
fn within(rt: &Runtime<Teams>, key: &str) -> Vec<ElementInfo> {
    let path = element(rt, key).path;
    rt.elements().into_iter().filter(|e| e.path == path || e.path.starts_with(&format!("{path}/"))).collect()
}

fn texts(elements: &[ElementInfo]) -> Vec<String> {
    elements.iter().filter_map(|e| e.text.clone()).collect()
}

fn pictures_in(elements: &[ElementInfo]) -> Vec<&ElementInfo> {
    elements.iter().filter(|e| e.role == "image").collect()
}

fn reveal(rt: &mut Runtime<Teams>, key: &str) {
    let key = key.to_owned();
    rt.update(|_, tx| tx.scroll_into_view(key.clone()));
    settle(rt);
}

/// A click in the middle of `rect`.
fn click(rt: &mut Runtime<Teams>, rect: [f32; 4]) {
    let (x, y) = (rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(rt);
}

#[test]
fn a_loaded_avatar_takes_the_place_of_the_initials_in_the_sidebar_and_the_transcript() {
    let mut s = signed_in(fixtures());
    s.open(Pane::Main, MIRA, None);
    let mut rt = shown(s);
    let row = format!("c-{MIRA}");
    let message = format!("m-{MIRA_RUN_START}");
    assert!(texts(&within(&rt, &row)).contains(&"SA".to_owned()), "initials before the picture comes");
    assert!(pictures_in(&within(&rt, &row)).is_empty());
    assert!(texts(&within(&rt, &message)).contains(&"SA".to_owned()));
    let mira = Pic::Avatar("fx-mira".to_owned());
    assert!(rt.state.m.read().media.holds(&mira), "the rows in view asked for her picture");

    arrives(&mut rt, mira, art::portrait("fx-mira", 64));
    for key in [&row, &message] {
        let elements = within(&rt, key);
        assert!(!texts(&elements).contains(&"SA".to_owned()), "{key}: the initials gave way: {:?}", texts(&elements));
        let pictures = pictures_in(&elements);
        assert_eq!(pictures.len(), 1, "{key}: her picture");
        assert_eq!(pictures[0].label.as_deref(), Some("Sloane Avery"));
        assert_eq!([pictures[0].rect[2], pictures[0].rect[3]], [32.0, 32.0], "{key}: a 32 pt disc");
        assert_eq!(pictures[0].radius, 16.0);
    }
    // Someone else's row is as it was.
    assert!(texts(&within(&rt, &format!("c-{TOMAS}"))).contains(&"TL".to_owned()));
}

#[test]
fn a_failed_fetch_keeps_the_initials_and_is_asked_again_only_once_its_time_comes() {
    let mut rt = shown(signed_in(fixtures()));
    let tomas = Pic::Avatar("fx-tomas".to_owned());
    let row = format!("c-{TOMAS}");
    let away = format!("c-{LAST_RECENT}");
    // Every row has been in view once, so each picture has been asked for
    // (offline, none is answered but those the test answers).
    reveal(&mut rt, &away);
    reveal(&mut rt, &row);
    assert!(rt.state.m.read().media.pending(&tomas), "asked for");
    rt.update_if(|s, _| s.on_picture(&Pic::Avatar("fx-tomas".to_owned()), Err(anyhow::anyhow!("avatar request failed"))));
    settle(&mut rt);
    let asked = rt.state.m.read().media.fetches();
    assert!(!rt.state.m.read().media.pending(&tomas));
    // Scrolled away and back, many frames on: no request goes again.
    for _ in 0..3 {
        reveal(&mut rt, &away);
        reveal(&mut rt, &row);
    }
    for _ in 0..120 {
        rt.frame(1.0 / 60.0);
    }
    assert_eq!(rt.state.m.read().media.fetches(), asked, "not asked again soon after it failed");
    assert!(!rt.state.m.read().media.pending(&tomas));
    assert!(texts(&within(&rt, &row)).contains(&"TL".to_owned()), "the initials stay");
    assert!(pictures_in(&within(&rt, &row)).is_empty());

    // Once its time has come, coming into view asks again, once.
    rt.frame(RETRY_AFTER);
    reveal(&mut rt, &away);
    reveal(&mut rt, &row);
    assert_eq!(rt.state.m.read().media.fetches(), asked + 1, "asked again after {RETRY_AFTER} s");
    assert!(rt.state.m.read().media.pending(&tomas));
    reveal(&mut rt, &away);
    reveal(&mut rt, &row);
    assert_eq!(rt.state.m.read().media.fetches(), asked + 1, "and only once while that one is on its way");
}

#[test]
fn meeting_tiles_request_the_initial_roster_and_keep_active_portraits_when_chat_goes_idle() {
    let (mut main, meeting, dialer) = testing::calls::prejoin_apart();
    // The idle budget is smaller than one decoded portrait.
    main.m.write().media = Media::quiet(None, Limits { entries: 100, bytes: 32 * 1024 });
    let mut rt = testing::meeting_runtime(meeting);
    settle(&mut rt);
    tap(&mut rt, "prejoin-join");
    let call = dialer.calls().pop().unwrap_or_default();
    let face = Pic::Avatar("fx-mira".to_owned());
    let tile = "call-tile-8:orgid:fx-mira";
    assert!(main.m.read().media.pending(&face), "already present at join");
    assert!(texts(&within(&rt, tile)).contains(&"SA".to_owned()));
    arrives(&mut rt, face.clone(), art::portrait("fx-mira", 64));
    assert_eq!(pictures_in(&within(&rt, tile)).len(), 1);

    main.m.write_here().media.trim_at_rest();
    tap(&mut rt, "call-mic");
    assert_eq!(pictures_in(&within(&rt, tile)).len(), 1, "still drawn before anyone else joins");
    call.with(|c| c.roster[1].active = false);
    rt.update_if(|s, _| s.tick_call());
    main.m.write_here().media.trim_at_rest();
    assert!(!main.m.read().media.holds(&face), "released on departure");

    call.with(|c| c.roster[1].active = true);
    rt.update_if(|s, _| s.tick_call());
    assert!(main.m.read().media.pending(&face), "requested again on return");
    arrives(&mut rt, face.clone(), art::portrait("fx-mira", 64));
    tap(&mut rt, "call-leave");
    main.m.write_here().media.trim_at_rest();
    assert!(!main.m.read().media.holds(&face), "released on hangup");
}

#[test]
fn past_its_bounds_the_store_lets_the_pictures_used_longest_ago_go_but_not_those_in_view() {
    // No sidebar, so nothing is in view but what the test shows.
    let mut s = signed_in(no_cache());
    let one = 64 * 64 * 4 * 4 / 3;
    s.m.write().media = Media::quiet(None, Limits { entries: 3, bytes: usize::MAX });
    let mut rt = shown(s);
    let avatar = |n: usize| Pic::Avatar(format!("fx-gone-{n}"));
    rt.update(|s, _| s.m.write().media.show(Region::Lightbox, vec![Pic::Avatar("fx-gone-0".to_owned())]));
    for n in 0..5 {
        arrives(&mut rt, avatar(n), art::portrait(&format!("fx-gone-{n}"), 64));
    }
    let media = &rt.state.m.read().media;
    assert_eq!(media.len(), 3, "three entries at most");
    assert!(media.holds(&avatar(0)), "the one in view stays");
    assert!(!media.holds(&avatar(1)) && !media.holds(&avatar(2)), "the oldest went");
    assert!(media.holds(&avatar(3)) && media.holds(&avatar(4)), "the newest stay");
    assert_eq!(media.decoded_bytes(), 3 * one);

    let mut idle = signed_in(no_cache());
    idle.m.write().media = Media::quiet(None, Limits { entries: 4, bytes: usize::MAX });
    let mut idle = shown(idle);
    idle.state.m.write().media.show(Region::Lightbox, vec![avatar(0)]);
    for n in 0..4 {
        arrives(&mut idle, avatar(n), art::portrait(&format!("fx-gone-{n}"), 64));
    }
    idle.state.m.write().media.trim_at_rest();
    let kept = &idle.state.m.read().media;
    assert!(kept.holds(&avatar(0)) && kept.holds(&avatar(3)));
    assert_eq!(kept.decoded_bytes(), 2 * one);

    // Bounded in decoded bytes: two portraits' worth keeps two.
    let mut s = signed_in(no_cache());
    s.m.write().media = Media::quiet(None, Limits { entries: 100, bytes: 2 * one + one / 2 });
    let mut rt = shown(s);
    for n in 0..4 {
        arrives(&mut rt, avatar(n), art::portrait(&format!("fx-gone-{n}"), 64));
    }
    let media = &rt.state.m.read().media;
    assert_eq!((media.len(), media.decoded_bytes()), (2, 2 * one));
    assert!(media.holds(&avatar(2)) && media.holds(&avatar(3)));
    assert!(media.picture(&avatar(0)).is_none(), "one that went is drawn as initials again");
}

#[test]
fn past_its_bounds_the_store_keeps_the_bundled_faces_drawn() {
    // The GPUI app holds the bundled faces for its whole life
    // (`load_reaction_images`), so a face of one is never blank: none may
    // go, however long ago it was last drawn.
    let mut s = signed_in(no_cache());
    let bundled: Vec<Pic> = teams_rune::reactions::bundled_art().map(|(pic, _)| pic).collect();
    for key in ["like", "heart", "laugh", "surprised", "sad", "angry", "applause"] {
        assert!(bundled.contains(&Pic::Reaction(key.to_owned())), "missing bundled {key}");
    }
    s.m.write().media = Media::quiet(None, Limits { entries: bundled.len() + 2, bytes: usize::MAX }).with_bundled(teams_rune::reactions::bundled_art());
    let mut rt = shown(s);
    let avatar = |n: usize| Pic::Avatar(format!("fx-gone-{n}"));
    for n in 0..5 {
        arrives(&mut rt, avatar(n), art::portrait(&format!("fx-gone-{n}"), 64));
    }
    let media = &rt.state.m.read().media;
    for pic in &bundled {
        assert!(media.picture(pic).is_some(), "{pic:?} drawn, never asked for again");
        assert!(!media.pending(pic));
    }
    assert_eq!(media.len(), bundled.len() + 2, "still bounded");
    assert!(media.holds(&avatar(3)) && media.holds(&avatar(4)) && !media.holds(&avatar(0)), "the oldest of the rest went");
}

#[test]
fn a_messages_picture_fills_the_box_kept_for_it_and_opens_in_the_lightbox() {
    let mut rt = shown(showcase());
    let row = format!("m-{MIRA_PICTURE}");
    reveal(&mut rt, &row);
    let before = element(&rt, &row).rect;
    let frame = |rt: &Runtime<Teams>| within(rt, &row).into_iter().find(|e| e.key.as_deref() == Some("pic0")).unwrap_or_else(|| panic!("no pic0"));
    let box_before = frame(&rt).rect;
    assert_eq!([box_before[2], box_before[3]], [240.0, 160.0], "its declared size, which fits");
    assert_ne!(frame(&rt).role, "image");
    assert!(texts(&within(&rt, &row)).contains(&"[Image]".to_owned()), "the box says what it copies as until then");
    assert!(rt.state.m.read().media.holds(&Pic::Message("fx-img-2".to_owned())), "asked for once in view");

    arrives(&mut rt, Pic::Message("fx-img-2".to_owned()), art::landscape("fx-img-2", 240, 160));
    let picture = frame(&rt);
    assert_eq!(picture.role, "image", "the picture is drawn");
    assert_eq!(picture.rect, box_before, "in the place kept for it");
    assert_eq!(element(&rt, &row).rect, before, "and nothing moved");
    let label = within(&rt, &row).into_iter().find(|e| e.key.as_deref() == Some("i0")).unwrap_or_else(|| panic!("no i0"));
    assert_eq!(label.text_color.map(|c| c.a), Some(0.0), "the label stays for a selection, unseen");

    let at = frame(&rt).rect;
    click(&mut rt, at);
    assert_eq!(rt.state.ui.layers.lightbox.as_ref().and_then(|l| l.oid()), Some("fx-img-2"));
    assert!(rt.state.m.read().media.holds(&Pic::FullMessage("fx-img-2".to_owned())), "its full size is asked for");
    let shown = element(&rt, "lightbox-img");
    assert_eq!([shown.rect[2], shown.rect[3]], [240.0, 160.0], "the inline one meanwhile, never enlarged");
    press(&mut rt, Key::Escape, Mods::default());
    settle(&mut rt);
    assert!(rt.state.ui.layers.lightbox.is_none() && rt.find("lightbox").is_none(), "Escape closes it");

    let at = frame(&rt).rect;
    click(&mut rt, at);
    assert!(rt.state.ui.layers.lightbox.is_some());
    let full = art::landscape("fx-img-2", 2400, 1600);
    arrives(&mut rt, Pic::FullMessage("fx-img-2".to_owned()), full);
    let shown = element(&rt, "lightbox-img");
    let [w, h] = [shown.rect[2], shown.rect[3]];
    assert!((w / h - 1.5).abs() < 0.01 && w <= 1100.0 * 0.92 + 0.5 && h <= 760.0 * 0.92 + 0.5, "the full size, fitted into the window: {w}x{h}");
    tap(&mut rt, "lightbox-img");
    settle(&mut rt);
    assert!(rt.state.ui.layers.lightbox.is_some(), "a press on the picture keeps it open");
    // It zooms in (twice the fit, past the window), as the GPUI app's click
    // does; a second press fits it again, uncovering the backdrop.
    assert_eq!(rt.state.ui.layers.lightbox.as_ref().map(|l| l.view.zoom), Some(2.0));
    tap(&mut rt, "lightbox-img");
    settle(&mut rt);
    assert_eq!(rt.state.ui.layers.lightbox.as_ref().map(|l| l.view.zoom), Some(1.0));
    rt.pointer_move(8.0, 8.0);
    rt.pointer_down(8.0, 8.0);
    rt.pointer_up(8.0, 8.0);
    settle(&mut rt);
    assert!(rt.state.ui.layers.lightbox.is_none(), "a press on the backdrop closes it");
}

#[test]
fn a_lone_emoji_takes_its_art_and_a_custom_emoji_reaction_its_picture() {
    let mut s = showcase();
    let party = "party;0-fx-document";
    if let Some(conv) = s.m.write().panes[0].conv.as_mut()
        && let teams_rune::History::Known(messages) = &mut conv.history
        && let Some(m) = messages.iter_mut().find(|m| m.id == MIRA_EMOJI)
    {
        m.reactions.push((party.to_owned(), 2, false));
    }
    let mut rt = shown(s);
    let row = format!("m-{MIRA_EMOJI}");
    reveal(&mut rt, &row);
    assert!(rt.find("emoji-art").is_none());
    arrives(&mut rt, Pic::Emoji("laugh".to_owned()), art::emoji(40));
    let slot = element(&rt, "emoji-art");
    assert_eq!([slot.rect[2], slot.rect[3]], [40.0, 40.0], "the GPUI app's 40 pt slot");
    let glyph = within(&rt, &row).into_iter().find(|e| e.key.as_deref() == Some("e")).unwrap_or_else(|| panic!("no e"));
    assert_eq!(glyph.text_color.map(|c| c.a), Some(0.0), "its character stays for a selection, unseen");

    assert!(!pictures_in(&within(&rt, &row)).iter().any(|e| e.label.as_deref() == Some("party")));
    // Until its art comes, its chip keeps an empty place, never its key.
    assert!(!texts(&within(&rt, &row)).iter().any(|t| t.contains("party") || t.contains(';')), "{:?}", texts(&within(&rt, &row)));
    arrives(&mut rt, Pic::CustomEmoji(party.to_owned()), art::emoji(30));
    let pictures = within(&rt, &row);
    let art = pictures_in(&pictures).into_iter().find(|e| e.label.as_deref() == Some("party")).unwrap_or_else(|| panic!("no party art"));
    assert_eq!([art.rect[2], art.rect[3]], [15.0, 15.0], "a reaction's 15 pt face");
}

/// A directory of its own under the temp dir, gone when dropped.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _cleanup = std::fs::remove_dir_all(&self.0);
    }
}

/// Every file under `dir` with its bytes and modification time.
fn snapshot(dir: &Path) -> Vec<(PathBuf, Vec<u8>, std::time::SystemTime)> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for entry in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else {
                let modified = entry.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
                out.push((path.clone(), std::fs::read(&path).unwrap_or_default(), modified));
            }
        }
    }
    out.sort();
    out
}

#[test]
fn the_gpui_apps_image_cache_is_read_and_never_written() {
    let dir = Scratch(std::env::temp_dir().join(format!("teams-rune-img-{}", std::process::id())));
    let img = dir.0.join("img");
    std::fs::create_dir_all(&img).unwrap_or_else(|e| panic!("{e}"));
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    std::fs::copy(fixtures.join("sidebar.json"), dir.0.join("sidebar.json")).unwrap_or_else(|e| panic!("{e}"));
    // As the GPUI app names them (`store::save_image`): Sloane's fresh,
    // Tobias's eight days old, past the week a picture stands.
    std::fs::write(img.join("avatar_fx_mira"), art::portrait("fx-mira", 64)).unwrap_or_else(|e| panic!("{e}"));
    let old = img.join("avatar_fx_tomas");
    std::fs::write(&old, art::portrait("fx-tomas", 64)).unwrap_or_else(|e| panic!("{e}"));
    let week_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(8 * 24 * 3600);
    std::fs::File::options().write(true).open(&old).and_then(|f| f.set_modified(week_ago)).unwrap_or_else(|e| panic!("{e}"));
    let before = snapshot(&dir.0);

    let mut rt = shown(signed_in(Teams::from_cache(Cache::disk(dir.0.clone()), None)));
    rt.state.m.read().media.wait_decoding();
    settle(&mut rt);
    for (row, name) in [(MIRA, "Sloane Avery"), (TOMAS, "Tobias Lindgren")] {
        let elements = within(&rt, &format!("c-{row}"));
        assert_eq!(pictures_in(&elements).first().and_then(|p| p.label.clone()).as_deref(), Some(name), "{name}'s cached picture");
    }
    let media = &rt.state.m.read().media;
    assert!(media.pending(&Pic::Avatar("fx-tomas".to_owned())), "the week-old one is fetched again, drawn meanwhile");
    assert!(!media.pending(&Pic::Avatar("fx-mira".to_owned())), "the fresh one isn't");
    assert_eq!(snapshot(&dir.0), before, "nothing in the cache changed, and nothing was added");
}
