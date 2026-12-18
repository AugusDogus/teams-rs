//! Only the packaged live window owns an updater. Checking and staging
//! run off the UI thread. Normal quit installs silently. Only an explicit
//! restart asks Rune's supervisor to launch the replacement.
use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use std::thread;

use rune_update::config::UpdaterConfig;
use rune_update::engine::UpdateEngine;
use rune_update::feed::StaticJsonFeed;
use rune_update::machine::View;
use rune_update::model::BuildChannel;
use rune_update::service::{Answer, QuitDecision, UpdaterService};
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
    Restart,
    Quit { install: bool },
}

/// The window requests checks and restarts on the existing worker.
pub(crate) struct Status {
    view: View,
    sender: mpsc::Sender<Event>,
}

impl Status {
    pub(crate) fn show(&self, pane: anomaly_rune_ui::AboutPane, s: &crate::Teams) -> anomaly_rune_ui::AboutPane {
        use anomaly_rune_ui::UpdateStatus;
        let sender = self.sender.clone();
        let check = move |s: &mut crate::Teams, tx: &mut rune::Tx| {
            if sender.send(Event::Check).is_err() {
                stopped(s, tx);
            }
        };
        let status = match &self.view {
            View::Starting | View::Checking => UpdateStatus::Checking,
            View::Idle => return pane.update(UpdateStatus::UpToDate).update_detail("Automatic checks enabled").on_update(check),
            View::Disabled => UpdateStatus::Disabled { reason: "Unavailable for this installation".into() },
            View::UpToDate | View::Installed(_) => UpdateStatus::UpToDate,
            View::Downloading(_) => UpdateStatus::Downloading,
            View::Installing(version) => return pane.update(UpdateStatus::Disabled { reason: format!("Installing version {version}") })
                .update_action_label("Restarting…"),
            View::Ready(version) => {
                if let Some(reason) = restart_hold(s) {
                    return pane.update(UpdateStatus::Disabled { reason: reason.into() }).update_action_label(RESTART);
                }
                return pane.update(UpdateStatus::Available { version: version.clone() })
                    .update_action_label(RESTART).on_update(restart);
            }
            View::DownloadRequired(version) => return pane.update(UpdateStatus::Disabled { reason: format!("Version {version} requires a manual download") })
                .update_action_label("Manual update"),
            View::Error(_) => UpdateStatus::Failed { reason: "Could not check for updates".into() },
        };
        pane.update(status).on_update(check)
    }
}

const RESTART: &str = "Restart to update";

fn stopped(s: &mut crate::Teams, tx: &mut rune::Tx) {
    s.ui.settings.updater = None;
    s.ui.settings.toasts.push(anomaly_rune_ui::Toast::warning("The updater stopped").description("Restart Teams to check again."), tx);
}

fn restart_hold(s: &crate::Teams) -> Option<&'static str> {
    if s.m.read().call.call.is_some() {
        return Some("Leave the call to restart Teams.");
    }
    if s.m.read().call.prejoin.is_some() {
        return Some("Close the call preview to restart Teams.");
    }
    if s.ui.settings.submitting_app() {
        return Some("Wait for the app submission to finish.");
    }
    for composer in &s.ui.composer {
        if composer.sending.is_some() {
            return Some("Wait for your message to finish sending.");
        }
        if composer.failed.is_some() {
            return Some("Retry or dismiss the failed send before restarting.");
        }
        if matches!(composer.context, crate::composer::Context::Edit(_)) {
            return Some("Finish editing your message before restarting.");
        }
    }
    if s.ui.composer.iter().any(|c| !c.staged.is_empty())
        || s.m.read().compose.stashed.values().any(|draft| !draft.staged.is_empty())
    {
        return Some("Send or stash your draft attachments before restarting.");
    }
    None
}

pub(crate) fn sidebar(s: &crate::Teams, t: &crate::look::Look, side: f32) -> Option<rune::El> {
    let View::Ready(version) = &s.ui.settings.updater.as_ref()?.view else { return None };
    let button = rune_kit::IconButton::new(&crate::icons::CIRCLE_ARROW_UP)
        .variant(rune_kit::IconButtonVariant::Ghost)
        .side(side)
        .label(RESTART);
    let button = match restart_hold(s) {
        Some(reason) => button.help(reason).aria_disabled(true),
        None => button.help(format!("Restart and install {version}")).on_press(restart),
    };
    Some(button.build(&t.kit).key("sidebar-update").shrink_by(0.0).help_above()
        .on_focus_change(|s: &mut crate::Teams, focused, _| s.ui.settings.restart_focused = focused))
}

