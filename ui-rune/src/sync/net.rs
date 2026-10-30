//! Starting an observer's network once its window has drawn: the push
//! channel (reporting the user inactive on every connect, and registering
//! no presence endpoint), the 3 s poll, the cold `/updates`, the open
//! chat's newest page and presence. Nothing here runs offline or headless.

use std::time::Duration;

use futures::StreamExt as _;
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
        log::info!("observer: starting the network (pushes report the user inactive, no presence endpoint, writes refused)");

        // The push channel. Its commands are held and never sent: an
        // observer's connection reports the user inactive whatever it is
        // told, and this copy tells it nothing.
        let (push_tx, mut push_rx) = futures::channel::mpsc::unbounded::<TrouterEvent>();
        let (commands, command_rx) = tokio::sync::mpsc::unbounded_channel();
        online.push_commands = Some(commands);
        let epid = uuid::Uuid::new_v4().to_string();
        online.push_endpoint = Some(epid.clone());
        online.rt.spawn(run_trouter(online.client.tokens().clone(), epid, push_tx, command_rx, ActivityReporting::NeverActive));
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

        self.load_updates(false);
        for pane in Pane::ALL {
            self.load_messages(pane, false);
        }
        self.refresh_presence();
        true
    }
}

/// Run `start_network` from `App::on_ready`, which is called again each
/// time the native window is made again.
pub fn start(app: &rune::AppHandle<Teams>) {
    app.update_if(|s, _| s.start_network());
}
