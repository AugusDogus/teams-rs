//! The Activity view drawn as the GPUI app draws it (`render_activity`,
//! `render_unread_tab`, `render_followed_section`, and the top bar's tabs
//! in `render_topbar`): the feed as a virtual list of fixed-height rows
//! under the followed threads with unread replies; the Unread tab's
//! followed threads and unread chats; the Alerts tab's meeting reminders
//! (`reminders::alerts_tab`). The top bar carries the tabs, each with
//! its count, and Mark all as read while the feed has unread rows.

use rune::{El, ScrollSpec, TextStyle, col, el, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, SegmentedControl};
use teams_model::activity::{ActivityTab, FollowedThread};
use teams_model::ChatVm;
use teams_model::vm::rel_time;

use crate::avatar::Face;
use crate::look::{self, Look};
use crate::media::{Pic, Region};
use crate::state::{Pane, Teams};

/// A feed row's height, the same for every row (the GPUI app's
/// `ACTIVITY_ROW_H`).
pub const ROW_H: f32 = 56.0;

/// The kit's type, as the sidebar's rows take it: the actor in `ui_medium`,
/// what they did in `ui`, the preview in `text_xsmall`, the age in
/// `small` with figures of one width.
const ACTOR: TextStyle = look::LABEL_STRONG;
const VERB: TextStyle = look::LABEL;
const PREVIEW: TextStyle = look::ROW_PREVIEW;
const AGE: TextStyle = look::AGE;
const SECTION: TextStyle = look::SECTION;

/// The view, under the top bar.
pub fn view(s: &Teams, t: &Look) -> El {
    match s.ui.activity.tab {
        ActivityTab::Feed => super::feed::feed(s, t),
        ActivityTab::Unread => unread_tab(s, t),
        ActivityTab::Alerts => crate::reminders::alerts_tab(s, t),
    }
}

/// A line across the view's middle, for a list with nothing in it.
fn empty(key: &str, line: &str, t: &Look) -> El {
    col().key(key).w_full().grow(1.0).min_h(0.0).center().px(24.0).child(text(line).font(look::NOTE).color(t.tertiary).wrap())
}

/// The 7 pt unread dot (the accent, the kit's `RowStatus::Unread`), or
/// its room.
fn dot(lit: bool, t: &Look) -> El {
    let d = col().size(7.0, 7.0).radius(3.5);
    if lit { d.fill(t.accent) } else { d }
}

/// The followed threads with unread replies, above the feed and in the
/// Unread tab: the first six, each opening its thread.
fn followed_section(s: &Teams, t: &Look) -> Option<El> {
    let unread: Vec<FollowedThread> = s.unread_followed();
    if unread.is_empty() {
        return None;
    }
    let mut section = col()
        .key("followed")
        .w_full()
        .px(8.0)
        .pt(8.0)
        .pb(4.0)
        .child(col().px(10.0).pb(4.0).child(text(format!("Followed threads · {}", unread.len())).font(SECTION).color(t.tertiary)));
    for f in unread.into_iter().take(6) {
        let feed_id = f.feed_id.clone();
        let line = row()
            .gap(6.0)
            .min_w(0.0)
            .child(t.name(&f.actor).font(ACTOR).color(t.text))
            .child(text(format!("replied in {}", t.shown(&f.channel_name))).font(VERB).color(t.secondary).truncate().shrink().min_w(0.0));
        let preview = t.scrubbed(&s.known_names(Pane::Main), &f.preview).into_owned();
        let words = col().grow(1.0).min_w(0.0).child(line).child(text(preview).font(PREVIEW).color(t.tertiary).truncate());
        section = section.child(
            t.kit
                .interactive(row().key(format!("followed-{}", f.root_id)).w_full().px(10.0).py(6.0).gap(10.0).items_center().radius(t.kit.radius.lg))
                .child(dot(true, t))
                .child(words)
                .children(rel_time(&f.latest_time).map(|age| text(age).font(AGE).color(t.tertiary)))
                .on_press_tx(move |s: &mut Teams, tx| s.open_followed(&feed_id, tx)),
        );
    }
    Some(col().w_full().child(section).child(el().w_full().h(1.0).fill(t.border)))
}

