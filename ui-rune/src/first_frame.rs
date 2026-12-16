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
        handle.update(move |_, tx| {
            if std::env::var_os("TEAMS_VERIFY_FRAME").is_some_and(|mode| mode == "surface") {
                verify_surface(tx, window, result);
            } else {
                verify_frame(tx, window, result, 12);
            }
        });
    }).try_run()?;
    if !passed.load(Ordering::Acquire) {
        return Err("Could not verify the native chat frame. Check the display and renderer logs.".into());
    }
    // A fast exit returns code 0 but never reaches the updater after try_run.
    eprintln!("Teams native frame verified after orderly exit");
    Ok(())
}

// Virtual Macs can submit a drawable without ever receiving Metal's scanout
// timestamp. Read the actual window surface back and reject blank frames.
fn verify_surface(tx: &mut Tx, window: WindowHandle, passed: Arc<AtomicBool>) {
    tx.capture_frame(move |s: &mut Teams, capture, tx| {
        let presents = window.surface_stats().totals.presents;
        let chat = s.m.read().open_id(Pane::Main) == Some(scenes::DESIGN_REVIEW);
        let native = window.is_ready() && window.display().is_some()
            && window.placement().is_some_and(|p| !p.minimized)
            && (!cfg!(target_os = "macos") || window.window_number().is_some());
        let drawn = match capture {
            Ok(frame) => {
                eprintln!("Native surface {}x{} at {}", frame.width, frame.height, frame.scale);
                frame.scale.is_finite() && frame.scale > 0.0 && has_content(&frame)
            }
            Err(error) => {
                eprintln!("Native surface readback failed: {error:?}");
                false
            }
        };
        eprintln!("Teams native surface {native}, presents {presents}, chat {chat}, content {drawn}");
        passed.store(native && presents > 0 && chat && drawn, Ordering::Release);
        tx.quit();
    });
}

fn has_content(frame: &rune::FramePixels) -> bool {
    // Look for contrasting adjacent pixels inside the chat, away from
    // the title bar and the window border. A plain background cannot pass.
    let (width, height) = (frame.width as usize, frame.height as usize);
    let bytes = width.checked_mul(height).and_then(|n| n.checked_mul(4));
    if width < 320 || height < 200 || bytes != Some(frame.rgba.len()) {
        return false;
    }
    frame.rgba.chunks_exact(width * 4).skip(height / 4).take(height / 2)
        .flat_map(|row| row.as_chunks::<8>().0.iter().skip(width / 8).take(width / 4))
        .filter(|p| p[3] > 200 && p[7] > 200 && (0..3).any(|i| p[i].abs_diff(p[i + 4]) > 48))
        .take(128).count() == 128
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_surface_needs_visible_content_inside_the_chat() {
        let mut frame = rune::FramePixels {
            width: 321, height: 200, scale: 1.0, rgba: vec![255; 321 * 200 * 4].into(),
        };
        assert!(!has_content(&frame));
        // A title bar over a blank chat and fully transparent text both fail.
        let stride = frame.width as usize * 4;
        for p in Arc::make_mut(&mut frame.rgba)[..30 * stride].as_chunks_mut::<8>().0 {
            p[..3].fill(0);
        }
        assert!(!has_content(&frame));
        for alpha in [0, 255] {
            for p in Arc::make_mut(&mut frame.rgba)[80 * stride..90 * stride].as_chunks_mut::<8>().0 {
                p[..4].copy_from_slice(&[0, 0, 0, alpha]);
            }
            assert_eq!(has_content(&frame), alpha == 255);
        }
    }
}
