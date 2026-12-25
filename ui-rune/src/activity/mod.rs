//! The Activity view, as the GPUI app's (`src/ui/app/activity.rs`,
//! `follow.rs`): the feed of mentions, reactions and replies aimed at us
//! (`48:notifications`, with the mentions feed's own marks beside it), the
//! followed threads with unread replies (`48:threads`), the unread chats
//! the bell's dot counts, what of it is waiting on you, which the sidebar
//! lists over the chats (`waiting.rs`), and the sidebar's stack of
//! meetings about to start (`stack.rs`). The rows are teams-model's
//! (`teams_model::activity`); this is when they are asked for, what
//! opening one does, and the read marks.
//!
//! The feed is read at the network's start, on a push to it, every five
//! minutes, and whenever the view opens. Opening a row goes where it
//! points: the message in its chat, a post in its channel (a reply's
//! thread open beside it), a meeting notice to the calendar.
//!
//! Every read mark is a change on the service, through the write gate.
//! One the user asks for (a card's dismiss, Mark all as read) that this
//! copy may not make is held, the notice saying so; one that goes with
//! something else (a row opened, a message read where the activity
//! happened, the feed's horizon as the view opens) isn't asked for at
//! all, and the row stays unread as the service still has it.

mod feed;
mod stack;
mod view;
mod waiting;

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use rune::Tx;
use teams_core::api::models::{Message, MessagesPage};
use teams_core::api::{Change, TeamsClient};
use teams_model::activity::{
    ActivityVm, FEED_CONV, FollowedThread, MENTIONS_CONV, MentionRow, Opens, THREADS_CONV, build_activity_list, build_mention_rows,
    fold_activity, fold_followed, fold_mention_rows, followed_threads,
};
use teams_model::sidebar::SidebarTree;
use teams_model::{AppView, ChatVm, SideRow};

pub use feed::{FEED_MAX_W, FeedItem};
pub use stack::stack;
pub use view::{mark_all, view};
pub use waiting::{WaitingRow, count_pill as waiting_count, section as waiting};

use crate::state::{Pane, Teams};
use crate::sync::Fetch;

/// The followed threads are asked for again after this long, in seconds.
const FOLLOWED_EVERY: f64 = 5.0 * 60.0;
/// How many of a feed's rows are asked for, as the official client asks.
const FEED_PAGE: u32 = 200;
/// How often the poll reads the feed, in its 3 s ticks (five minutes), in
/// case a push for it was missed.
pub const FEED_TICKS: u64 = 100;

/// How often the feeds are read whole. In between only what changed is
/// asked for, as an open chat's page is.
const FEED_WHOLE_EVERY: Duration = Duration::from_secs(30 * 60);

/// Each feed's `syncState`, once it was read whole.
#[derive(Clone, Default)]
struct Cursors {
    feed: Option<String>,
    mentions: Option<String>,
    threads: Option<String>,
}

/// A feed as the service gave it.
pub enum FeedPage {
    /// Its newest page.
    Whole(MessagesPage),
    /// What changed since its cursor.
    Changed(MessagesPage),
}

impl FeedPage {
    /// What changed on feed `conv` since `cursor`; all of it without one, or
    /// with one the service won't take.
    async fn read(client: &TeamsClient, conv: &str, cursor: Option<String>) -> anyhow::Result<FeedPage> {
        if let Some(cursor) = cursor {
            match client.get_messages_delta(&cursor).await {
                Err(e) if !teams_core::api::client::transient_chat_read(&e) => log::info!("{conv}: its cursor was refused, reading it whole: {e:#}"),
                page => return page.map(FeedPage::Changed),
            }
        }
        client.get_messages_page(conv, FEED_PAGE).await.map(FeedPage::Whole)
    }

    fn page(&self) -> &MessagesPage {
        match self {
            FeedPage::Whole(page) | FeedPage::Changed(page) => page,
        }
    }

    fn unchanged(&self) -> bool {
        matches!(self, FeedPage::Changed(page) if page.messages.is_empty())
    }
}

