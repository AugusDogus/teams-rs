//! Only the packaged live window owns an updater. Checking and staging
//! run off the UI thread. Normal quit installs silently. Only an explicit
//! restart asks Rune's supervisor to launch the replacement.
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::thread;

use rune_update::config::UpdaterConfig;
use rune_update::engine::UpdateEngine;
use rune_update::feed::{ChannelSwitch, Feed, StaticJsonFeed, VersionPolicy};
use rune_update::machine::View;
use rune_update::model::BuildChannel;
use rune_update::service::{Answer, QuitDecision, UpdaterService};
use rune_update::store::FileUpdateStore;
use rune_update::transport::UreqTransport;

use crate::prefs::UpdateChannel;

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
const VERSION: &str = env!("CARGO_PKG_VERSION");

fn data_dir() -> Option<PathBuf> {
    let path = teams_core::store::data_root();
    path.is_absolute().then_some(path)
}

fn updates_dir() -> Option<PathBuf> {
    data_dir().map(|dir| dir.join("updates"))
}

// Both Production and Nightly belong to the same Linux install family so
// Rune's install receipt check and --version probe allow in-place swaps.
const INSTALL_CHANNEL: BuildChannel = BuildChannel::Beta;

fn config(dir: PathBuf, channel: UpdateChannel) -> UpdaterConfig {
    let mut cfg = UpdaterConfig::new("Teams", VERSION)
        .with_channels(INSTALL_CHANNEL, channel.feed_name())
        .with_updates_dir(dir);
    cfg.app_slug = APP.into();
    cfg.bundle_id = BUNDLE_ID.into();
    cfg.prewarm = false;
    cfg.install_on_quit = true;
    cfg.trust.ed25519_public_keys.push(*include_bytes!("beta.pub"));
    cfg.trust.enforce_monotonic_sequence = true;
    cfg
}

fn version_banner() -> String {
    format!("{APP} {VERSION} ({})", INSTALL_CHANNEL.as_str())
}

/// Handle Rune's version probe and supervisor before single-instance
/// routing, the live lock, logging, or a login window can intercept them.
pub fn early() -> bool {
    match std::env::args_os().nth(1).as_deref().and_then(|v| v.to_str()) {
        Some("--version") => println!("{}", version_banner()),
        Some("--apply-update") if teams_core::store::profile_config().is_none() => native::early(),
        Some("--apply-update") => eprintln!("Updates are disabled for isolated profiles."),
        _ => return false,
    }
    true
}

enum Event {
    Wake,
    Check,
    SwitchChannel(UpdateChannel),
    Restart(String),
    Quit { install: bool },
}

/// The window requests checks and restarts on the existing worker.
pub(crate) struct Status {
    view: View,
    notes: Vec<String>,
    sender: mpsc::Sender<Event>,
}

// Notes are display text, outside the signed target payload. Read only
// the manifest Rune already fetched, never a URL from the notes.
fn highlights(body: &str, version: &str) -> Option<Vec<String>> {
    let feed: serde_json::Value = serde_json::from_str(body).ok()?;
    let release = feed.get("release")?;
    if release.get("version")?.as_str()? != version {
        return None;
    }
    let notes = release.get("notes")?.as_str()?;
    Some(notes.lines().map(str::trim).filter(|line| {
        !line.is_empty() && line.chars().count() <= 160 && !line.chars().any(char::is_control)
    }).take(6).map(str::to_owned).collect())
}

impl Status {
    fn new(view: &View, sender: &mpsc::Sender<Event>, engine: &UpdateEngine, channel: UpdateChannel) -> Self {
        let notes = match view {
            View::Ready(version) => engine.cache().get(channel.manifest_url())
                .and_then(|entry| highlights(&entry.body, version)).unwrap_or_default(),
            _ => Vec::new(),
        };
        Self { view: view.clone(), sender: sender.clone(), notes }
    }

