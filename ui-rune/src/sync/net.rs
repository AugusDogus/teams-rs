//! Starting the network once the window has drawn: the push channel, the
//! 3 s poll, the cold `/updates`, the open chat's newest page and
//! presence. An observer's push channel reports the user inactive on every
//! connect, and it registers no presence endpoint; the live copy's says
//! whether the user is here, and it registers one (`live.rs`). Nothing
//! here runs offline or headless.

use std::time::Duration;

use futures::StreamExt as _;
use teams_core::api::Mode;
use teams_core::realtime::{ActivityReporting, TrouterEvent, run_trouter};

use super::TICK;
use crate::services::Backend;
use crate::state::{Pane, Teams};

/// How long a burst of pushes is gathered after its first, so it lands as
/// one state update.
const BURST: Duration = Duration::from_millis(30);

impl Teams {
    /// Start the network, once: what `App::on_ready` calls after the first
    /// frame. Offline it does nothing.
    pub fn start_network(&mut self) -> bool {
        let Backend::Online(online) = &mut self.svc.backend else { return false };
        if online.started {
            return false;
        }
        online.started = true;
        // The push channel. An observer's commands are held and never
        // sent: its connection reports the user inactive whatever it is
        // told. The live copy's reports the user here until told
        // otherwise, as the GPUI app's.
        let reporting = match online.client.mode() {
            Mode::Live => {
                log::info!("live: starting the network (pushes report whether the user is here, a presence endpoint, writes taken)");
                ActivityReporting::Commanded { initial_active: true }
            }
            mode => {
                log::info!("starting the network with {mode:?} write policy (pushes report the user inactive)");
                ActivityReporting::NeverActive
            }
        };
        let (push_tx, mut push_rx) = futures::channel::mpsc::unbounded::<TrouterEvent>();
        let (commands, command_rx) = tokio::sync::mpsc::unbounded_channel();
        online.push_commands = Some(commands);
        let epid = uuid::Uuid::new_v4().to_string();
        online.push_endpoint = Some(epid.clone());
        online.rt.spawn(run_trouter(online.client.tokens().clone(), epid, push_tx, command_rx, reporting));
        let app = online.app.clone();
        online.rt.spawn(async move {
            while let Some(first) = push_rx.next().await {
                let mut batch = vec![first];
                tokio::time::sleep(BURST).await;
                while let Ok(ev) = push_rx.try_recv() {
                    batch.push(ev);
                }
                app.update_if(move |s, tx| {
                    let changed = s.on_pushes(batch);
                    // A typist's timeout, armed by the burst, wakes the poll.
                    s.ui.timers.wake(s.ui.clock.now(), tx);
                    changed
                });
            }
        });

        // The poll that backs the pushes up, on the GPUI app's schedule.
        let app = online.app.clone();
        online.rt.spawn(async move {
            loop {
                tokio::time::sleep(TICK).await;
                app.update_if(|s, _| s.on_tick());
            }
        });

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