/// What the window knows of the activity feeds.
#[derive(Default)]
pub struct ActivityModel {
    /// The feed's rows, newest first.
    pub rows: Vec<ActivityVm>,
    /// The feed's load.
    pub fetch: Fetch,
    /// The rows read here, by id, and when each happened then: a feed asked
    /// for before the mark went still has them unread.
    pub read_here: HashMap<String, i64>,
    cursors: Cursors,
    /// When the feeds are next read whole.
    whole_due: Option<Instant>,
    /// Bumped whenever the rows are listed afresh, so the list knows its
    /// keys may have changed.
    pub rev: u64,
    /// The mentions feed's rows by the message each is about.
    pub mentions: HashMap<(String, String), MentionRow>,
    /// The threads we follow.
    pub followed: Vec<FollowedThread>,
    /// When the followed threads were last asked for, on the poll clock.
    pub followed_at: Option<f64>,
}

/// The Activity view's own state, and the sidebar stack's.
#[derive(Default)]
pub struct ActivityUi {
    /// The stack is fanned out: the pointer is over it.
    pub stack_open: bool,
    /// The card under the pointer, whose dismiss shows.
    pub hovered_card: Option<String>,
    /// The runs of one person's reactions opened into their rows, by the
    /// id of each run's first row.
    pub runs_open: HashSet<String>,
}

/// Whether a read mark was asked for by the user, or goes with something
/// else they did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asked {
    /// A card's dismiss: held with a notice when this copy may not make it.
    ByUser,
    /// A row opened, a message read: not asked for when this copy may not
    /// make it, quietly.
    Implied,
}

impl Teams {
    /// The view just opened (the GPUI app's `show_activity`): the feed and
    /// the followed threads are read afresh, the feed's horizon moving to
    /// its newest row once the feed lands, as the official client's does.
    pub(crate) fn activity_shown(&mut self) {
        self.load_activity();
        self.refresh_followed_threads();
    }

    /// Read the feed and the mentions feed (the page the official client
    /// asks for at its start). One at a time; asked again meanwhile, it
    /// goes again once the one on its way lands.
    pub fn load_activity(&mut self) {
        let cursors = {
            let activity = &mut self.m.write_here().activity;
            if !activity.fetch.ask() {
                return;
            }
            if activity.whole_due.is_none_or(|due| Instant::now() >= due) {
                activity.cursors = Cursors::default();
            }
            activity.cursors.clone()
        };
        let sent = self.svc.spawn(
            |client| async move {
                futures::join!(FeedPage::read(&client, FEED_CONV, cursors.feed), FeedPage::read(&client, MENTIONS_CONV, cursors.mentions))
            },
            |s: &mut Teams, (feed, mentions), _| s.on_feeds(feed, mentions),
        );
        if sent {
            self.m.write_here().activity.fetch = Fetch::Busy;
        }
    }

    /// Both feeds whole, as fixtures have them.
    pub fn on_activity(&mut self, result: anyhow::Result<(Vec<Message>, Vec<Message>)>) -> bool {
        let whole = |messages| FeedPage::Whole(MessagesPage { messages, sync_state: None, backward_link: None });
        match result {
            Ok((feed, mentions)) => self.on_feeds(Ok(whole(feed)), Ok(whole(mentions))),
            Err(e) => self.on_feeds(Err(e), Ok(whole(Vec::new()))),
        }
    }

