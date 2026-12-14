//! Only the packaged live window owns an updater. Checking and staging
//! run off the UI thread. A successful normal quit permits a passive swap.
use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use std::thread;

use rune_update::config::UpdaterConfig;
use rune_update::engine::UpdateEngine;
use rune_update::feed::StaticJsonFeed;
use rune_update::machine::View;
use rune_update::model::BuildChannel;
use rune_update::service::UpdaterService;
use rune_update::store::FileUpdateStore;
use rune_update::transport::UreqTransport;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as native;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos as native;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as native;

const BUNDLE_ID: &str = "gg.augie.teams-rune";
const APP: &str = "teams";
// The feed identity is part of the signed target payload, independent of the executable name.
const FEED_APP: &str = "teams-rune";
const CHANNEL: &str = "beta";
const VERSION: &str = env!("CARGO_PKG_VERSION");
// The 0.1.0 updater requires the old executable and bundle names. Keep
// its feed intact until it can migrate those installations safely.
const MANIFEST: &str = "https://teams.rs/updates/teams-beta.json";

fn data_dir() -> Option<PathBuf> {
    let path = teams_core::store::data_root();
    path.is_absolute().then_some(path)
}

fn updates_dir() -> Option<PathBuf> {
    data_dir().map(|dir| dir.join("updates"))
}

fn config(dir: PathBuf) -> UpdaterConfig {
    let mut cfg = UpdaterConfig::new("Teams", VERSION)
        .with_channels(BuildChannel::Beta, CHANNEL)
        .with_updates_dir(dir);
    cfg.app_slug = APP.into();
    cfg.bundle_id = BUNDLE_ID.into();
    cfg.prewarm = false;
    cfg.install_on_quit = true;
    cfg.trust.ed25519_public_keys.push(*include_bytes!("beta.pub"));
    cfg.trust.enforce_monotonic_sequence = true;
    cfg
}

/// Handle Rune's version probe and supervisor before single-instance
/// routing, the live lock, logging, or a login window can intercept them.
pub fn early() -> bool {
    match std::env::args_os().nth(1).as_deref().and_then(|v| v.to_str()) {
        Some("--version") => println!("{APP} {VERSION} ({CHANNEL})"),
        Some("--apply-update") if teams_core::store::profile_config().is_none() => native::early(),
        Some("--apply-update") => eprintln!("Updates are disabled for isolated profiles."),
        _ => return false,
    }
    true
}

enum Event {
    Wake,
    Check,
    Quit { install: bool },
}

/// The window requests checks on the existing worker. Installation stays on quit.
pub(crate) struct Status {
    view: View,
    sender: mpsc::Sender<Event>,
}

impl Status {
    pub(crate) fn show(&self, pane: anomaly_rune_ui::AboutPane) -> anomaly_rune_ui::AboutPane {
        use anomaly_rune_ui::UpdateStatus;
        let sender = self.sender.clone();
        let check = move |s: &mut crate::Teams, tx: &mut rune::Tx| {
            if sender.send(Event::Check).is_err() {
                s.ui.settings.updater = None;
                s.ui.settings.toasts.push(anomaly_rune_ui::Toast::warning("The updater stopped").description("Restart Teams to check again."), tx);
            }
        };
        let status = match &self.view {
            View::Starting | View::Checking => UpdateStatus::Checking,
            View::Idle => return pane.update(UpdateStatus::UpToDate).update_detail("Automatic checks enabled").on_update(check),
            View::Disabled => UpdateStatus::Disabled { reason: "Unavailable for this installation".into() },
            View::UpToDate | View::Installed(_) => UpdateStatus::UpToDate,
            View::Downloading(_) | View::Installing(_) => UpdateStatus::Downloading,
            View::Ready(version) => return pane.update(UpdateStatus::Disabled { reason: format!("Version {version} is ready") })
                .update_action_label("Installs on quit"),
            View::DownloadRequired(version) => return pane.update(UpdateStatus::Disabled { reason: format!("Version {version} requires a manual download") })
                .update_action_label("Manual update"),
            View::Error(_) => UpdateStatus::Failed { reason: "Could not check for updates".into() },
        };
        pane.update(status).on_update(check)
    }
}

