//! Starting an observer's network once its window has drawn: the cold
//! `/updates` and the open chat's newest page. Nothing here runs offline or
//! headless.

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
        log::info!("observer: starting the network (writes refused)");
        self.load_updates(false);
        for pane in Pane::ALL {
            self.load_messages(pane, false);
        }
        true
    }
}

/// Run `start_network` from `App::on_ready`, which is called again each
/// time the native window is made again.
pub fn start(app: &rune::AppHandle<Teams>) {
    app.update_if(|s, _| s.start_network());
}