    /// The feed and the mentions feed came (or why not): the feed's rows,
    /// newest first. An activity in a conversation open here was seen
    /// where it happened, and is marked read (where this copy may).
    /// Returns whether anything drawn changed.
    pub fn on_feeds(&mut self, feed: anyhow::Result<FeedPage>, mentions: anyhow::Result<FeedPage>) -> bool {
        let again = self.m.write_here().activity.fetch.landed();
        let mut mentioned = false;
        match mentions {
            Ok(page) => {
                let sync = page.page().sync_state.clone();
                mentioned = !page.page().messages.is_empty();
                if mentioned {
                    let rows = &mut self.m.write().activity.mentions;
                    match &page {
                        FeedPage::Whole(page) => *rows = build_mention_rows(&page.messages),
                        FeedPage::Changed(page) => fold_mention_rows(rows, &page.messages),
                    }
                }
                if sync.is_some() {
                    self.m.write_here().activity.cursors.mentions = sync;
                }
            }
            Err(e) => log::warn!("mentions feed not read (its rows' marks keep what they had): {e:#}"),
        }
        if let Ok(page) = &feed {
            let activity = &mut self.m.write_here().activity;
            if let Some(sync) = page.page().sync_state.clone() {
                activity.cursors.feed = Some(sync);
            }
            if matches!(page, FeedPage::Whole(_)) {
                activity.whole_due = Some(Instant::now() + FEED_WHOLE_EVERY);
            }
        }
        let mut redraw = mentioned;
        match feed {
            Ok(page) => {
                // Most reads change no row: a push the rows already show, or
                // the poll.
                let changed = !page.unchanged();
                if changed {
                    let notices = |rows: &[ActivityVm]| -> Vec<String> { rows.iter().filter(|a| a.meeting.is_some()).map(|a| a.id.clone()).collect() };
                    let before = notices(&self.m.read().activity.rows);
                    {
                        let activity = &mut self.m.write().activity;
                        match page {
                            FeedPage::Whole(page) => activity.rows = build_activity_list(page.messages),
                            FeedPage::Changed(page) => fold_activity(&mut activity.rows, &page.messages, FEED_PAGE as usize),
                        }
                        for a in &mut activity.rows {
                            a.read |= activity.read_here.get(&a.id).is_some_and(|at| *at >= a.when_ms);
                        }
                        activity.rev += 1;
                    }
                    log::info!("activity: {} rows, {} unread", self.m.read().activity.rows.len(), self.activity_unread());
                    // A Calendar notice that wasn't there before: what is held
                    // is dropped and the grid fetched again, so the invite it
                    // is about is drawn without a week's walk away and back.
                    if !before.is_empty() && notices(&self.m.read().activity.rows).iter().any(|id| !before.contains(id)) {
                        self.calendar_changed();
                    }
                }
                if self.ui.shell.view == AppView::Activity {
                    self.touch_activity_horizon();
                }
                let seen: Vec<String> = self.m.read().activity.rows.iter()
                    .filter(|a| !a.read && self.showing_activity_message(a)).map(|a| a.id.clone()).collect();
                redraw |= changed || !seen.is_empty();
                for id in seen {
                    self.mark_activity_read(&id, Asked::Implied);
                }
                if redraw && self.m.read().sidebar.in_activity() {
                    self.refresh_sidebar();
                }
                if changed {
                    // The faces of what waits on you; the view's come as its
                    // rows show.
                    self.show_activity_faces(Vec::new());
                }
            }
            Err(e) => log::warn!("activity feed not read (the view keeps what it showed): {e:#}"),
        }
        if again {
            self.load_activity();
        }
        redraw
    }

    /// The feed's consumption horizon at its newest row, as the official
    /// client sets it when Activity opens: a change that goes with opening
    /// the view, so not asked for where this copy may not make it.
    fn touch_activity_horizon(&mut self) {
        let Some((id, reference)) = teams_model::activity::newest(&self.m.read().activity.rows).map(|n| (n.id.clone(), n.horizon_ref.clone())) else { return };
        if !self.svc.permits(Change::Other) {
            log::debug!("activity horizon: not moved (this copy doesn't change the service)");
            return;
        }
        self.svc.spawn(
            move |client| async move { client.set_activity_horizon(&id, &reference).await },
            |_: &mut Teams, result, _| {
                if let Err(e) = result {
                    log::debug!("activity horizon: {e:#}");
                }
                false
            },
        );
    }

    /// The feed's unread rows.
    pub fn activity_unread(&self) -> usize {
        teams_model::activity::unread_count(&self.m.read().activity.rows)
    }

