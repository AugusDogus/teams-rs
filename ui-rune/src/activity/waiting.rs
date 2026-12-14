//! What is waiting on you, over the chats, as the GPUI app's
//! (`waiting_on_you`, `waiting_rows`, `waiting_by_conversation` and
//! `waiting_in_team` in `src/ui/app/activity.rs`, `render_waiting` in
//! `src/ui/sidebar.rs`): the mentions, replies and invitations not yet
//! read, each opening its conversation at the message, and the way to
//! everything that has happened. Their count is the number on a team's
//! tile and on the channel it is in; your own space's tile carries it
//! only while the list beside it isn't saying it.

use rune::{El, TextStyle, col, el, icon, row, text};
use anomaly_rune_ui::{Button, ButtonSize, ButtonTone, StatusPill, Tone};
use rune_kit::{ControlSize, ListRow};
use teams_model::AppView;
use teams_model::TeamVm;
use teams_model::activity::{ActivityKind, ActivityVm};

use super::feed::feed_time;
use crate::avatar;
use crate::icons;
use crate::look::{self, Look};
use crate::media::Pic;
use crate::state::{Model, Pane, Teams};

/// How many of them the sidebar lists before "N more".
pub const LISTED: usize = 4;

/// Something waiting on you, as the sidebar lists it over the chats.
#[derive(Clone, Debug, PartialEq)]
pub struct WaitingRow {
    /// The feed row's id, which opening it goes by.
    pub id: String,
    /// "MENTION", "REPLY" or "INVITE"; a mention's is in the link's tone.
    pub kind: &'static str,
    pub hot: bool,
    /// Where it is: the chat or channel, or the meeting.
    pub title: String,
    /// Who said what, on its second line.
    pub line: String,
    pub when: Option<String>,
    pub actor: String,
    pub actor_id: String,
    /// An invitation: a calendar's tile in the picture's place.
    pub meeting: bool,
}

/// Whether a feed row asks something of you: a mention, a reply, an
/// invitation. A reaction asks nothing.
pub fn asks_of_you(a: &ActivityVm) -> bool {
    match &a.kind {
        ActivityKind::Mention { .. } | ActivityKind::Reply => true,
        ActivityKind::App { subtype, .. } => subtype == "privateMeetingCreated",
        _ => false,
    }
}

impl Model {
    /// The unread rows that ask something of you, newest first.
    pub fn waiting_on_you(&self) -> impl Iterator<Item = &ActivityVm> {
        self.activity.rows.iter().filter(|a| !a.read && asks_of_you(a))
    }

    /// How many of them are in conversation `id`: the number on a
    /// channel's row, saying which of the team's channels its tile's
    /// number is in.
    pub fn waiting_in(&self, id: &str) -> usize {
        self.waiting_on_you().filter(|a| a.thread_id == id).count()
    }

    /// How many of them are in a team's channels: the number on its tile.
    pub fn waiting_in_team(&self, team: &TeamVm) -> usize {
        self.waiting_on_you().filter(|a| team.channels.iter().any(|c| c.id == a.thread_id)).count()
    }
}

impl Teams {
    /// Whether the sidebar is listing what waits on you now, under its own
    /// count: your space shown, the sidebar out, and none of a filter's
    /// matches, the calendar's agenda or what is unread beside the
    /// Activity feed in the list's place.
    pub fn waiting_listed(&self) -> bool {
        let m = self.m.read();
        let shell = &self.ui.shell;
        m.sidebar.shown_team(&m.prefs).is_none()
            && !shell.collapsed()
            && shell.filter_text().is_empty()
            && !(shell.view == AppView::Calendar && m.prefs.calendar_agenda_open.unwrap_or(false))
            && shell.view != AppView::Activity
    }

    /// The first `limit` of them as the sidebar's rows, and how many more
    /// there are.
    pub fn waiting_rows(&self, limit: usize) -> (Vec<WaitingRow>, usize) {
        let m = self.m.read();
        let total = m.waiting_on_you().count();
        let me = m.me.name.as_str();
        let today = chrono::Local::now().date_naive();
        let rows = m
            .waiting_on_you()
            .take(limit)
            .map(|a| {
                let invite = matches!(a.kind, ActivityKind::App { .. });
                let (kind, hot) = match a.kind {
                    ActivityKind::Mention { .. } => ("MENTION", true),
                    ActivityKind::Reply => ("REPLY", false),
                    _ => ("INVITE", false),
                };
                let who = a.actor.split_whitespace().next().unwrap_or(&a.actor);
                // ("Mention" has said your name: the words start at what
                // was said to you.)
                let said = a.preview.strip_prefix(me).filter(|_| !me.is_empty()).map(|rest| rest.trim_start_matches([' ', ',', ':', '/'])).filter(|rest| !rest.is_empty()).unwrap_or(&a.preview);
                let place = a.place(m.sidebar.title_of(&a.thread_id));
                let (title, line) = if invite {
                    (a.preview.clone(), format!("{} invited you", a.actor))
                } else if place.eq_ignore_ascii_case(&a.actor) {
                    (a.actor.clone(), said.to_owned())
                } else {
                    (place, format!("{who}: {said}"))
                };
                WaitingRow { id: a.id.clone(), kind, hot, title, line, when: feed_time(a, today), actor: a.actor.clone(), actor_id: self.feed_actor_id(a), meeting: invite }
            })
            .collect();
        (rows, total.saturating_sub(limit))
    }

