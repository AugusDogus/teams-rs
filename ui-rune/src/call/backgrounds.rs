//! Setting the camera's background up, as the GPUI app's
//! `backgrounds.rs`: the first time a blur or a picture is picked, the
//! matting's weights (and on an NVIDIA card the TensorRT for RTX runtime)
//! have to be fetched, each under its own licence, so a dialog at the top
//! of the layers names them, their sizes and terms, and downloads them on
//! acceptance; the background asked for goes on once they are in. What is
//! missing, and how it is fetched, is the dialer's to say
//! ([`Dialer::matting_plan`](crate::call::link::Dialer::matting_plan)):
//! the live copy's asks teams-call; a window without one has nothing to
//! fetch, a background there being only a setting.
//!
//! The fetch runs on a thread of its own; the poll reads its progress and
//! its outcome. Closing the dialog asks the thread to stop, and a second
//! fetch isn't started over one still finishing its current read.

use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rune::{Cursor, El, TextStyle, Tx, col, el, icon, row, text};
use teams_model::call::Background;

use crate::icons;
use crate::layers::Layer;
use crate::look::{self, Look};
use crate::state::Teams;

const TITLE: TextStyle = TextStyle::new(15.0, 600.0);
const NOTE: TextStyle = TextStyle::new(12.5, 400.0).lh(18.0);
const PACK: TextStyle = TextStyle::new(13.0, 500.0);
const SMALL: TextStyle = TextStyle::new(12.0, 400.0);
const BUTTON: TextStyle = TextStyle::new(12.5, 400.0);

/// One pack the background still needs: what it is, its terms, its size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PackOffer {
    pub title: &'static str,
    pub licence: &'static str,
    pub licence_url: &'static str,
    pub bytes: u64,
}

/// Fetching the packs, on the fetch's thread: `progress` hears the bytes
/// done of them all and their total now and then, and answers whether to
/// go on. The error is a line for the dialog.
pub type Fetch = Arc<dyn Fn(&mut dyn FnMut(u64, u64) -> bool) -> Result<(), String> + Send + Sync>;

/// What the camera's background still needs, and how to get it.
#[derive(Clone)]
pub struct MattingPlan {
    pub packs: Vec<PackOffer>,
    pub fetch: Fetch,
    /// A fetch's thread is running (a cancelled one may still be
    /// finishing its current read): the dialer's, shared by every dialog.
    pub fetching: Arc<AtomicBool>,
}

impl MattingPlan {
    fn bytes(&self) -> u64 {
        self.packs.iter().map(|p| p.bytes).sum()
    }
}

/// Where the dialog stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SetupPhase {
    /// The packs named, waiting for the user's word.
    Offer,
    Downloading,
    Failed(String),
}

/// The dialog's state (`Layers::matting_setup`). Dropped (closed), it asks
/// a fetch still running to stop.
pub struct MattingSetup {
    pub plan: MattingPlan,
    /// The background to put on once the packs are in.
    pub pending: Background,
    pub phase: SetupPhase,
    /// Bytes done and the total, from the fetch's thread.
    progress: Arc<Mutex<(u64, u64)>>,
    cancel: Arc<AtomicBool>,
    /// The fetch's outcome, once its thread is done.
    outcome: Arc<Mutex<Option<Result<(), String>>>>,
}

impl fmt::Debug for MattingSetup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MattingSetup").field("packs", &self.plan.packs).field("pending", &self.pending).field("phase", &self.phase).field("progress", &self.progress()).finish()
    }
}

impl Drop for MattingSetup {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl MattingSetup {
    fn new(plan: MattingPlan, pending: Background) -> MattingSetup {
        MattingSetup { plan, pending, phase: SetupPhase::Offer, progress: Arc::default(), cancel: Arc::default(), outcome: Arc::default() }
    }

    /// Bytes done and the total.
    pub fn progress(&self) -> (u64, u64) {
        *self.progress.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The dialog as a scene draws it: in `phase`, `done` bytes in, no
    /// fetch running.
    pub fn show_for_scene(&mut self, phase: SetupPhase, done: u64) {
        *self.progress.lock().unwrap_or_else(|e| e.into_inner()) = (done, self.plan.bytes());
        self.phase = phase;
    }
}

/// Whole megabytes, rounded, as the dialog says sizes.
pub fn megabytes(bytes: u64) -> String {
    format!("{} MB", (bytes + (1 << 19)) >> 20)
}

impl Teams {
    /// What the camera's background still needs fetched, if anything.
    pub(crate) fn matting_plan(&self) -> Option<MattingPlan> {
        self.m.read().call.dialer.as_ref().and_then(|d| d.matting_plan())
    }