    pub(crate) fn show(&self, pane: anomaly_rune_ui::AboutPane, s: &crate::Teams) -> anomaly_rune_ui::AboutPane {
        use anomaly_rune_ui::UpdateStatus;
        let sender = self.sender.clone();
        let check = move |s: &mut crate::Teams, tx: &mut rune::Tx| {
            if sender.send(Event::Check).is_err() {
                stopped(s, tx);
            }
        };
        let status = match &self.view {
            View::Starting | View::Checking => return pane.update(UpdateStatus::Checking)
                .update_detail("Checking for updates").on_update(check),
            View::Idle => return pane.update(UpdateStatus::UpToDate).update_detail("Automatic checks enabled").on_update(check),
            View::Disabled => UpdateStatus::Disabled { reason: "Unavailable for this installation".into() },
            View::UpToDate | View::Installed(_) => UpdateStatus::UpToDate,
            View::Downloading(_) => return pane.update(UpdateStatus::Downloading)
                .update_detail("Downloading update").update_action_label("Update").on_update(check),
            View::Installing(version) => return pane.update(UpdateStatus::Disabled { reason: format!("Installing version {version}") })
                .update_action_label(RESTART).update_action_busy(true),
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
    if s.has_downloads() {
        return Some("Wait for the download to finish.");
    }
    for composer in &s.ui.composer {
        if composer.has_sending() {
            return Some("Wait for your message to finish sending.");
        }
        if composer.has_failed() {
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
    let status = s.ui.settings.updater.as_ref()?;
    if let View::Installing(version) = &status.view {
        let tip = format!("Installing Teams {version}");
        return Some(
            crate::chrome::busy_icon(s, t, "sidebar-update", "sidebar-update-loading", (side, 16.0), tip.clone(), None)
                .shrink_by(0.0)
                .help(tip)
                .help_above(),
        );
    }
    let View::Ready(version) = &status.view else { return None };
    let button = rune_kit::IconButton::new(&crate::icons::CIRCLE_ARROW_UP)
        .variant(rune_kit::IconButtonVariant::Ghost)
        .side(side)
        .label(RESTART);
    let hold = restart_hold(s);
    let button = if hold.is_some() { button.aria_disabled(true) } else { button.on_press(restart) };
    let mut button = button.build(&t.kit).key("sidebar-update").shrink_by(0.0)
        .help(format!("Teams {version} is ready")).help_above().press_on_return();
    for note in &status.notes {
        button = button.help_row(format!("• {note}"));
    }
    Some(button.help_row(hold.unwrap_or("Click to restart and update."))
        .on_hover_change(|s: &mut crate::Teams, hovered, _| s.ui.settings.update_hovered = hovered)
        .on_focus_change(|s: &mut crate::Teams, focused, _| s.ui.settings.update_focused = focused))
}

fn restart(s: &mut crate::Teams, tx: &mut rune::Tx) {
    if restart_hold(s).is_some() {
        return;
    }
    let Some(status) = &mut s.ui.settings.updater else { return };
    let View::Ready(version) = &status.view else { return };
    if status.sender.send(Event::Restart(version.clone())).is_ok() {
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

pub(crate) fn switch_channel(s: &mut crate::Teams, channel: UpdateChannel, tx: &mut rune::Tx) {
    let Some(status) = &s.ui.settings.updater else { return };
    if status.sender.send(Event::SwitchChannel(channel)).is_err() {
        stopped(s, tx);
    }
}

fn feed_for(channel: UpdateChannel) -> Arc<dyn Feed> {
    let mut feed = StaticJsonFeed::new(channel.manifest_url())
        .with_expected_identity(FEED_APP, "desktop", channel.feed_name());
    if channel != UpdateChannel::from_version(VERSION) {
        feed = feed.with_version_policy(VersionPolicy::Different);
    }
    Arc::new(feed)
}

fn build_service(
    dir: &Path,
    exe: &Path,
    channel: UpdateChannel,
    app: &rune::AppHandle<crate::Teams>,
    wake: &mpsc::Sender<Event>,
) -> (Arc<UpdateEngine>, UpdaterService) {
    let cfg = config(dir.to_path_buf(), channel);
    let store = Arc::new(FileUpdateStore::new(dir.join("state.json")));
    let engine = Arc::new(UpdateEngine::new(cfg.clone(), feed_for(channel), Arc::new(UreqTransport::new()), store.clone()));
    let platform_engine = engine.clone();
    let exe = exe.to_path_buf();
    let host = app.clone();
    let wake = wake.clone();
    let service = UpdaterService::start(
        &cfg,
        Box::new(move || native::platform(&exe, platform_engine)),
        Some(store),
        None,
        Some(Arc::new(move |_, reply| {
            host.request_quit_then(rune::QuitReason::Update, move |allow| {
                reply(if allow { QuitDecision::Approved } else { QuitDecision::Cancelled });
            });
        })),
        Some(Arc::new(move || { let _already_stopped = wake.send(Event::Wake); })),
    );
    (engine, service)
}

pub(crate) struct Updates {
    sender: mpsc::Sender<Event>,
    thread: thread::JoinHandle<()>,
}

impl Updates {
    pub(crate) fn start(app: rune::AppHandle<crate::Teams>, initial_channel: UpdateChannel) -> Option<Self> {
        if std::env::var_os("TEAMS_NO_UPDATE").is_some_and(|v| v == "1") || std::env::var_os("RUNE_DIRS_ROOT").is_some() {
            return None;
        }
        let dir = updates_dir()?;
        let exe = std::env::current_exe().ok()?;
        let (sender, receiver) = mpsc::channel();
        let wake = sender.clone();
        let requests = sender.clone();
        let thread = thread::Builder::new().name("teams-updates".into()).spawn(move || {
            let mut active_channel = initial_channel;
            let (engine, mut service) = build_service(&dir, &exe, active_channel, &app, &wake);
            let initial = Status::new(&service.snapshot().state, &requests, &engine, active_channel);
            app.update(move |s, _| s.ui.settings.updater = Some(initial));
            let mut installing = None;
            let mut disabled_logged = false;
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
                    Event::SwitchChannel(next) => {
                        if next != active_channel {
                            active_channel = next;
                            installing = None;
                            let switch = ChannelSwitch {
                                allow_downgrade: next != UpdateChannel::from_version(VERSION),
                            };
                            let ticket = service.set_feed_channel_with(
                                next.feed_name(),
                                switch,
                                Some(feed_for(next)),
                            );
                            service.forget(ticket);
                        }
                    }
                    Event::Restart(ref version) if matches!(&service.snapshot().state, View::Ready(ready) if ready == version) => {
                        installing = Some(service.install());
                    }
                    Event::Restart(_) | Event::Wake => {}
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
                    let status = Status::new(&service.snapshot().state, &requests, &engine, active_channel);
                    app.update(move |s, _| s.ui.settings.updater = Some(status));
                    match &service.snapshot().state {
                        View::Error(e) => log::warn!("update failed: {e}"),
                        View::Ready(version) => log::info!("update {version} ready for quit"),
                        View::Disabled if !disabled_logged => {
                            disabled_logged = true;
                            log::info!("updates unavailable for this installation");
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
    s.ui.settings.updater = Some(Status {
        view: View::Ready("1.2.3".into()),
        notes: vec!["Choose a playback speed for recordings and videos.".into(), "See draft recipients’ photos as soon as their names appear.".into()],
        sender,
    });
}

#[cfg(test)]
mod update_tests;