    /// Mark row `id` read, here and on the service (the official client
    /// does when a row is opened; a card's dismiss does the same), and the
    /// mentions feed's row about the same message with it. Whether it was
    /// marked: not where this copy may not make the change, which is held
    /// with a notice when `asked` by the user.
    pub fn mark_activity_read(&mut self, id: &str, asked: Asked) -> bool {
        let Some((read, mention)) = self
            .m
            .read()
            .activity
            .rows
            .iter()
            .find(|a| a.id == id)
            .map(|a| (a.read, matches!(a.kind, teams_model::activity::ActivityKind::Mention { .. }).then(|| (a.thread_id.clone(), a.message_id.clone()))))
        else {
            return false;
        };
        if read {
            return false;
        }
        if !self.may_mark(FEED_CONV, "Marking an activity read", asked) {
            return false;
        }
        {
            let activity = &mut self.m.write().activity;
            if let Some(a) = activity.rows.iter_mut().find(|a| a.id == id) {
                a.read = true;
                activity.read_here.insert(a.id.clone(), a.when_ms);
            }
        }
        let row = id.to_owned();
        self.svc.spawn(
            move |client| async move { client.mark_activity_read(&row).await.map_err(|e| (row, e)) },
            |s: &mut Teams, result, _| {
                let Err((id, e)) = result else { return false };
                log::warn!("marking activity {id} read: {e:#}");
                {
                    let activity = &mut s.m.write().activity;
                    activity.read_here.remove(&id);
                    if let Some(a) = activity.rows.iter_mut().find(|a| a.id == id) {
                        a.read = false;
                    }
                }
                if s.m.read().sidebar.in_activity() {
                    s.refresh_sidebar();
                }
                true
            },
        );
        if let Some((thread, Some(message))) = mention {
            self.mark_mention_row_read(&thread, &message);
        }
        #[cfg(target_arch = "wasm32")]
        if !self.svc.online() {
            self.sync_sample_read_marks();
        }
        if self.m.read().sidebar.in_activity() {
            self.refresh_sidebar();
        }
        true
    }

    /// Whether a mark on feed `feed` may go. One the user asked for goes
    /// through the notice's gate: held with a notice where this copy may
    /// not make it (offline, or an observer). One implied goes where the
    /// client would take it (offline, as `Services::offline_mode` judges),
    /// else isn't asked for, quietly.
    fn may_mark(&mut self, feed: &str, what: &'static str, asked: Asked) -> bool {
        if cfg!(target_arch = "wasm32") && !self.svc.online() {
            return true;
        }
        match asked {
            Asked::ByUser => match self.held(Change::Message(feed)) {
                None => true,
                Some(why) => {
                    self.hold(what, why);
                    false
                }
            },
            Asked::Implied => {
                let may = self.svc.permits(Change::Message(feed));
                if !may {
                    log::debug!("{what}: not asked for (this copy doesn't change the service)");
                }
                may
            }
        }
    }

    /// The mentions feed's row about `message` in `thread` read, here and
    /// on the service.
    fn mark_mention_row_read(&mut self, thread: &str, message: &str) {
        let id = {
            let mut m = self.m.write();
            let Some(row) = m.activity.mentions.get_mut(&(thread.to_owned(), message.to_owned())) else { return };
            if row.read {
                return;
            }
            row.read = true;
            row.id.clone()
        };
        self.svc.spawn(
            move |client| async move { client.mark_feed_read(MENTIONS_CONV, &id).await.map_err(|e| (id, e)) },
            |_: &mut Teams, result, _| {
                if let Err((id, e)) = result {
                    log::warn!("marking mention row {id} read: {e:#}");
                }
                false
            },
        );
    }

    /// A channel's posts do not show the replies behind their pills.
    fn showing_activity_message(&self, activity: &ActivityVm) -> bool {
        let panes = self.panes_showing(&activity.thread_id);
        if !activity.in_channel() {
            return !panes.is_empty();
        }
        let Some(id) = &activity.message_id else { return false };
        let model = self.m.read();
        panes.into_iter().filter(|&pane| self.transcript_drawn(pane))
            .filter_map(|pane| model.panes[pane.ix()].conv.as_ref())
            .any(|conv| conv.messages().iter().any(|message| &message.id == id))
    }

    /// The activities about messages up to `newest` that reading `conv` (a
    /// chat, a channel's posts, or a channel thread) has shown, marked read
    /// (the GPUI app's `activity_read_in`).
    pub(crate) fn activity_read_in(&mut self, conv: &str, newest: i64) {
        let seen: Vec<String> = self.m.read().activity.rows.iter()
            .filter(|a| !a.read && a.seen_reading(conv, newest) && (!a.in_channel() || self.showing_activity_message(a)))
            .map(|a| a.id.clone()).collect();
        for id in seen {
            self.mark_activity_read(&id, Asked::Implied);
        }
    }