/// The Unread tab: the followed threads with unread replies, then the
/// unread chats the bell counts, newest first, each opening its chat.
fn unread_tab(s: &Teams, t: &Look) -> El {
    let chats = s.unread_chats();
    let followed = followed_section(s, t);
    if chats.is_empty() && followed.is_none() {
        return empty("activity-unread", "Nothing unread.", t);
    }
    let mut list = col().w_full().px(8.0).py(6.0);
    for chat in &chats {
        list = list.child(unread_row(s, chat, t));
    }
    let content = col().w_full().children(followed).child(list);
    crate::scrollbar::watch(s, crate::scrollbar::Surface::Plain(crate::scrollbar::Plain::Unread), col().key("activity-unread").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(content))
}

/// An unread chat: the dot, its face, its title and preview, how long ago.
fn unread_row(s: &Teams, chat: &ChatVm, t: &Look) -> El {
    let (id, title) = (chat.id.clone(), chat.title.clone());
    let mut words = col().grow(1.0).min_w(0.0).gap(2.0).child(t.name(&chat.title).font(look::LABEL_STRONG).color(t.text).truncate());
    if !chat.preview.is_empty() {
        words = words.child(text(t.scrubbed(&s.known_names(Pane::Main), &chat.preview).into_owned()).font(PREVIEW).color(t.tertiary).truncate());
    }
    t.kit
        .interactive(row().key(format!("unread-{}", chat.id)).w_full().h(ROW_H - 4.0).px(10.0).gap(10.0).items_center().radius(t.kit.radius.lg))
        .child(dot(true, t))
        .child(Face::of(chat, &s.m.read().media).el(36.0))
        .child(words)
        .children(chat.last_time.as_deref().and_then(rel_time).map(|age| text(age).font(AGE).color(t.tertiary)))
        .on_press_tx(move |s: &mut Teams, tx| s.show_chat_titled(&id, Some(title.clone()), tx))
}

/// The top bar's tabs on the Activity view, each with its count, mid-band
/// (the GPUI app's: the tabs mid-bar after the title): a kit
/// `SegmentedControl` whose indicator slides between them.
pub fn tabs(s: &Teams, t: &Look) -> Option<El> {
    if s.ui.shell.view != teams_model::AppView::Activity {
        return None;
    }
    let count = |n: usize, label: &str| if n > 0 { format!("{label} · {n}") } else { label.to_owned() };
    let labels = [count(s.activity_unread(), "Activity"), count(s.unread_chats().len(), "Unread"), count(s.ringing_alert_count(), "Alerts")];
    let on = TABS.iter().position(|&tab| tab == s.ui.activity.tab);
    let tabs = SegmentedControl::new(&labels, on).fit().on_pick(|s: &mut Teams, i: usize, tx: &mut rune::Tx| {
        if let Some(&tab) = TABS.get(i) {
            // The hand's change: the list replaces at once.
            tx.instant();
            s.ui.activity.tab = tab;
        }
    });
    Some(tabs.build(&t.kit).key("activity-tabs"))
}

/// The tabs, in the order the bar shows them.
const TABS: [ActivityTab; 3] = [ActivityTab::Feed, ActivityTab::Unread, ActivityTab::Alerts];

/// Mark all read, at the band's right over the feed: dimmed with nothing
/// unread, as the GPUI app's (it came and went with the unread rows).
pub fn mark_all(s: &Teams, t: &Look) -> Option<El> {
    let shown = s.ui.shell.view == teams_model::AppView::Activity && s.ui.activity.tab == ActivityTab::Feed;
    let unread = s.activity_unread() > 0;
    shown.then(|| {
        Button::new("Mark all read")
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