    /// The faces the section shows: its rows' actors.
    pub(crate) fn waiting_faces(&self) -> Vec<Pic> {
        self.waiting_rows(LISTED).0.into_iter().filter(|w| !w.meeting && !w.actor_id.is_empty()).map(|w| Pic::Avatar(w.actor_id)).collect()
    }
}

/// A count in the accent: what waits, on the section's head and on a
/// channel's row.
pub fn count_pill(count: usize, t: &Look) -> El {
    let label = if count > 99 { "99+".into() } else { count.to_string() };
    StatusPill::new(label).tone(Tone::Accent).compact(true).tabular(true).build(t.paint()).role("status").label(count.to_string()).shrink_by(0.0)
}

/// The section, while something waits and the list under it is your own.
pub fn section(s: &Teams, t: &Look) -> Option<El> {
    if !s.waiting_listed() {
        return None;
    }
    let (rows, more) = s.waiting_rows(LISTED);
    let total = rows.len() + more;
    if total == 0 {
        return None;
    }
    let k = &t.kit;
    let known = s.known_names(Pane::Main);
    let head = row()
        .key("waiting-head")
        .h(28.0)
        .pl(8.0)
        .pr(2.0)
        .gap(6.0)
        .items_center()
        .child(text("Waiting on you").font(look::XSMALL_MEDIUM).color(t.text))
        .child(count_pill(total, t).key("waiting-count"));
    let mut section = col().key("waiting-on-you").role("list").label("Waiting on you").w_full().px(crate::view::PANE_PAD).pb(2.0).child(head);
    for w in rows {
        let picture = if w.meeting {
            el().size(32.0, 32.0).shrink_by(0.0).center().radius(k.radius.md).fill(t.sidebar_item).child(icon(&icons::CALENDAR, 15.0).color(t.secondary))
        } else {
            let face = s.m.read().media.picture(&Pic::Avatar(w.actor_id.clone()));
            el().size(32.0, 32.0).shrink_by(0.0).child(avatar::person(&w.actor, &w.actor_id, face.as_ref(), 32.0))
        };
        // What it is, then where: the name has the first line to itself.
        let kind = text(w.kind).font(TextStyle::new(9.5, 700.0)).color(if w.hot { t.accent_text } else { t.tertiary }).shrink_by(0.0);
        let title = t.name(&w.title).font(look::LABEL_STRONG).color(t.sidebar_text).truncate().grow(1.0).min_w(0.0);
        let title = if t.streamer { title } else { title.help_when_truncated(w.title.as_str()) };
        // Who said what, its time at the end of its line, as a chat row's is.
        let preview = t.scrubbed(&known, &w.line);
        let label = format!("{}: {}, {preview}", w.kind, t.shown(&w.title));
        let line = text(preview.into_owned()).font(look::ROW_PREVIEW).color(t.sidebar_text).truncate().grow(1.0).min_w(0.0);
        let when = w.when.as_ref().map(|when| text(when).font(look::AGE).color(t.tertiary).shrink_by(0.0));
        let words = col()
            .w_full()
            .min_w(0.0)
            .child(row().min_w(0.0).gap(5.0).items_center().child(kind).child(title))
            .child(row().min_w(0.0).gap(6.0).items_center().child(line).children(when));
        let id = w.id.clone();
        section = section.child(
            ListRow::new(label)
                .key(format!("waiting-{}", w.id))
                .control_size(ControlSize::Small)
                .leading(picture)
                .title_with(move |_, _| words)
                .on_press(move |s: &mut Teams, tx: &mut rune::Tx| s.open_activity(&id, tx))
                .build(k),
        );
    }
    if more > 0 {
        // The rest are in Activity, with everything that has happened.
        section = section.child(
            Button::new(format!("{more} more"))
                .tone(ButtonTone::GhostMuted)
                .size(ButtonSize::Small)
                .on_press(|s: &mut Teams, tx: &mut rune::Tx| {
                    tx.instant();
                    s.view_button(AppView::Activity);
                })
                .label(format!("{more} more waiting on you")).build(t.paint()).key("waiting-more").w_full(),
        );
    }
    Some(section)
}
