//! The Activity view drawn as the GPUI app draws it (`render_activity`,
//! `render_unread_tab`, `render_followed_section`, and the top bar's tabs
//! in `render_topbar`): the feed as a virtual list of fixed-height rows
//! under the followed threads with unread replies; the Unread tab's
//! followed threads and unread chats; the Alerts tab's meeting reminders
//! (`reminders::alerts_tab`). The top bar carries the tabs, each with
//! its count, and Mark all as read while the feed has unread rows.

use std::borrow::Cow;

use rune::{El, GrowthSpec, ScrollSpec, TextStyle, col, el, memo, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, SegmentedControl};
use teams_model::activity::{ActivityKind, ActivityTab, ActivityVm, FollowedThread};
use teams_model::ChatVm;
use teams_model::vm::rel_time;

use crate::avatar::{self, Face};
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
/// A reaction's picture after the verb (the GPUI app's 16 px).
const FACE: f32 = 16.0;

/// The view, under the top bar.
pub fn view(s: &Teams, t: &Look) -> El {
    match s.ui.activity.tab {
        ActivityTab::Feed => feed(s, t),
        ActivityTab::Unread => unread_tab(s, t),
        ActivityTab::Alerts => crate::reminders::alerts_tab(s, t),
    }
}

/// A line across the view's middle, for a list with nothing in it.
fn empty(key: &str, line: &str, t: &Look) -> El {
    col().key(key).w_full().grow(1.0).min_h(0.0).center().px(24.0).child(text(line).font(look::NOTE).color(t.tertiary).wrap())
}

/// The feed: a row per activity, newest first. Unread threads are listed
/// beside it in the sidebar.
fn feed(s: &Teams, t: &Look) -> El {
    let rows = &s.m.read().activity.rows;
    if rows.is_empty() {
        let line = if !s.svc.online() {
            "The activity feed isn't cached: this window is offline, showing teams-client's cache."
        } else if s.m.read().activity.fetch != crate::sync::Fetch::Idle {
            "Loading activity…"
        } else {
            "Nothing here yet: mentions, reactions and replies to you will show up here."
        };
        return empty("activity", line, t);
    }
    let list = col()
        .key("activity-rows")
        .w_full()
        .py(6.0)
        .growth(GrowthSpec::default())
        .virtual_rows(rows.len(), ROW_H, |s: &Teams, i| Cow::Owned(row_key(s, i)), activity_row)
        .virtual_rows_version(s.m.read().activity.rev)
        .on_visible_rows(|s: &mut Teams, rows| s.on_activity_rows(rows));
    let scroller = col().key("activity").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(list);
    let surface = crate::scrollbar::Surface::Activity;
    let scroller = crate::scrollbar::framed(s, surface, col().w_full().grow(1.0).min_h(0.0), crate::autoscroll::on_middle(s, surface, scroller));
    col().key("activity-view").w_full().grow(1.0).min_h(0.0).child(scroller)
}

fn row_key(s: &Teams, i: usize) -> String {
    match s.m.read().activity.rows.get(i) {
        Some(a) => format!("activity-{}", a.id),
        // Past the end: the count and the rows come from the same state.
        None => format!("gone-{i}"),
    }
}

/// One feed row, 56 pt tall: the unread dot, the actor's face, what they
/// did and where (a reaction's emoji after it), the message's preview, and
/// how long ago.
fn activity_row(s: &Teams, i: usize) -> El {
    let key = row_key(s, i);
    let m = s.m.read();
    let Some(a) = m.activity.rows.get(i) else { return col().key(key).h(ROW_H) };
    let t = Look::current();
    let actor_id = a.actor_id.clone().unwrap_or_default();
    let picture = s.m.read().media.picture(&Pic::Avatar(actor_id.clone()));
    let (verb, reaction) = s.activity_verb(a);
    // A reaction is drawn in Teams' own art, the picture its message's
    // chip shows (the GPUI app's `reaction_face`, never the system's emoji
    // font), so whether that art has come is part of the row.
    let reaction = reaction.map(|k| teams_model::reactions::reaction_key(&k));
    let art = reaction.as_deref().is_some_and(|k| s.m.read().media.picture(&crate::reactions::reaction_pic(k)).is_some());
    let age = rel_time(&a.when);
    let known = s.known_names(Pane::Main);
    let version = ((&a.id, a.read, &a.actor, &a.preview), &verb, (&reaction, art, s.m.read().emoji.rev), &age, picture.is_some(), (t.rev, known.len()));
    memo(key.clone(), version, || {
        let face = reaction.as_deref().map(|k| crate::reactions::chips::face(k, FACE, &s.m.read().emoji, &s.m.read().media));
        let line = row()
            .gap(6.0)
            .items_center()
            .min_w(0.0)
            // An unread row's actor is firm and bright, a read one's
            // plain (the GPUI app's: the dot was the only difference).
            .child(t.name(&a.actor).font(if a.read { VERB } else { ACTOR }).color(if a.read { t.secondary } else { t.text }))
            .child(text(&verb).font(VERB).color(if a.read { t.tertiary } else { t.secondary }).truncate().shrink().min_w(0.0))
            .children(face);
        let mut words = col().grow(1.0).min_w(0.0).gap(2.0).child(line);
        if !a.preview.is_empty() {
            words = words.child(text(t.scrubbed(&known, &a.preview).into_owned()).font(PREVIEW).color(t.tertiary).truncate());
        }
        let id = a.id.clone();
        let inner = t
            .kit
            .interactive(row().key("activity-press").role("button").label(format!("{} {verb}", t.shown(&a.actor))).w_full().h_full().px(10.0).gap(10.0).items_center().radius(t.kit.radius.lg))
            .child(dot(!a.read, &t))
            .child(avatar::person(&a.actor, &actor_id, picture.as_ref(), 36.0))
            .child(words)
            .children(age.as_ref().map(|age| text(age).font(AGE).color(t.tertiary)))
            .on_press_tx(move |s: &mut Teams, tx| s.open_activity(&id, tx));
        col().key(key).w_full().h(ROW_H).px(8.0).py(2.0).child(inner)
    })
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
    /// The feed shows rows `rows`: their actors' faces are wanted, and
    /// the reactions' art.
    fn on_activity_rows(&mut self, rows: std::ops::Range<usize>) -> bool {
        let pics: Vec<Pic> = {
            let m = self.m.read();
            let end = (rows.end + 4).min(m.activity.rows.len());
            let start = rows.start.saturating_sub(4).min(end);
            let near = &m.activity.rows[start..end];
            let faces = near.iter().filter_map(|a: &ActivityVm| a.actor_id.clone()).map(Pic::Avatar);
            let reactions = near.iter().filter_map(|a| match &a.kind {
                ActivityKind::Reaction { key } => Some(crate::reactions::reaction_pic(&teams_model::reactions::reaction_key(key))),
                _ => None,
            });
            faces.chain(reactions).collect()
        };
        self.show_activity_faces(pics);
        false
    }

    /// The Activity view's faces in view (`pics`) and the stack's, wanted
    /// and kept in view.
    pub(crate) fn show_activity_faces(&mut self, mut pics: Vec<Pic>) {
        pics.extend(self.stack_faces());
        for pic in &pics {
            self.want_picture(pic);
        }
        self.m.write().media.show(Region::Activity, pics);
    }
}