    /// The top bar's "Mark all as read", as the official client's: every
    /// row's mark and the mentions feed's, then the feed's bookmark and
    /// horizon. A change the user asked for: held with a notice where this
    /// copy may not make it, nothing marked here either.
    pub fn mark_all_activity_read(&mut self) {
        let unread: Vec<String> = self.m.read().activity.rows.iter().filter(|a| !a.read).map(|a| a.id.clone()).collect();
        let unread_mentions: Vec<String> = self.m.read().activity.mentions.values().filter(|r| !r.read).map(|r| r.id.clone()).collect();
        let newest = teams_model::activity::newest(&self.m.read().activity.rows).map(|a| (a.id.clone(), a.horizon_ref.clone()));
        let went = (cfg!(target_arch = "wasm32") && !self.svc.online()) || self.write(
            "Marking all activity read",
            Change::Other,
            move |client| async move {
                for id in unread {
                    if let Err(e) = client.mark_activity_read(&id).await {
                        log::warn!("marking activity {id} read: {e:#}");
                    }
                }
                for id in unread_mentions {
                    if let Err(e) = client.mark_feed_read(MENTIONS_CONV, &id).await {
                        log::warn!("marking mention row {id} read: {e:#}");
                    }
                }
                if let Err(e) = client.mark_unread(FEED_CONV).await {
                    log::debug!("activity bookmark: {e:#}");
                }
                match newest {
                    Some((id, reference)) => client.set_activity_horizon(&id, &reference).await,
                    None => Ok(()),
                }
            },
            |_: &mut Teams, _, _| true,
        );
        if went {
            {
                let activity = &mut self.m.write().activity;
                for a in activity.rows.iter_mut() {
                    a.read = true;
                    activity.read_here.insert(a.id.clone(), a.when_ms);
                }
            }
            for r in self.m.write().activity.mentions.values_mut() {
                r.read = true;
            }
            #[cfg(target_arch = "wasm32")]
            if !self.svc.online() {
                self.sync_sample_read_marks();
            }
            if self.m.read().sidebar.in_activity() {
                self.refresh_sidebar();
            }
        }
    }

    /// The unread sidebar groups notifications by channel. Follow a single
    /// target, but leave the channel overview when several posts need attention.
    pub(crate) fn open_unread_channel(&mut self, channel: &str, tx: &mut Tx) -> bool {
        enum Target {
            Activity(String),
            Followed(String),
            Latest(String),
        }
        let target = {
            let model = self.m.read();
            let mut waiting = model.waiting_on_you().filter(|a| a.thread_id == channel);
            let mut followed = model.activity.followed.iter().filter(|f| f.unread && f.channel_id == channel && !f.root_id.is_empty());
            if let Some(first) = waiting.next() {
                let root = first.reply_chain_id.as_ref().or(first.message_id.as_ref());
                if waiting.any(|a| a.reply_chain_id.as_ref().or(a.message_id.as_ref()) != root)
                    || followed.any(|f| Some(&f.root_id) != root)
                {
                    return false;
                }
                Target::Activity(first.id.clone())
            } else if let Some(first) = followed.next() {
                if followed.next().is_some() {
                    return false;
                }
                Target::Followed(first.feed_id.clone())
            } else {
                let Some(id) = model.sidebar.find(channel).filter(|c| c.unread).and_then(|c| c.last_id.clone()) else { return false };
                Target::Latest(id)
            }
        };
        match target {
            Target::Activity(id) => self.open_activity(&id, tx),
            Target::Followed(id) => self.open_followed(&id, tx),
            Target::Latest(id) => {
                self.open_from_sidebar(channel, tx);
                self.jump_to_unread_channel_message(id);
                self.advance_jumps(tx);
            }
        }
        true
    }