fn restart(s: &mut crate::Teams, tx: &mut rune::Tx) {
    if restart_hold(s).is_some() {
        return;
    }
    let Some(status) = &mut s.ui.settings.updater else { return };
    let View::Ready(version) = &status.view else { return };
    if status.sender.send(Event::Restart).is_ok() {
        status.view = View::Installing(version.clone());
    } else {
        stopped(s, tx);
    }
}

/// A refresh can finish after the click. Recheck both windows at Rune's
/// quit-consent boundary and require a new press if work has started.
pub(crate) fn consent(s: &mut crate::Teams, reason: rune::QuitReason, tx: &mut rune::Tx) -> rune::QuitResponse {
    if reason == rune::QuitReason::Update && restart_hold(s).is_some() {
        tx.cancel_quit();
        return rune::QuitResponse::Defer;
    }
    rune::QuitResponse::Allow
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
            let host = app.clone();
            let mut service = UpdaterService::start(
                &cfg,
                Box::new(move || native::platform(&exe, engine)),
                Some(store),
                None,
                Some(Arc::new(move |_, reply| {
                    host.request_quit_then(rune::QuitReason::Update, move |allow| {
                        reply(if allow { QuitDecision::Approved } else { QuitDecision::Cancelled });
                    });
                })),
                Some(Arc::new(move || { let _already_stopped = wake.send(Event::Wake); })),
            );
            let initial = Status { view: service.snapshot().state.clone(), sender: requests.clone() };
            app.update(move |s, _| s.ui.settings.updater = Some(initial));
            let mut installing = None;
            while let Ok(event) = receiver.recv() {
                let changed = service.poll();
                match event {
                    Event::Quit { install } => {
                        if install && service.quitting() {
                            service.finish_quit();
                        }
                        return;
                    }
                    Event::Check => {
                        let ticket = service.check();
                        service.forget(ticket);
                    }
                    Event::Restart if matches!(service.snapshot().state, View::Ready(_)) => {
                        installing = Some(service.install());
                    }
                    Event::Restart | Event::Wake => {}
                }
                // Only the verified supervisor may launch the new executable.
                // Quit once it has taken over, never race it with a passive swap.
                if service.handoff_quit() {
                    app.quit();
                    return;
                }
                if let Some(answer) = installing.and_then(|ticket| service.take_answer(ticket)) {
                    installing = None;
                    app.cancel_quit();
                    if let Answer::Installed(Err(error)) = answer {
                        log::warn!("update restart failed: {error}");
                        app.update(|s, _| {
                            if restart_hold(s).is_none() {
                                s.notify("Teams couldn't restart. Try again from Settings > About.");
                            }
                        });
                    }
                }
                if changed || !matches!(event, Event::Wake) {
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

pub(crate) fn ready_scene(s: &mut crate::Teams) {
    let (sender, _) = mpsc::channel();
    s.ui.settings.updater = Some(Status { view: View::Ready("1.2.3".into()), sender });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{element, fixtures, runtime, settle, tap};

    #[test]
    fn about_checks_then_offers_restart_only_after_staging() {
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
        assert_eq!(element(&rt, "status-ready").text.as_deref(), Some("Version 1.2.3 is ready to install"));
        tap(&mut rt, "update-action");
        assert!(matches!(requests.try_recv(), Ok(Event::Restart)));
    }

    #[test]
    fn restart_fits_the_account_bar_without_moving_navigation_or_either_list() {
        for width in [1100.0, 432.0] {
            let mut state = fixtures();
            state.m.write().prefs.teams_in_sidebar = Some(false);
            let mut rt = crate::testing::runtime_sized(state, (width, 640.0));
            settle(&mut rt);
            if width == 432.0 {
                tap(&mut rt, "sidebar-toggle");
                settle(&mut rt);
            }
            let keys = ["account-bar", "open-activity", "act-calendar", "act-recordings", "open-settings", "team-spaces", "sidebar"];
            let before = keys.map(|key| element(&rt, key).rect);
            rt.update(|s, _| ready_scene(s));
            settle(&mut rt);
            assert_eq!(keys.map(|key| element(&rt, key).rect), before);
            let update = element(&rt, "sidebar-update");
            assert_eq!(update.label.as_deref(), Some(RESTART));
            let [x, y, w, h] = update.rect;
            let [profile, _, profile_w, _] = element(&rt, "me-avatar").rect;
            let [bell, bell_y, bell_w, bell_h] = before[1];
            assert_eq!([y, w, h], [bell_y, bell_w, bell_h]);
            assert!(profile + profile_w <= x && x + w <= bell);
            for key in ["team-spaces", "sidebar"] {
                let [_, start, _, height] = element(&rt, key).rect;
                assert!(start + height <= before[0][1], "{key} under account bar");
            }
            tap(&mut rt, if width == 432.0 { "sidebar-dismiss" } else { "sidebar-toggle" });
            settle(&mut rt);
            assert!(rt.find("sidebar-update").is_none() || element(&rt, "sidebar-update").inert);
        }
    }

    #[test]
    fn sidebar_offers_a_single_restart_only_for_a_ready_update() {
        let (sender, requests) = mpsc::channel();
        let mut state = fixtures();
        state.drag_sidebar(280.0, -60.0);
        state.ui.settings.updater = Some(Status { view: View::Downloading("1.2.3".into()), sender: sender.clone() });
        let mut rt = runtime(state);
        settle(&mut rt);
        assert!(rt.find("sidebar-update").is_none());
        let bell = element(&rt, "open-activity").rect;
        rt.update(move |s, _| s.ui.settings.updater = Some(Status { view: View::Ready("1.2.3".into()), sender }));
        settle(&mut rt);
        let [x, _, w, h] = element(&rt, "sidebar-update").rect;
        assert_eq!([w, h], [24.0; 2]);
        assert_eq!(element(&rt, "open-activity").rect, bell);
        let profile = element(&rt, "me-avatar").rect;
        assert!(profile[0] + profile[2] <= x && x + w <= bell[0]);
        tap(&mut rt, "sidebar-update");
        assert!(matches!(requests.try_recv(), Ok(Event::Restart)));
        settle(&mut rt);
        assert!(rt.find("sidebar-update").is_none());
        assert!(matches!(requests.try_recv(), Err(mpsc::TryRecvError::Empty)));
    }

    #[test]
    fn a_call_blocks_update_consent_but_not_an_ordinary_quit() {
        let (preview, _dialer) = crate::call::scenes::prejoin();
        assert_eq!(restart_hold(&preview), Some("Close the call preview to restart Teams."));
        let (state, _call) = crate::call::scenes::call_of(2);
        let mut rt = runtime(state);
        rt.update(|s, tx| {
            assert_eq!(restart_hold(s), Some("Leave the call to restart Teams."));
            assert_eq!(consent(s, rune::QuitReason::Update, tx), rune::QuitResponse::Defer);
            assert_eq!(consent(s, rune::QuitReason::User, tx), rune::QuitResponse::Allow);
        });
    }

    #[test]
    fn a_call_explains_the_hold_only_above_the_hovered_button() {
        let (mut state, _meeting, _call) = crate::call::scenes::call_apart(2);
        ready_scene(&mut state);
        let mut rt = runtime(state);
        settle(&mut rt);
        let reason = "Leave the call to restart Teams.";
        assert!(!rt.elements().iter().any(|e| e.text.as_deref() == Some(reason)));
        let (x, y) = rt.find("sidebar-update").expect("restart");
        rt.pointer_move(x, y);
        for _ in 0..90 {
            rt.frame(1.0 / 60.0);
        }
        let (tip, rect) = rt.help_tooltip().expect("call hold tooltip");
        assert_eq!(tip, reason);
        assert!(rect[1] < element(&rt, "sidebar-update").rect[1]);
        rt.pointer_move(2.0, 2.0);
        settle(&mut rt);
        assert!(rt.help_tooltip().is_none());
    }

    #[test]
    fn attachments_require_a_fresh_restart_click_after_they_are_removed() {
        use crate::{Pane, testing::DESIGN_REVIEW};
        let (sender, requests) = mpsc::channel();
        let mut state = fixtures();
        state.open(Pane::Main, DESIGN_REVIEW, None);
        state.stage_selected(Pane::Main, std::iter::once(("notes.txt".into(), vec![1])));
        state.ui.settings.updater = Some(Status { view: View::Ready("1.2.3".into()), sender });
        let mut rt = runtime(state);
        settle(&mut rt);
        let reason = "Send or stash your draft attachments before restarting.";
        let button = element(&rt, "sidebar-update");
        assert!(button.disabled && button.focusable);
        assert!(!rt.elements().iter().any(|e| e.text.as_deref() == Some(reason)));
        rt.update(|_, tx| tx.focus("sidebar-update", true));
        settle(&mut rt);
        assert_eq!(rt.help_tooltip().map(|(tip, _)| tip), Some(reason));
        crate::testing::press(&mut rt, rune::Key::Enter, rune::Mods::default());
        tap(&mut rt, "sidebar-update");
        rt.update(|s, _| s.remove_staged_file(Pane::Main, 0));
        settle(&mut rt);
        let ready = element(&rt, "sidebar-update");
        assert!(!ready.disabled);
        assert_eq!(ready.rect, button.rect);
        assert_eq!(ready.help.as_deref(), Some("Restart and install 1.2.3"));
        assert!(matches!(requests.try_recv(), Err(mpsc::TryRecvError::Empty)));
        tap(&mut rt, "sidebar-update");
        assert!(matches!(requests.try_recv(), Ok(Event::Restart)));
    }
}