    /// The dialog for `plan`'s packs, to put `pending` on after.
    pub(crate) fn offer_matting_setup(&mut self, plan: MattingPlan, pending: Background) {
        self.m.write().call.ui.popover = None;
        self.ui.layers.matting_setup = Some(MattingSetup::new(plan, pending));
    }

    /// Accepted (or tried again): the packs fetched on a thread of their
    /// own, unless one is still stopping.
    pub fn start_matting_download(&mut self) {
        let Some(setup) = self.ui.layers.matting_setup.as_mut() else { return };
        if setup.plan.fetching.swap(true, Ordering::AcqRel) {
            setup.phase = SetupPhase::Failed("The previous download is still stopping. Try again in a moment.".into());
            return;
        }
        setup.phase = SetupPhase::Downloading;
        setup.cancel.store(false, Ordering::Relaxed);
        let total = setup.plan.bytes();
        *setup.progress.lock().unwrap_or_else(|e| e.into_inner()) = (0, total);
        let (progress, cancel, outcome) = (setup.progress.clone(), setup.cancel.clone(), setup.outcome.clone());
        let (fetch, fetching) = (setup.plan.fetch.clone(), setup.plan.fetching.clone());
        let spawned = std::thread::Builder::new().name("teams-matting-fetch".into()).spawn(move || {
            let result = fetch(&mut |done, total| {
                if let Ok(mut p) = progress.lock() {
                    *p = (done, total);
                }
                !cancel.load(Ordering::Relaxed)
            });
            if let Ok(mut o) = outcome.lock() {
                *o = Some(result);
            }
            fetching.store(false, Ordering::Release);
        });
        if let Err(e) = spawned {
            setup.plan.fetching.store(false, Ordering::Release);
            setup.phase = SetupPhase::Failed(format!("The download couldn't start ({e}). Nothing was fetched; try again."));
        }
    }

    /// The dialog's part of the poll: while it downloads, its progress
    /// read every tenth of a second, and its outcome once the thread is
    /// done (whether the view changed).
    pub fn matting_setup_poll(&mut self, tx: &mut Tx) -> bool {
        let Some(setup) = self.ui.layers.matting_setup.as_ref().filter(|s| s.phase == SetupPhase::Downloading) else { return false };
        let outcome = setup.outcome.lock().ok().and_then(|mut o| o.take());
        match outcome {
            Some(outcome) => self.matting_download_finished(outcome),
            None => tx.wake_after(Duration::from_millis(100)),
        }
        true
    }

