//! Exercise the packaged native renderer with synthetic content. A headless
//! snapshot also completes after_presented, so explicitly reject that host.
use std::sync::{Arc, atomic::{AtomicBool, Ordering}};

use rune::{App, PresentedOutcome, Tx, WindowHandle};

use crate::{Pane, Teams, scenes};

pub(crate) fn run(app: App<Teams>) -> Result<(), String> {
    let args = rune::tooling::Args::parse();
    if args.headless() || args.scene.as_deref() != Some("chat") {
        return Err("The native frame check requires --scene chat without snapshot or script options.".into());
    }
    let passed = Arc::new(AtomicBool::new(false));
    let result = passed.clone();
    let handle = app.handle();
    app.on_ready(move |window| {
        let window = window.clone();
        let result = result.clone();
        handle.update(move |_, tx| verify_frame(tx, window, result, 12));
    }).try_run()?;
    if !passed.load(Ordering::Acquire) {
        return Err("No native frame of the offline chat was presented. Check the display and renderer logs.".into());
    }
    // A fast exit returns code 0 but never reaches the updater after try_run.
    eprintln!("Teams native frame verified after orderly exit");
    Ok(())
}

fn verify_frame(tx: &mut Tx, window: WindowHandle, passed: Arc<AtomicBool>, retries: u8) {
    tx.after_presented(move |s: &mut Teams, outcome, tx| {
        let presents = window.surface_stats().totals.presents;
        let scale = window.scale();
        let chat = s.m.read().open_id(Pane::Main) == Some(scenes::DESIGN_REVIEW);
        eprintln!("Teams native frame {outcome:?}, presents {presents}, scale {scale:?}, chat {chat}");
        // Metal can skip the drawable submitted before AppKit shows the window.
        // Re-arm on the next real draw. A submission alone never counts as display.
        if matches!(outcome, PresentedOutcome::Discarded) && retries > 0 && !window.is_closed() {
            verify_frame(tx, window, passed, retries - 1);
            return;
        }
        let ok = matches!(outcome, PresentedOutcome::Presented(_)) && chat && presents > 0
            && scale.is_some_and(|v| v.is_finite() && v > 0.0);
        passed.store(ok, Ordering::Release);
        tx.quit();
    });
}