pub(crate) struct Updates {
    sender: mpsc::Sender<Event>,
    thread: thread::JoinHandle<()>,
}

impl Updates {
    pub(crate) fn start(app: rune::AppHandle<crate::Teams>) -> Option<Self> {
        if std::env::var_os("TEAMS_NO_UPDATE").is_some_and(|v| v == "1") || std::env::var_os("RUNE_DIRS_ROOT").is_some() {
            return None;
        }
        let dir = updates_dir()?;
        let exe = std::env::current_exe().ok()?;
        let (sender, receiver) = mpsc::channel();
        let wake = sender.clone();
        let requests = sender.clone();
        let thread = thread::Builder::new().name("teams-updates".into()).spawn(move || {
            let cfg = config(dir.clone());
            let store = Arc::new(FileUpdateStore::new(dir.join("state.json")));
            let feed = StaticJsonFeed::new(MANIFEST).with_expected_identity(FEED_APP, "desktop", CHANNEL);
            let engine = Arc::new(UpdateEngine::new(cfg.clone(), Arc::new(feed), Arc::new(UreqTransport::new()), store.clone()));
            let mut service = UpdaterService::start(
                &cfg,
                Box::new(move || native::platform(&exe, engine)),
                Some(store),
                None,
                None,
                Some(Arc::new(move || { let _already_stopped = wake.send(Event::Wake); })),
            );
            let initial = Status { view: service.snapshot().state.clone(), sender: requests.clone() };
            app.update(move |s, _| s.ui.settings.updater = Some(initial));
            while let Ok(event) = receiver.recv() {
                let check = matches!(event, Event::Check);
                if check {
                    // The About pane follows the snapshot, no per-request reply needed.
                    let ticket = service.check();
                    service.forget(ticket);
                }
                if service.poll() || check {
                    let status = Status { view: service.snapshot().state.clone(), sender: requests.clone() };
                    app.update(move |s, _| s.ui.settings.updater = Some(status));
                    match &service.snapshot().state {
                        View::Error(e) => log::warn!("update failed: {e}"),
                        View::Ready(version) => log::info!("update {version} ready for quit"),
                        View::Disabled => {
                            log::info!("updates unavailable for this installation");
                            return;
                        }
                        _ => {}
                    }
                }
                if let Event::Quit { install } = event {
                    if install && service.quitting() {
                        service.finish_quit();
                    }
                    return;
                }
            }
        }).map_err(|e| log::warn!("could not start updater: {e}")).ok()?;
        Some(Self { sender, thread })
    }

    pub(crate) fn finish(self, install: bool) {
        let _already_stopped = self.sender.send(Event::Quit { install });
        if self.thread.join().is_err() {
            log::warn!("updater stopped unexpectedly");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{element, fixtures, runtime, settle, tap};

    #[test]
    fn about_requests_a_check_but_never_installs_a_staged_update() {
        let (sender, requests) = mpsc::channel();
        let mut state = fixtures();
        state.ui.settings.updater = Some(Status { view: View::Idle, sender });
        state.open_settings_at(crate::SettingsPage::About);
        let mut rt = runtime(state);
        settle(&mut rt);
        tap(&mut rt, "update-action");
        assert!(matches!(requests.try_recv(), Ok(Event::Check)));
        rt.update(|s, _| {
            if let Some(status) = &mut s.ui.settings.updater {
                status.view = View::Ready("1.2.3".into());
            }
        });
        settle(&mut rt);
        assert_eq!(element(&rt, "status-disabled").text.as_deref(), Some("Version 1.2.3 is ready"));
        tap(&mut rt, "update-action");
        assert!(matches!(requests.try_recv(), Err(mpsc::TryRecvError::Empty)));
    }
}