    /// The fetch is done: in, the background asked for goes on; failed,
    /// the dialog says why (a cancelled one just closes).
    fn matting_download_finished(&mut self, outcome: Result<(), String>) {
        let Some(setup) = self.ui.layers.matting_setup.as_mut() else { return };
        match outcome {
            Ok(()) => {
                let pending = setup.pending.clone();
                self.close_layer(Layer::MattingSetup);
                self.set_camera_background(pending);
            }
            Err(_) if setup.cancel.load(Ordering::Relaxed) => self.close_layer(Layer::MattingSetup),
            Err(e) => {
                log::warn!("background: fetching the matting packs failed: {e}");
                setup.phase = SetupPhase::Failed(e);
            }
        }
    }
}

/// A button: the primary one on the action colour.
fn button(key: &str, label: String, primary: bool, t: &Look) -> El {
    let b = row().key(key).h(30.0).px(12.0).radius(7.0).items_center().cursor(Cursor::Pointer);
    match primary {
        true => b.fill(t.action).hover(look::faded(t.raised, 0.9)).child(text(label).font(BUTTON).color(t.on_action)),
        false => b.border(1.0, t.border_strong).hover(t.overlay).child(text(label).font(BUTTON).color(t.text)),
    }
}

/// A pack's row: its title over its licence and the link to it, its size.
fn pack_row(pack: &PackOffer, t: &Look) -> El {
    let url = pack.licence_url;
    // Underlined under the pointer.
    let link = col()
        .key(format!("licence-{url}"))
        .hover_group()
        .cursor(Cursor::Pointer)
        .child(text("Read the licence").font(SMALL).color(t.accent))
        .child(el().w_full().h(1.0).fill(t.accent).group_opacity(0.0, 1.0))
        .on_press_tx(move |_: &mut Teams, tx: &mut Tx| {
            if let Err(e) = tx.open_url(url) {
                log::warn!("a licence's link didn't open: {e}");
            }
        });
    let words = col()
        .gap(2.0)
        .grow(1.0)
        .min_w(0.0)
        .child(text(pack.title).font(PACK).color(t.text))
        .child(row().gap(6.0).items_center().child(text(pack.licence).font(SMALL).color(t.tertiary)).child(link));
    row().w_full().py(8.0).gap(12.0).items_start().child(words).child(text(megabytes(pack.bytes)).font(SMALL).color(t.secondary))
}

/// The dialog (the GPUI app's `render_matting_setup`): it stays open on a
/// press beside it, closing by its own buttons and Escape.
pub fn view(m: &MattingSetup) -> El {
    let t = Look::current();
    let mut list = col().key("matting-packs").mx(20.0).child(el().w_full().h(1.0).fill(t.border));
    for pack in &m.plan.packs {
        list = list.child(pack_row(pack, &t)).child(el().w_full().h(1.0).fill(t.border));
    }
    let close = |key: &str, label: &str| button(key, label.to_owned(), false, &t).on_press(|s: &mut Teams| s.close_layer(Layer::MattingSetup));
    let footer = match &m.phase {
        SetupPhase::Offer => row()
            .justify_end()
            .gap(8.0)
            .child(close("matting-cancel", "Not now"))
            .child(button("matting-accept", format!("Accept and download {}", megabytes(m.plan.bytes())), true, &t).on_press(|s: &mut Teams| s.start_matting_download())),
        SetupPhase::Downloading => {
            let (done, total) = m.progress();
            let share = if total > 0 { (done as f32 / total as f32).clamp(0.0, 1.0) } else { 0.0 };
            let bar = row()
                .key("matting-progress")
                .w_full()
                .h(6.0)
                .radius(3.0)
                .fill(t.overlay)
                .clip_rounded(3.0)
                .child(el().key("matting-progress-done").h_full().grow(share).radius(3.0).fill(t.accent))
                .child(el().h_full().grow(1.0 - share));
            col().gap(8.0).child(bar).child(
                row()
                    .items_center()
                    .justify_between()
                    .child(text(format!("{} of {}", megabytes(done), megabytes(total))).key("matting-progress-text").font(SMALL).color(t.secondary))
                    .child(close("matting-cancel", "Cancel")),
            )
        }
        SetupPhase::Failed(e) => col()
            .gap(8.0)
            .child(text(e.clone()).key("matting-error").font(NOTE).color(t.danger).wrap().w_full())
            .child(row().justify_end().gap(8.0).child(close("matting-cancel", "Close")).child(button("matting-retry", "Try again".to_owned(), true, &t).on_press(|s: &mut Teams| s.start_matting_download()))),
    };
    let head = row()
        .px(20.0)
        .pt(18.0)
        .pb(4.0)
        .items_center()
        .justify_between()
        .child(text("Camera backgrounds").font(TITLE).color(t.text))
        .child(
            col()
                .key("matting-close")
                .padding(4.0)
                .radius(6.0)
                .hover(t.overlay)
                .cursor(Cursor::Pointer)
                .child(icon(&icons::X, 14.0).color(t.secondary))
                .on_press(|s: &mut Teams| s.close_layer(Layer::MattingSetup)),
        );
    let note = "Blurring or replacing the room behind you runs a matting model on your GPU. Its weights aren't part of this app and come under their own terms; they're downloaded once and kept with your data.";
    let panel = crate::menu::dialog_glass(&t, col().role("dialog").w(480.0).max_w(480.0).radius(12.0))
        .border(1.0, t.border_strong)
        .child(head)
        .child(col().px(20.0).pb(12.0).child(text(note).font(NOTE).color(t.secondary).wrap().w_full()))
        .child(list)
        .child(col().px(20.0).pt(14.0).pb(18.0).child(footer));
    crate::menu::modal("matting-setup", panel, true)
}

/// A plan for tests and scenes: `packs` missing, fetched by `fetch`.
pub fn plan_of(packs: Vec<PackOffer>, fetch: Fetch) -> MattingPlan {
    MattingPlan { packs, fetch, fetching: Arc::default() }
}

/// The packs the GPUI app's WebGPU plan names, by their published titles
/// and sizes, for tests and scenes (the live copy reads teams-call's).
pub fn fixture_packs() -> Vec<PackOffer> {
    vec![PackOffer {
        title: "SAM2Matting weights, half precision",
        licence: "CC BY-NC-SA 4.0, for non-commercial use",
        licence_url: "https://github.com/FudanCVL/SAM2Matting#%EF%B8%8F-license",
        bytes: 114_860_937,
    }]
}
