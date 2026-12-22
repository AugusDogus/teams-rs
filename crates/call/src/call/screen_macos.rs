//! ScreenCaptureKit capture through the native source picker.

use std::io::Read;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

use anyhow::{bail, Context, Result};

pub struct ScreenFrame {
    pub width: usize,
    pub height: usize,
    pub rgb: Vec<u8>,
}

fn read_frame(input: &mut impl Read) -> Result<ScreenFrame> {
    let mut width = [0; 4];
    let mut height = [0; 4];
    input.read_exact(&mut width)?;
    input.read_exact(&mut height)?;
    let width = u32::from_le_bytes(width) as usize;
    let height = u32::from_le_bytes(height) as usize;
    if width == 0 || height == 0 || width > 1920 || height > 1080 {
        bail!("screen capture returned invalid dimensions {width}x{height}");
    }
    let mut bgra = vec![0; width * height * 4];
    input.read_exact(&mut bgra)?;
    let mut rgb = Vec::with_capacity(width * height * 3);
    for pixel in bgra.chunks_exact(4) {
        rgb.extend_from_slice(&[pixel[2], pixel[1], pixel[0]]);
    }
    Ok(ScreenFrame { width, height, rgb })
}

pub fn run_capture(frames: mpsc::SyncSender<ScreenFrame>, stop: Arc<AtomicBool>, on_ready: impl FnOnce() + Send) -> Result<()> {
    let mut child = crate::macos::helper()
        .arg("screen")
        // Keep the write end in Child so process exit closes it even if the
        // capture thread cannot run cleanup (for example, an idle picker).
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .context("could not open the macOS screen picker; rebuild the app bundle")?;
    let Some(mut output) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        bail!("screen capture helper did not provide a frame pipe");
    };
    // A separate reader allows cancellation even while the picker is open or
    // the selected source has stopped producing frames. Killing then reaping
    // the helper closes the pipe before the scoped reader is joined.
    let mut on_ready = Some(on_ready);
    std::thread::scope(|scope| {
        let reader = scope.spawn(|| -> Result<()> {
            while !stop.load(Ordering::Relaxed) {
                let frame = read_frame(&mut output)?;
                if let Some(ready) = on_ready.take() {
                    ready();
                }
                match frames.try_send(frame) {
                    Ok(()) | Err(mpsc::TrySendError::Full(_)) => {}
                    Err(mpsc::TrySendError::Disconnected(_)) => return Ok(()),
                }
            }
            Ok(())
        });
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Ok(status),
                Err(error) => break Err(error),
                Ok(None) => {}
            }
            if stop.load(Ordering::Relaxed) || reader.is_finished() {
                break child.kill().and_then(|()| child.wait());
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        // Ensure a wait error cannot leave a live child and a blocked reader.
        if status.is_err() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let result = reader.join().map_err(|_| anyhow::anyhow!("screen frame reader panicked"))?;
        if stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        let status = status.context("waiting for the screen capture helper")?;
        if status.success() {
            return Ok(()); // Picker cancelled, or sharing ended normally.
        }
        result.context("reading frames from the screen capture helper")?;
        bail!("screen capture helper exited with {status}; try sharing again")
    })
}

#[cfg(test)]
mod tests {
    use super::read_frame;

    #[test]
    fn reads_bgra_frames_as_rgb_without_consuming_the_next_frame() {
        let bytes = [2, 0, 0, 0, 1, 0, 0, 0, 30, 20, 10, 255, 60, 50, 40, 0, 99];
        let mut input = bytes.as_slice();
        let frame = read_frame(&mut input).unwrap();
        assert_eq!((frame.width, frame.height), (2, 1));
        assert_eq!(frame.rgb, [10, 20, 30, 40, 50, 60]);
        assert_eq!(input, [99]);
    }

    #[test]
    fn rejects_invalid_dimensions_and_truncated_frames() {
        for (width, height) in [(0u32, 1u32), (1921, 1), (1, 1081), (u32::MAX, u32::MAX)] {
            let bytes = [width.to_le_bytes(), height.to_le_bytes()].concat();
            assert!(read_frame(&mut bytes.as_slice()).is_err());
        }
        assert!(read_frame(&mut [1, 0, 0, 0, 1, 0, 0, 0, 42].as_slice()).is_err());
    }
}
