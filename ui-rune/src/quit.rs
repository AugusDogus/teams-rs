//! Quitting with nothing of the app's video on the GPU, as the GPUI app
//! quits cleanly (its main stops the call and the matting before exit,
//! main `src/main.rs` 163-164, and 8b07939 retires video frames).
//!
//! rune draws a `NativeSurface` through its renderer's video pipeline,
//! whose completion thread is detached and polls the device after every
//! frame that drew video until the queue is empty (rune 07c369b
//! `native_surface/pipeline.rs` 101-117); the process ending while it
//! polls has crashed inside the NVIDIA driver. So as the app starts to
//! quit (`App::on_quit`, `app.rs` 395-409, which runs before any window
//! closes), [`on_quit`] stops every pump and player feeding a surface,
//! joins the pumps' threads and lets the state's surfaces go, keeping a
//! handle on each; once the event loop is over, [`settle`] waits until
//! every frame the renderer submitted for them has been reported done
//! (`NativeSurface::counts`), by which time that thread has gone back to
//! waiting on its channel, which the renderer's going has closed.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use rune::{NativeSurface, Tx};

use crate::state::Teams;

/// The surfaces let go at quit, for [`settle`].
static LET_GO: Mutex<Vec<NativeSurface>> = Mutex::new(Vec::new());
/// A video surface was made in this process: one gone before the quit
/// (a call ended as its window closed) may have had a frame drawn last.
static MADE: AtomicBool = AtomicBool::new(false);

/// A video surface is made (a pump's, a player's).
pub fn note_video() {
    MADE.store(true, Ordering::Relaxed);
}

/// The longest [`settle`] waits for the GPU.
pub const WAIT: Duration = Duration::from_secs(1);
/// After the last frame is reported done: the completion thread's last
/// poll returning.
const GRACE: Duration = Duration::from_millis(30);

fn let_go() -> MutexGuard<'static, Vec<NativeSurface>> {
    LET_GO.lock().unwrap_or_else(PoisonError::into_inner)
}

/// rune's `App::on_quit`, in every window still open: its video stopped
/// and let go, the surfaces kept for [`settle`]; the Wayland file drop's
/// device let go while winit's display is open.
pub fn on_quit(s: &mut Teams, _: &mut Tx) {
    // Queue changes since the last poll before run_online drains the writer.
    s.recover_unsent_messages();
    s.persist_drafts();
    let surfaces = s.let_go_of_video();
    if !surfaces.is_empty() {
        log::info!("quitting: {} video surfaces let go", surfaces.len());
    }
    let_go().extend(surfaces);
    #[cfg(target_os = "linux")]
    crate::file_drop::wayland::stop();
}

/// Whether every frame submitted for the surfaces with these
/// `(submitted, completed)` counts is done.
pub fn settled(counts: &[(u64, u64)]) -> bool {
    counts.iter().all(|(submitted, completed)| completed >= submitted)
}

/// After the event loop: wait, `WAIT` at most, for the surfaces let go at
/// quit to have every frame done on the GPU. Whether they had.
pub fn settle() -> bool {
    let surfaces = std::mem::take(&mut *let_go());
    let drew = surfaces.iter().any(|s| s.counts().0 > 0);
    let done = settle_with(|| surfaces.iter().map(NativeSurface::counts).collect(), WAIT);
    if !done {
        log::warn!("quitting: the GPU hadn't finished the video's last frames within {} ms; ending anyway", WAIT.as_millis());
    } else if drew || MADE.load(Ordering::Relaxed) {
        std::thread::sleep(GRACE);
        log::info!("quitting: the video's frames are done on the GPU");
    }
    done
}

/// Wait until `counts` are [`settled`], `wait` at most. Whether they were.
pub fn settle_with(counts: impl Fn() -> Vec<(u64, u64)>, wait: Duration) -> bool {
    let until = Instant::now() + wait;
    loop {
        if settled(&counts()) {
            return true;
        }
        if Instant::now() >= until {
            return false;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

impl Teams {
    /// Every video surface this window's state holds: the call's tiles,
    /// the pre-join screen's, the camera menu's and Settings' previews,
    /// the video playing.
    pub fn video_surfaces(&self) -> Vec<NativeSurface> {
        let m = self.m.read();
        let mut out: Vec<NativeSurface> = m.call.ui.video.slots.values().map(|v| v.surface.clone()).collect();
        let feeds = [m.call.call.as_ref().and_then(|c| c.video.as_ref()), m.call.prejoin.as_ref().and_then(|p| p.video.as_ref()), camera_menu_feed(&m.call.ui.popover)];
        for feed in feeds.into_iter().flatten() {
            out.extend(feed.snapshot().slots.into_values().map(|v| v.surface));
        }
        if let Some(camera) = &self.ui.settings.camera {
            out.extend(camera.feed().snapshot().slots.into_values().map(|v| v.surface));
        }
        if let Some(player) = &self.ui.layers.video_player {
            out.push(player.surface.clone());
        }
        out
    }

    /// Stop every pump and player feeding this window's video surfaces
    /// (the pumps' threads joined) and let go of the surfaces; those they
    /// fed. The call itself stays up, left as the window closes.
    pub fn let_go_of_video(&mut self) -> Vec<NativeSurface> {
        let surfaces = self.video_surfaces();
        let feeds = {
            let mut m = self.m.write_here();
            let call = &mut m.call;
            let feeds = [
                call.call.as_mut().and_then(|c| c.video.take()),
                call.prejoin.as_mut().and_then(|p| p.video.take()),
                match &mut call.ui.popover {
                    Some(crate::call::controls::CallPopover::Camera(Some(crate::call::controls::VideoPanel::Private(private)))) => private.take().map(|(_, feed)| feed),
                    _ => None,
                },
            ];
            call.ui.video = Default::default();
            feeds
        };
        for feed in feeds.into_iter().flatten() {
            feed.stop();
        }
        if let Some(camera) = self.ui.settings.camera.take() {
            camera.into_feed().stop();
        }
        // teams-call's player stops its thread as it goes.
        self.ui.layers.video_player = None;
        surfaces
    }
}

/// The camera menu's private preview's pump, while it shows.
fn camera_menu_feed(popover: &Option<crate::call::controls::CallPopover>) -> Option<&crate::call::video::Feed> {
    match popover {
        Some(crate::call::controls::CallPopover::Camera(Some(crate::call::controls::VideoPanel::Private(Some((_, feed)))))) => Some(feed),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_gpu_has_settled_once_every_submitted_frame_is_done() {
        assert!(settled(&[]));
        assert!(settled(&[(0, 0), (3, 3)]));
        assert!(!settled(&[(3, 3), (4, 3)]), "one frame still on the GPU");
    }

    #[test]
    fn the_wait_ends_when_the_frames_are_done_or_its_time_is_up() {
        let calls = std::cell::Cell::new(0u64);
        let done = settle_with(
            || {
                calls.set(calls.get() + 1);
                vec![(5, calls.get().min(5))]
            },
            Duration::from_secs(5),
        );
        assert!(done && calls.get() == 5, "waited until the fifth frame was done");
        let started = Instant::now();
        assert!(!settle_with(|| vec![(1, 0)], Duration::from_millis(20)), "a frame never done");
        assert!(started.elapsed() < Duration::from_millis(500), "the wait is bounded");
    }
}
