//! The Activity view drawn as the GPUI app draws it
//! (`render_activity_view`): everything that has happened as one list
//! down the middle of the view (`feed.rs`), meeting reminders over it
//! while there are any (`reminders::section`). No tabs: what is unread is
//! the sidebar's list beside it, and what waits on you is in the feed.
//! The top bar carries Mark all read, dimmed with nothing to mark.

use rune::{El, col};
use rune_kit::{Button, ButtonVariant, ControlSize};

use super::feed::FEED_MAX_W;
use crate::icons;
use crate::look::Look;
use crate::media::{Pic, Region};
use crate::state::Teams;

/// The view, under the top bar.
pub fn view(s: &Teams, t: &Look) -> El {
    let page = col().w_full().max_w(FEED_MAX_W).grow(1.0).min_h(0.0).children(crate::reminders::section(s, t)).child(super::feed::feed(s, t));
    col().key("activity-page").w_full().grow(1.0).min_h(0.0).items_center().child(page)
}

/// The Activity bar's centre: nothing. It held Feed, Unread and Alerts
/// tabs, which the GPUI app dropped; the top bar still asks.
pub fn tabs(_s: &Teams, _t: &Look) -> Option<El> {
    None
}

/// Mark all read, at the band's right over the feed: dimmed with nothing
/// unread, as the GPUI app's (it came and went with the unread rows).
pub fn mark_all(s: &Teams, t: &Look) -> Option<El> {
    let shown = s.ui.shell.view == teams_model::AppView::Activity;
    let unread = s.activity_unread() > 0;
    shown.then(|| {
        Button::new("Mark all read")
            .icon(&icons::CHECK_CHECK)
            .variant(ButtonVariant::GhostMuted)
            .control_size(ControlSize::Regular)
            .disabled(!unread)
            .on_press(|s: &mut Teams| s.mark_all_activity_read())
            .build(&t.kit)
            .key("activity-mark-read")
    })
}

impl Teams {
    /// The Activity view's faces in view (`pics`) and those of what the
    /// sidebar lists as waiting on you, wanted and kept in view.
    pub(crate) fn show_activity_faces(&mut self, mut pics: Vec<Pic>) {
        pics.extend(self.waiting_faces());
        for pic in &pics {
            self.want_picture(pic);
        }
        self.m.write().media.show(Region::Activity, pics);
    }
}
