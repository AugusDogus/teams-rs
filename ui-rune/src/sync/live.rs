//! What only the live copy says to the service (the GPUI app's
//! `report_activity` and `register_presence_endpoint` in `sync.rs`): over
//! the push channel, whether the user is here, which the service weighs
//! when it holds the phone's notifications back; and this copy as a
//! presence endpoint, without which the account reads as Away. An observer
//! does neither: its push channel always reports the user inactive.

use teams_core::{api::Mode, realtime::Command};

use crate::services::Backend;
use crate::state::Teams;

/// How many 3 s ticks between the live copy's heartbeats (its presence
/// endpoint registered again, its activity said again): five minutes, as
/// the GPUI app's.
pub const HEARTBEAT_TICKS: u64 = 100;

impl Teams {
    /// Tell the push channel whether the user is here: someone is at the
    /// computer (input within five minutes by the desktop's idle time, or
    /// the window has the keyboard focus when the desktop can't say:
    /// `Teams::user_present`), or the always-active preference is on. A
    /// change goes out at once; `force` says it as it stands, for the
    /// heartbeat. Only the live copy, once its push channel runs.
    pub fn report_activity(&mut self, force: bool) {
        let active = self.m.read().prefs.always_active || self.user_present();
        let Backend::Online(online) = &mut self.svc.backend else { return };
        if online.client.mode() != &Mode::Live {
            return;
        }
        let Some(commands) = &online.push_commands else { return };
        if !force && online.activity_reported == Some(active) {
            return;
        }
        online.activity_reported = Some(active);
        if commands.send(Command::Activity { active }).is_err() {
            log::warn!("activity: the push channel has stopped, so the service wasn't told the user is {}", if active { "here" } else { "away" });
        }
    }

    /// Register this copy as a presence endpoint on the push channel's
    /// endpoint id, so the service counts the user online here. Only the
    /// live copy, on call transitions and again every heartbeat.
    pub fn register_presence_endpoint(&mut self) {
        // The main window owns the endpoint even when the meeting window closes.
        if self.m.win() != crate::host::Win::Main {
            self.in_main(|s, _| s.register_presence_endpoint());
            return;
        }
        let Backend::Online(online) = &self.svc.backend else { return };
        if online.client.mode() != &Mode::Live {
            return;
        }
        let Some(epid) = online.push_endpoint.clone() else { return };
        if !self.m.write_here().sync.presence_endpoint.ask() {
            return;
        }
        let (availability, activity) = if self.m.read().call.call.is_some() { ("Busy", "InACall") } else { ("Available", "Available") };
        if self.svc.spawn(
            move |client| async move { client.register_presence_endpoint(&epid, availability, activity).await },
            |s: &mut Teams, result, _| s.on_presence_endpoint(result),
        ) {
            self.m.write_here().sync.presence_endpoint = super::Fetch::Busy;
        }
    }

    /// The presence endpoint's registration answered: presence is read
    /// again, which now counts this copy. Whether the view changed.
    pub fn on_presence_endpoint(&mut self, result: anyhow::Result<()>) -> bool {
        let again = self.m.write_here().sync.presence_endpoint.landed();
        if let Err(e) = &result {
            log::warn!("presence endpoint not registered: {e:#}. The account status may be stale.");
        }
        if again {
            self.register_presence_endpoint();
        } else if result.is_ok() {
            self.refresh_presence();
        }
        false
    }
}