    /// A feed row (or a stack card) opened: it is read, and the view goes
    /// where it points (the GPUI app's `open_activity`).
    pub fn open_activity(&mut self, id: &str, tx: &mut Tx) {
        let Some(a) = self.m.read().activity.rows.iter().find(|a| a.id == id).cloned() else { return };
        self.mark_activity_read(id, Asked::Implied);
        match a.opens() {
            Opens::Meeting(meeting) => self.open_meeting_notice(meeting),
            Opens::Nowhere => {}
            Opens::Message { conv, jump, thread } => {
                let title = self.activity_place(&a);
                self.show_chat_titled(&conv, Some(title), tx);
                // A reply inside a channel post's thread: that thread too,
                // sliding open.
                if let Some(root) = thread {
                    let was_open = self.thread_open();
                    self.open_thread(&root);
                    self.thread_slides_open(was_open, tx);
                    if let Some(reply) = a.message_id {
                        self.jump_to_message(Pane::Thread, &reply);
                    }
                }
                if let Some(id) = jump {
                    self.jump_to_message(Pane::Main, &id);
                    self.advance_jumps(tx);
                }
            }
        }
    }

    /// Where an activity happened, as its row words it.
    pub fn activity_place(&self, a: &ActivityVm) -> String {
        let place = a.place(self.m.read().sidebar.title_of(&a.thread_id));
        // A chat's title or a topic is a name in streamer mode; "a chat"
        // and "a channel" aren't.
        match self.m.read().prefs.streamer_mode && !matches!(place.as_str(), "a chat" | "a channel") {
            true => teams_model::streamer::scramble(&place),
            false => place,
        }
    }

    /// How row `a` reads after its actor's name, and its reaction's key.
    pub fn activity_verb(&self, a: &ActivityVm) -> (String, Option<String>) {
        let one_on_one = self.m.read().sidebar.find(&a.thread_id).is_some_and(|c| c.user_id.is_some());
        a.verb(one_on_one, &self.activity_place(a))
    }

    /// Read the followed threads, no more than every five minutes: one
    /// request, as the official client makes when the view opens.
    pub fn refresh_followed_threads(&mut self) {
        let now = self.ui.clock.now();
        if self.m.read().activity.followed_at.is_some_and(|at| now - at < FOLLOWED_EVERY) {
            return;
        }
        self.load_followed_threads();
    }

    pub fn load_followed_threads(&mut self) {
        let now = self.ui.clock.now();
        let cursor = self.m.read().activity.cursors.threads.clone();
        let sent = self.svc.spawn(|client| async move { FeedPage::read(&client, THREADS_CONV, cursor).await }, |s: &mut Teams, result, _| s.on_followed_page(result));
        if sent {
            self.m.write().activity.followed_at = Some(now);
        }
    }

    /// The followed threads' stream whole, as fixtures have it.
    pub fn on_followed(&mut self, result: anyhow::Result<Vec<Message>>) -> bool {
        self.on_followed_page(result.map(|messages| FeedPage::Whole(MessagesPage { messages, sync_state: None, backward_link: None })))
    }

    /// The followed threads' stream came (or why not). Returns whether a
    /// thread changed.
    pub fn on_followed_page(&mut self, result: anyhow::Result<FeedPage>) -> bool {
        let page = match result {
            Ok(page) => page,
            Err(e) => {
                log::warn!("followed threads not read (the list keeps what it showed): {e:#}");
                return false;
            }
        };
        if let Some(sync) = page.page().sync_state.clone() {
            self.m.write_here().activity.cursors.threads = Some(sync);
        }
        if page.unchanged() {
            return false;
        }
        {
            let mut g = self.m.write();
            let m = &mut *g;
            let title = |id: &str| m.sidebar.title_of(id).map(str::to_owned);
            match page {
                FeedPage::Whole(page) => m.activity.followed = followed_threads(page.messages, &title),
                FeedPage::Changed(page) => fold_followed(&mut m.activity.followed, page.messages, &title),
            }
        }
        self.refresh_sidebar();
        true
    }

