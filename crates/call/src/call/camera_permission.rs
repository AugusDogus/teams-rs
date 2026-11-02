//! Cancellable macOS camera authorization, before opening a capture device.

use std::sync::mpsc;
use std::time::{Duration, Instant};

use anyhow::{bail, Result};

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Permission {
    Granted,
    Cancelled,
}

pub(super) fn request(cancelled: impl Fn() -> bool) -> Result<Permission> {
    if cancelled() {
        return Ok(Permission::Cancelled);
    }
    let (tx, rx) = mpsc::sync_channel(1);
    nokhwa::nokhwa_initialize(move |allowed| { let _ = tx.try_send(allowed); });
    wait(&rx, cancelled, Duration::from_secs(120))
}

fn wait(rx: &mpsc::Receiver<bool>, cancelled: impl Fn() -> bool, timeout: Duration) -> Result<Permission> {
    let deadline = Instant::now() + timeout;
    loop {
        if cancelled() {
            return Ok(Permission::Cancelled);
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            bail!("camera permission was not answered; try enabling the camera again");
        }
        match rx.recv_timeout(remaining.min(Duration::from_millis(50))) {
            Ok(allowed) => {
                // Cancellation also wins if the response arrives during the wait.
                if cancelled() {
                    return Ok(Permission::Cancelled);
                }
                if !allowed {
                    bail!("camera access is denied; enable Microsoft Teams in System Settings > Privacy & Security > Camera");
                }
                return Ok(Permission::Granted);
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                bail!("camera permission callback ended without a response; try enabling the camera again");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    #[test]
    fn pending_permission_can_be_cancelled() {
        let (_permission_tx, permission_rx) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let (done_tx, done_rx) = mpsc::sync_channel(1);
        let stop = Arc::new(AtomicBool::new(false));
        let worker_stop = stop.clone();
        let worker = std::thread::spawn(move || {
            let result = wait(&permission_rx, || {
                let cancelled = worker_stop.load(Ordering::Relaxed);
                let _ = ready_tx.try_send(());
                cancelled
            }, Duration::from_secs(2));
            done_tx.send(result).unwrap();
        });
        ready_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        stop.store(true, Ordering::Relaxed);
        let result = done_rx.recv_timeout(Duration::from_millis(500));
        // Join even on failure so no test worker is left behind.
        worker.join().unwrap();
        assert_eq!(result.expect("cancellation must not wait for the permission timeout").unwrap(), Permission::Cancelled);
    }

    #[test]
    fn cancellation_wins_over_an_already_granted_permission() {
        let (tx, rx) = mpsc::channel();
        tx.send(true).unwrap();
        assert_eq!(wait(&rx, || true, Duration::from_secs(1)).unwrap(), Permission::Cancelled);
    }

    #[test]
    fn distinguishes_permission_results() {
        let (tx, rx) = mpsc::channel();
        tx.send(true).unwrap();
        assert_eq!(wait(&rx, || false, Duration::from_secs(1)).unwrap(), Permission::Granted);
        tx.send(false).unwrap();
        assert!(wait(&rx, || false, Duration::from_secs(1)).unwrap_err().to_string().contains("denied"));
        assert!(wait(&rx, || false, Duration::ZERO).is_err());
        drop(tx);
        assert!(wait(&rx, || false, Duration::from_secs(1)).is_err());
    }
}
