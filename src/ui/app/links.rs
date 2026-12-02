//! Teams links opened from outside the app (see `crate::handoff`): a
//! click in a browser or another app on a link to a chat, a channel, a
//! message or a meeting brings the window forward and opens it here.

use super::*;
use teams_model::link::TeamsLink;

impl AppRoot {
    /// Take the links other copies hand over, and the one this copy was
    /// started with.
    pub(super) fn start_link_listener(&mut self, cx: &mut Context<Self>) {
        self.pending_link = crate::handoff::launch_link().and_then(TeamsLink::parse);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
        cx.spawn(async move |this, cx| {
            while let Some(link) = rx.recv().await {
                if this.update(cx, |this, cx| this.open_outside_link(&link, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        if let Err(e) = crate::handoff::listen(move |link| {
            let _ = tx.send(link);
        }) {
            log::warn!("links opened from outside will not reach this copy: its socket could not be made: {e}. A link clicked elsewhere starts a second copy, which is refused; links inside the app open as before.");
        }
    }

    /// A link another copy was started with: bring the window forward and
    /// open what it names.
    fn open_outside_link(&mut self, link: &str, cx: &mut Context<Self>) {
        let Some(parsed) = TeamsLink::parse(link) else {
            log::warn!("a link handed over is not one the app opens: {link}");
            return;
        };
        log::info!("opening a link from outside: {parsed:?}");
        cx.activate(true);
        let handle = self.window_handle;
        let _ = handle.update(cx, |_, window, _| window.activate_window());
        self.pending_link = Some(parsed);
        self.open_pending_link(cx);
    }

    /// Open the link waiting to be opened, once the sidebar has loaded
    /// (before that a chat's title is not known, and the first load would
    /// put the restored chat over it).
    pub(super) fn open_pending_link(&mut self, cx: &mut Context<Self>) {
        if self.recent.is_empty() && self.folders.is_empty() && self.teams.is_empty() {
            return;
        }
        match self.pending_link.take() {
            Some(TeamsLink::Conversation { id, message }) => {
                // A chat the sidebar does not list (a meeting's, long
                // quiet) opens all the same, as a notification's does.
                let title = self.find_chat(&id).map(|c| c.title.clone()).unwrap_or_else(|| "Chat".into());
                self.view = AppView::Chat;
                self.settings_page = None;
                self.enter(Pane::Main);
                self.jump_to_message(id, message, title, cx);
            }
            Some(TeamsLink::Meeting { url }) => self.start_call(&url, None, cx),
            None => {}
        }
    }
}
