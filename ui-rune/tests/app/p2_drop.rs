//! Files dragged onto the window on Wayland: the app's own data device's
//! steps (which rune's drop targets never hear there) light the chat
//! under them and stage where they land, as the GPUI app's do.

use std::path::PathBuf;

use rune::Runtime;
use teams_rune::file_drop::Step;
use teams_rune::testing::{self, art, element, settle, thread};
use teams_rune::{Pane, Teams};

fn shown(state: Teams) -> Runtime<Teams> {
    let mut rt = testing::runtime(state);
    settle(&mut rt);
    rt
}

fn file(name: &str, bytes: &[u8]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("teams-rune-p2-drop-{}", std::process::id()));
    let made = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(dir.join(name), bytes));
    assert!(made.is_ok(), "{made:?}");
    dir.join(name)
}

/// A step of a drag the app's own data device heard, as the window hears it.
fn step(rt: &mut Runtime<Teams>, step: Step) {
    rt.update(move |s, _| {
        s.file_drag(step);
    });
    rt.frame(1.0 / 60.0);
    settle(rt);
}

/// The middle of the element keyed `key`.
fn middle(rt: &Runtime<Teams>, key: &str) -> (f32, f32) {
    let r = element(rt, key).rect;
    (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0)
}

/// The panes whose drop zone shows.
fn lit(rt: &Runtime<Teams>) -> Vec<Pane> {
    Pane::ALL.into_iter().filter(|p| rt.state.composer(*p).drop_over > 0).collect()
}

#[test]
fn a_wayland_drag_lights_the_chat_under_it_and_stages_where_it_lands() {
    let mut s = thread();
    s.svc.offline_mode = teams_core::api::Mode::Live;
    let mut rt = shown(s);
    let picture = file("shot.png", &art::landscape("fx-drop", 40, 20));
    let notes = file("notes.txt", b"some notes");
    // Over the thread's transcript: the thread's zone, as the GPUI app's
    // `pane_under` finds it.
    let over_thread = middle(&rt, "pane-thread");
    step(&mut rt, Step::Entered { files: vec![picture.clone(), notes.clone()], at: over_thread });
    assert_eq!(lit(&rt), vec![Pane::Thread]);
    assert!(rt.find("pane-thread/drop-zone").is_some(), "its zone drawn");
    // Onto the channel beside it: the light moves.
    let over_main = middle(&rt, "pane-main");
    step(&mut rt, Step::Moved { at: over_main });
    assert_eq!(lit(&rt), vec![Pane::Main]);
    // Over the sidebar, off every pane: the window's own chat.
    let over_sidebar = middle(&rt, "sidebar-slot");
    step(&mut rt, Step::Moved { at: over_sidebar });
    assert_eq!(lit(&rt), vec![Pane::Main]);
    // Back over the thread and let go: staged there, every zone out.
    step(&mut rt, Step::Moved { at: over_thread });
    step(&mut rt, Step::Dropped { at: over_thread });
    assert!(lit(&rt).is_empty(), "out once dropped");
    let c = rt.state.composer(Pane::Thread);
    assert_eq!((c.staged.images.len(), c.staged.files.len()), (1, 1), "both files on the thread's box");
    assert_eq!(rt.state.composer(Pane::Main).staged.files.len(), 0);
    // A drag that leaves puts its light out and stages nothing.
    step(&mut rt, Step::Entered { files: vec![notes], at: over_main });
    assert_eq!(lit(&rt), vec![Pane::Main]);
    step(&mut rt, Step::Left);
    assert!(lit(&rt).is_empty());
    assert_eq!(rt.state.composer(Pane::Main).staged.files.len(), 0);
}

#[test]
fn a_closed_threads_last_place_takes_no_drop() {
    let mut s = thread();
    s.svc.offline_mode = teams_core::api::Mode::Live;
    let mut rt = shown(s);
    let over_thread = middle(&rt, "pane-thread");
    rt.update(|s, _| s.close_thread());
    settle(&mut rt);
    assert!(rt.find("pane-thread").is_none(), "the thread is closed");
    let notes = file("closed.txt", b"notes");
    step(&mut rt, Step::Entered { files: vec![notes], at: over_thread });
    step(&mut rt, Step::Dropped { at: over_thread });
    assert_eq!(rt.state.composer(Pane::Main).staged.files.len(), 1, "the channel's, where the thread was");
    assert_eq!(rt.state.composer(Pane::Thread).staged.files.len(), 0);
}