    /// A followed thread opened from the list: its row is read (where this
    /// copy may), and the channel opens on its post with the thread beside
    /// it.
    pub fn open_followed(&mut self, feed_id: &str, tx: &mut Tx) {
        let Some(f) = self.m.read().activity.followed.iter().find(|f| f.feed_id == feed_id).cloned() else { return };
        if f.unread && self.may_mark(THREADS_CONV, "Marking a followed thread read", Asked::Implied) {
            if let Some(row) = self.m.write().activity.followed.iter_mut().find(|r| r.feed_id == feed_id) {
                row.unread = false;
            }
            let id = feed_id.to_owned();
            self.svc.spawn(
                move |client| async move { client.set_message_property(THREADS_CONV, &id, "isread", serde_json::Value::from("true")).await },
                |_: &mut Teams, result, _| {
                    if let Err(e) = result {
                        log::debug!("followed thread read mark: {e:#}");
                    }
                    false
                },
            );
        }
        self.show_chat_titled(&f.channel_id, Some(f.channel_name.clone()), tx);
        self.jump_to_message(Pane::Main, &f.root_id);
        self.advance_jumps(tx);
        let was_open = self.thread_open();
        self.open_thread(&f.root_id);
        self.thread_slides_open(was_open, tx);
    }

    /// The unread chats the bell's dot counts, newest first
    /// (teams-model's `SidebarTree::unread_chats`, a mute set here leaving
    /// one out as the sidebar draws it muted).
    pub fn unread_chats(&self) -> Vec<ChatVm> {
        self.m.read().unread_chats(self.ui.recent_shown).into_iter().cloned().collect()
    }

    /// What the bell's dot and the launcher's badge count: the unread
    /// chats, activities and followed threads.
    pub fn unread_badge_count(&self) -> u64 {
        let m = self.m.read();
        teams_model::activity::badge_count(m.unread_chats(self.ui.recent_shown).len(), &m.activity.rows, &m.activity.followed)
    }

    /// The unread followed threads, as the Activity view lists them.
    pub fn unread_followed(&self) -> Vec<FollowedThread> {
        self.m.read().activity.followed.iter().filter(|f| f.unread).cloned().collect()
    }
}

impl crate::state::Model {
    pub(crate) fn activity_sidebar_rows(&self, recent_shown: usize, now_ms: i64) -> Vec<SideRow> {
        let waiting: HashSet<&str> = self.waiting_on_you().map(|a| a.thread_id.as_str()).collect();
        let now = now_ms / 1_000;
        let listed = |chat: &ChatVm| {
            (chat.unread && !chat.muted && !self.prefs.muted_at(&chat.id, now)) || waiting.contains(chat.id.as_str())
        };
        let sidebar = &self.sidebar;
        let mut seen = HashSet::new();
        let mut chats: Vec<_> = sidebar.folders.iter().flat_map(|folder| &folder.chats).chain(sidebar.recent.iter().take(recent_shown))
            .filter(|chat| listed(chat) && seen.insert(chat.id.as_str())).collect();
        chats.sort_by(|a, b| b.last_time.cmp(&a.last_time));
        let mut rows: Vec<_> = chats.into_iter().cloned().map(SideRow::Conv).collect();
        for team in &sidebar.teams {
            if self.prefs.muted_at(&crate::prefs::Prefs::team_key(&team.id), now) {
                continue;
            }
            let channels: Vec<_> = team.channels.iter().filter(|channel| {
                listed(channel) || self.activity.followed.iter().any(|thread| thread.unread && thread.channel_id == channel.id && !thread.root_id.is_empty())
            }).collect();
            if channels.is_empty() {
                continue;
            }
            let key = format!("__unread_{}", team.id);
            let expanded = sidebar.expanded.get(&key).copied().unwrap_or(true);
            rows.push(SideRow::Section { key, label: team.name.clone(), expanded });
            if expanded {
                rows.extend(channels.into_iter().cloned().map(SideRow::Channel));
            }
        }
        rows
    }

    /// The unread chats the bell's dot counts, newest first, with Recent
    /// listing `recent_shown` of its chats.
    pub fn unread_chats(&self, recent_shown: usize) -> Vec<&ChatVm> {
        let sidebar = &self.sidebar;
        let prefs = &self.prefs;
        let now = chrono::Utc::now().timestamp();
        let muted = |id: &str| {
            !prefs.mutes.is_empty()
                && (prefs.muted_at(id, now) || sidebar.team_of(id).is_some_and(|team| prefs.muted_at(&crate::prefs::Prefs::team_key(team), now)))
        };
        let tree = SidebarTree {
            folders: &sidebar.folders,
            recent: &sidebar.recent,
            teams: &sidebar.teams,
            expanded: &sidebar.expanded,
            recent_shown,
            filter: "",
        };
        tree.unread_chats(&muted)
    }
}
