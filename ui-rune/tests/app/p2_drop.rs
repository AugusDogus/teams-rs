//! Route native file drags through Rune’s window and pane drop targets.

use std::path::PathBuf;

use rune::Runtime;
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
fn a_file_drag_lights_the_chat_under_it_and_stages_where_it_lands() {
    let mut s = thread();
    s.svc.offline_mode = teams_core::api::Mode::Live;
    let mut rt = shown(s);
    let picture = file("shot.png", &art::landscape("fx-drop", 40, 20));
    let notes = file("notes.txt", b"some notes");
    let over_thread = middle(&rt, "pane-thread");
    rt.drag_files(vec![picture.clone(), notes.clone()], Some(over_thread));
    settle(&mut rt);
    assert_eq!(lit(&rt), vec![Pane::Thread]);
    assert!(rt.find("pane-thread/drop-zone").is_some(), "its zone drawn");
    // Onto the channel beside it: the light moves.
    let over_main = middle(&rt, "pane-main");
    rt.drag_files_to(Some(over_main));
    settle(&mut rt);
    assert_eq!(lit(&rt), vec![Pane::Main]);
    // Over the sidebar, off every pane: the window's own chat.
    let over_sidebar = middle(&rt, "sidebar-slot");
    rt.drag_files_to(Some(over_sidebar));
    settle(&mut rt);
    assert_eq!(lit(&rt), vec![Pane::Main]);
    // Back over the thread and let go: staged there, every zone out.
    rt.drag_files_to(Some(over_thread));
    settle(&mut rt);
    rt.drop_files(vec![picture, notes.clone()], Some(over_thread));
    settle(&mut rt);
    assert!(lit(&rt).is_empty(), "out once dropped");
    let c = rt.state.composer(Pane::Thread);
    assert_eq!((c.staged.images.len(), c.staged.files.len()), (1, 1), "both files on the thread's box");
    assert_eq!(rt.state.composer(Pane::Main).staged.files.len(), 0);
    // A drag that leaves puts its light out and stages nothing.
    rt.drag_files(vec![notes], Some(over_main));
    settle(&mut rt);
    assert_eq!(lit(&rt), vec![Pane::Main]);
    rt.drag_files_leave();
    settle(&mut rt);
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
    rt.drag_files(vec![notes.clone()], Some(over_thread));
    settle(&mut rt);
    rt.drop_files(vec![notes], Some(over_thread));
    settle(&mut rt);
    assert_eq!(rt.state.composer(Pane::Main).staged.files.len(), 1, "the channel's, where the thread was");
    assert_eq!(rt.state.composer(Pane::Thread).staged.files.len(), 0);
}
