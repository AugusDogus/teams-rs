//! Starting the network once the window has drawn: the push channel, the
//! 3 s poll, the cold `/updates`, the open chat's newest page and
//! presence. An observer's push channel reports the user inactive on every
//! connect, and it registers no presence endpoint; the live copy's says
//! whether the user is here, and it registers one (`live.rs`). Nothing
//! here runs offline or headless.

use teams_core::api::Mode;

use super::TICK;
use crate::services::Backend;
use crate::state::{Pane, Teams};

impl Teams {
    /// Start the network, once: what `App::on_ready` calls after the first
    /// frame. Offline it does nothing.
    pub fn start_network(&mut self) -> bool {
        let Backend::Online(online) = &mut self.svc.backend else { return false };
        if online.started {
            return false;
        }
        online.started = true;
        match online.client.mode() {
            Mode::Live => log::info!("live: starting the network (pushes report whether the user is here, a presence endpoint, writes taken)"),
            mode => log::info!("starting the network with {mode:?} write policy (pushes report the user inactive)"),
        }
        let app = online.app.clone();
        online.rt.spawn(async move {
            loop {
                tokio::time::sleep(TICK).await;
                app.update_if(|s, tx| {
                    let n = s.m.read().sync.ticks;
                    let changed = s.on_tick();
                    s.tick_parked_accounts(n, tx);
                    changed
                });
            }
        });

        let active_id = self.svc.accounts.active_id.clone();
        self.spawn_trouter_for_mounted(active_id);

        // The live copy: whether the user is here as the window stands,
        // and this copy as a presence endpoint (each only when live).
        self.report_activity(false);
        self.register_presence_endpoint();

        self.load_updates(false);
        for pane in Pane::ALL {
            self.load_messages(pane, false);
        }
        self.refresh_presence();
        self.load_emoji();
        self.load_activity();
        self.refresh_followed_threads();
        self.load_folders();
        self.load_calendar();
        self.load_reminders();
        // Start every additional signed-in account's Trouter & background sync.
        self.start_secondary_accounts();
        // The live copy's notifications, sound, badge and idle time; the
        // MCP server where this copy may serve (`mcp::place`).
        self.start_desktop();
        self.start_mcp();
        self.recordings_started();
        true
    }
}

/// Run `start_network` from `App::on_ready`, which is called again each
/// time the native window is made again.
pub fn start(app: &rune::AppHandle<Teams>) {
    app.update_if(|s, tx| {
        s.preload_local_emoji(tx.scale());
        s.start_network()
    });
}
