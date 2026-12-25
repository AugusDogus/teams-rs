//! A channel post's thread, as the GPUI app's (`src/ui/app/threads.rs`,
//! `pane.rs`'s `set_open_thread`, `follow.rs`): the panel beside the
//! channel holding the chain's own conversation (`<channel>;messageid=<root>`)
//! in the thread pane, which the service serves and takes replies on like
//! any other, so the panel is a transcript and a composer like every
//! chat's, under a header with Follow and a close. The "N replies" pill
//! under a post and Reply on a post open it; Escape closes it last of
//! Escape's steps; the channel opening another conversation closes it.
//! Its left edge drags it between teams-model's limits (`SidePanel::Thread`),
//! never so wide the channel beside it is narrower than 400 pt; a window
//! too narrow for both gives the thread the whole area, over the channel's
//! transcript, which stays laid out under it (as the channel's Files tab
//! leaves it) so it is where the reader left it once the thread closes,
//! and a jump in it lands there. The width starts
//! at prefs.json's and is kept when a drag ends, as a setting is
//! (`Teams::prefs_changed`: the live copy saves it, an observer doesn't).
//!
//! Following a thread is a change on the service, through the write gate
//! (an observer's is held, the notice saying so); opening a followed
//! thread marks its replies read there, which an observer leaves alone.

use rune::{Cursor, Drag, El, Phase, Tx, col, el, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant};
use teams_core::api::Change;
use teams_model::AppView;
use teams_model::resize::SidePanel;

use crate::chrome;
use crate::look::Look;
use crate::state::{History, Pane, Teams};
use crate::transcript;

/// The narrowest the channel's transcript is drawn beside the thread
/// panel: room for the composer's buttons and a line of text (the GPUI
/// app's `MAIN_BESIDE_THREAD_MIN_W`).
pub const MAIN_BESIDE_THREAD_MIN_W: f32 = 400.0;


/// The thread conversation of post `root` in `channel`.
pub fn thread_conv(channel: &str, root: &str) -> String {
    format!("{channel};messageid={root}")
}

/// The panel's width at rest: prefs.json's, within the panel's limits.
pub fn resting_width(prefs_w: f32) -> f32 {
    let (lo, hi) = SidePanel::Thread.bounds();
    prefs_w.clamp(lo, hi)
}

/// Whether the thread takes the whole chat area `area_w` wide: too narrow
/// for the panel `panel_w` wide and a usable transcript beside it (the
/// GPUI app's `thread_takes_the_area`).
pub fn takes_the_area(area_w: f32, panel_w: f32) -> bool {
    area_w > 0.0 && area_w - panel_w < MAIN_BESIDE_THREAD_MIN_W
}

impl Teams {
    /// The root of the thread open beside the channel, if one is.
    pub fn thread_root(&self) -> Option<String> {
        self.open_id(Pane::Thread)?.split_once(";messageid=").map(|(_, root)| root.to_owned())
    }

    /// Whether the thread panel is open.
    pub fn thread_open(&self) -> bool {
        self.open_id(Pane::Thread).is_some()
    }

    /// Whether `pane`'s transcript is drawn: the chat view's, not under
    /// the channel's Files tab or the settings page; the channel's not
    /// under a thread taking the whole area; the thread's while one is
    /// open; a call's chat while its panel is open beside the stage.
    pub fn transcript_drawn(&self, pane: Pane) -> bool {
        // The meeting window draws a call's chat, and nothing else.
        if pane == Pane::Meeting || self.m.win() != crate::host::Win::Main {
            return pane == Pane::Meeting && self.call_chat_shown();
        }
        if self.ui.shell.view != AppView::Chat || self.ui.settings.page.is_some() || self.ui.files.is_some() {
            return false;
        }
        match pane {
            Pane::Main => !(self.thread_open() && takes_the_area(self.ui.chat_area_w, self.ui.thread_w)),
            Pane::Thread => self.thread_root().is_some(),
            Pane::Meeting => self.call_chat_shown(),
            Pane::Forward => self.ui.forward.is_some(),
        }
    }

    /// Open the thread of post `root` of the channel open in the main pane
    /// in the panel beside it (the GPUI app's `set_open_thread(Some)`): its
    /// cached messages at once, then its newest page, its composer taking
    /// the keyboard. Only a channel's posts have threads (their messages
    /// name their root), so that is what `root` is one of.
    pub fn open_thread(&mut self, root: &str) {
        let Some(channel) = self.open_id(Pane::Main) else { return };
        let conv = thread_conv(&channel, root);
        self.composer_mut(Pane::Main).edit.focused = false;
        self.focus_composer(Pane::Thread);
        if self.open_id(Pane::Thread).as_deref() != Some(conv.as_str()) {
            self.open(Pane::Thread, &conv, Some("Thread".to_owned()));
            self.load_messages(Pane::Thread, false);
        }
        #[cfg(target_arch = "wasm32")]
        if !self.svc.online() {
            // The demo has the entire thread immediately, with no page arrival
            // or service push to clear Activity and rebuild the sidebar later.
            self.ui.files = None;
            self.mark_open_read(Pane::Thread);
            self.mark_thread_read_if_followed(root);
            self.refresh_sidebar();
        }
    }

    // The channel can have the post and replies even if this thread was
    // never opened on its own. The panel shows them as ordinary messages.
    pub(crate) fn offline_thread_history(&self, id: &str) -> History {
        let model = self.m.read();
        let Some(channel) = &model.panes[Pane::Main.ix()].conv else { return History::NotCached };
        let Some(root) = id.strip_prefix(&channel.id).and_then(|suffix| suffix.strip_prefix(";messageid=")) else { return History::NotCached };
        let Some(post) = channel.messages().iter().find(|row| row.id == root) else { return History::NotCached };
        let replies = channel.threads.get(root).into_iter().flatten();
        let mut rows: Vec<_> = std::iter::once(post).chain(replies).cloned().collect();
        for row in &mut rows {
            row.thread_root = None;
        }
        History::Known(rows)
    }

    /// The "N replies" pill under post `root`: its thread opens, landing
    /// at its newest reply, and when we follow it, its replies are read
    /// (the GPUI app's pill).
    pub fn open_thread_from_pill(&mut self, root: &str, tx: &mut Tx) {
        let was_open = self.thread_open();
        self.open_thread(root);
        self.thread_slides_open(was_open, tx);
        self.list_to_end_now(crate::scrollbar::Surface::Transcript(Pane::Thread), tx);
        #[cfg(not(target_arch = "wasm32"))]
        self.mark_thread_read_if_followed(root);
    }

    /// A press that may have opened the panel (shut before it, `was_open`
    /// false): it slides open as the sidebar does, the channel narrowing
    /// beside it, on the kit's disclosure spring, the sidebar pane's (the
    /// GPUI app's `thread_slide`; another thread taking an open panel's
    /// place doesn't slide). The spinner's timer for the thread's load is
    /// asked for, as the slide may be over at once.
    pub fn thread_slides_open(&self, was_open: bool, tx: &mut Tx) {
        if !was_open && self.thread_open() {
            tx.animated();
            tx.motion(crate::look::Look::current().kit.motion.disclosure);
        }
        self.wake_for_timers(tx);
    }

    /// Close the thread panel (the GPUI app's `set_open_thread(None)`): its
    /// composer's text goes to the drafts and what it staged is kept for
    /// the thread, as any chat left; the channel's box takes the keyboard
    /// back when the thread's had it.
    pub fn close_thread(&mut self) {
        if !self.thread_open() {
            return;
        }
        self.ui.autoscroll = None;
        let had_keyboard = self.composer(Pane::Thread).edit.focused;
        self.stash_composer(Pane::Thread);
        {
            let p = &mut self.m.write().panes[Pane::Thread.ix()];
            p.conv = None;
            p.rev += 1;
        }
        let c = self.composer_mut(Pane::Thread);
        c.set_text("");
        c.edit.focused = false;
        c.picker = None;
        c.note = None;
        self.ui.reacts.hover[Pane::Thread.ix()] = None;
        self.ui.transcript.jumps[Pane::Thread.ix()] = None;
        // Its animations stop with the poll (nothing draws it now), and the
        // next thread's rows are its own.
        self.ui.transcript.rows[Pane::Thread.ix()] = 0..0;
        if had_keyboard {
            self.return_keyboard();
        }
    }

    /// The main pane is leaving its conversation for another: the thread
    /// panel and the Files tab go with the channel (the GPUI app's
    /// `select_conversation`).
    pub(crate) fn main_conv_left(&mut self) {
        self.close_thread();
        self.ui.files = None;
    }

    /// A channel's posts landed: a thread whose post isn't among them
    /// closes, unless a jump is still looking for that post (an older one,
    /// opened from the activity feed), as the GPUI app's
    /// `load_channel_posts`.
    pub(crate) fn thread_after_posts(&mut self) {
        let Some(root) = self.thread_root() else { return };
        let sought = self.ui.transcript.jumps[Pane::Main.ix()].as_ref().is_some_and(|j| j.id == root);
        let listed = self.m.read().panes[Pane::Main.ix()].conv.as_ref().is_some_and(|c| c.messages().iter().any(|m| m.id == root));
        if !sought && !listed {
            log::info!("thread {root}: its post isn't among the channel's posts, so its panel closes");
            self.close_thread();
        }
    }

    /// Whether we follow the open thread.
    pub fn thread_followed(&self) -> bool {
        self.thread_root().is_some_and(|root| {
            let model = self.m.read();
            // (The list may be from before an Unfollow here.)
            match model.follows.get(&root).filter(|f| !f.state.is_empty()) {
                Some(follow) => follow.following(),
                None => model.activity.followed.iter().any(|thread| thread.root_id == root),
            }
        })
    }

    /// The header's Follow: follow the open thread, or stop (the GPUI app's
    /// `toggle_thread_follow`), a change on the service through the write
    /// gate: an observer's is held, the notice saying so, and nothing
    /// changes here either. A failure puts the button back.
    pub fn toggle_thread_follow(&mut self) {
        let (Some(channel), Some(root)) = (self.open_id(Pane::Main), self.thread_root()) else { return };
        let following = self.thread_followed();
        #[cfg(target_arch = "wasm32")]
        if !self.svc.online() {
            self.set_follow(&root, !following);
            self.sync_sample_thread(&root);
            return;
        }
        let what = if following { "Unfollowing a thread" } else { "Following a thread" };
        let (asked, back) = (root.clone(), root.clone());
        let went = self.write(
            what,
            Change::Other,
            move |client| async move { client.set_thread_follow(&channel, &asked, !following).await },
            move |s: &mut Teams, result, _| {
                if result.is_err() {
                    s.set_follow(&back, following);
                    // (Nothing changed there, which is all a delta would say.)
                    s.m.write_here().activity.threads_at.read_whole();
                    s.load_followed_threads();
                }
                true
            },
        );
        if went {
            self.set_follow(&root, !following);
        }
    }

    fn set_follow(&mut self, root: &str, following: bool) {
        let mut model = self.m.write();
        model.follows.entry(root.to_owned()).or_default().state = if following { "explicitFollow".into() } else { "none".into() };
        // The list of followed threads, read now and then, says so too.
        if !following {
            model.activity.followed.retain(|thread| thread.root_id != root);
            drop(model);
            self.refresh_sidebar();
        }
    }

    /// Opening a thread we follow marks its replies read, as the official
    /// client does (the GPUI app's `mark_thread_read_if_followed`). A
    /// change the user didn't ask for: where the client wouldn't take it
    /// (an observer), it isn't asked for, and the thread stays as the
    /// service has it.
    pub fn mark_thread_read_if_followed(&mut self, root: &str) {
        let Some(channel) = self.open_id(Pane::Main) else { return };
        let latest = self.m.read().panes[Pane::Main.ix()]
            .conv
            .as_ref()
            .and_then(|c| c.threads.get(root))
            .and_then(|replies| replies.iter().filter_map(|m| m.id.parse::<i64>().ok()).max())
            .unwrap_or(0);
        let Some((following, read_until)) = self.m.read().follows.get(root).map(|f| (f.following(), f.read_until)) else { return };
        if !following || latest == 0 || read_until >= latest {
            return;
        }
        if !self.svc.permits(Change::Other) {
            log::debug!("thread {root}: its replies aren't marked read (this copy doesn't change the service)");
            return;
        }
        if let Some(f) = self.m.write().follows.get_mut(root) {
            f.read_until = latest;
        }
        if let Some(f) = self.m.write().activity.followed.iter_mut().find(|f| f.root_id == root) {
            f.unread = false;
        }
        let root = root.to_owned();
        self.svc.spawn(
            move |client| async move { client.mark_thread_read(&channel, &root, latest).await },
            |s: &mut Teams, result, _| {
                if let Err(e) = result {
                    s.m.write_here().activity.threads_at.read_whole();
                    log::debug!("thread read mark: {e:#}");
                }
                false
            },
        );
    }

    /// A drag of the panel's edge `dx` points from where it began, when the
    /// panel was `w0` wide, never wider than `cap` leaves the channel.
    pub fn drag_thread(&mut self, w0: f32, dx: f32, cap: Option<f32>) {
        self.ui.thread_w = SidePanel::Thread.dragged(w0, dx, cap);
    }

    /// The panel's drag ended: its width is kept as a setting is, the
    /// moment it ends (the GPUI app's `panel_resize_ended`).
    pub fn thread_drag_ended(&mut self) {
        self.m.write().prefs.thread_panel_w = self.ui.thread_w;
        self.prefs_changed();
    }
}

/// The chat view's area `area_w` wide: the main pane's transcript, with the
/// thread panel beside it while one is open (or over it, in a window too
/// narrow for both), and the channel's Files tab over them both while it
/// shows. Every transcript keeps its place in the tree whatever covers it,
/// laid out at its own width but neither drawn nor taking input, so it
/// keeps where it was scrolled to (rune lets a viewport's scroll go with
/// its node) and a jump in it lands; the GPUI app's lists keep theirs.
/// Kit overlays its panes build go into `floating`.
pub fn chat_area(s: &Teams, area_w: f32, floating: &mut Vec<El>) -> El {
    let t = Look::current();
    let area = row().key("chat-area").w_full().grow(1.0).min_h(0.0).on_layout(|s: &mut Teams, r| s.ui.chat_area_w = r[2]);
    // What each pane floats over the window (its mention list) goes up
    // only while the pane is seen: a covered one is laid out, unseen and
    // out of reach, and so are its overlays.
    let (mut main_floating, mut thread_floating) = (Vec::new(), Vec::new());
    let main = col().key("chat-main").grow(1.0).min_w(0.0).h_full().child(transcript::view(s, Pane::Main, &mut main_floating));
    // The panel's slot is there while no thread is open, of no width, so the
    // panel slides open from the area's edge, riding its slot's leading
    // edge at its own width (`Teams::thread_slides_open`), as the sidebar
    // does in its slot.
    let slot = col().key("thread-slot").h_full();
    let (area, main_seen) = match s.thread_root() {
        // (A group's members beside its messages, where they are asked
        // for and the window has room: `transcript::members`.)
        None => (area.child(main).child(slot.w(0.0)).children(transcript::members::panel(s, area_w, &t)), true),
        Some(root) if takes_the_area(area_w, s.ui.thread_w) => {
            (area.child(covered(main)).child(slot.w(area_w).pin(Some(0.0), Some(0.0), None, Some(0.0)).child(panel(s, &root, area_w, Placement::Whole, &t, &mut thread_floating))), false)
        }
        Some(root) => {
            let cap = (area_w > 0.0).then_some(area_w - MAIN_BESIDE_THREAD_MIN_W);
            (area.child(main).child(slot.w(s.ui.thread_w).child(panel(s, &root, s.ui.thread_w, Placement::Beside, &t, &mut thread_floating))).child(resize_handle(s.ui.thread_w, cap)), true)
        }
    };
    // The same tree whatever is over it (rune's nodes are known by their
    // paths): the area first, the tab after it.
    let files = s.ui.files.as_ref().map(|_| crate::files::view(s, &t).pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)));
    let area = if files.is_some() { covered(area) } else { area };
    if files.is_none() {
        if main_seen {
            floating.extend(main_floating);
        }
        floating.extend(thread_floating);
    }
    col().key("chat-view").w_full().grow(1.0).min_h(0.0).child(area).children(files)
}

/// What something drawn over it covers: still laid out where it is, but
/// not drawn, and the pointer and keyboard pass through it.
fn covered(e: El) -> El {
    e.opacity(0.0).inert()
}

/// Where the thread panel is drawn.
#[derive(Clone, Copy)]
enum Placement {
    /// Beside the channel.
    Beside,
    /// In the channel's place: the window is too narrow for both.
    Whole,
}

/// The thread panel `width` wide: its header, its transcript and
/// composer. Beside the channel it has a hairline and a handle on its left
/// edge; taking the whole area, neither. Keyed by its post, so another
/// thread's opens at its own newest reply.
fn panel(s: &Teams, root: &str, width: f32, placement: Placement, t: &Look, floating: &mut Vec<El>) -> El {
    let following = s.thread_followed();
    // The kit's ghost buttons, which leave the keyboard where it is (the
    // thread's composer typing on): Follow held pressed in while followed.
    let k = &t.kit;
    let follow = Button::new(if following { "Following" } else { "Follow" })
        .variant(ButtonVariant::Outline)
        .control_size(ControlSize::Regular)
        .expanded(following)
        .on_press(|s: &mut Teams| s.toggle_thread_follow())
        .build(k);
    let close = IconButton::new(k.glyph.close)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Regular)
        .label("Close the thread")
        .help("Close the thread")
        .on_press(|s: &mut Teams| s.close_thread())
        .build(k);
    let (follow, close) = (chrome::keeps_focus(follow.key("thread-follow")).mr(6.0), chrome::keeps_focus(close.key("thread-close")));
    let header = row()
        .key("thread-header")
        .w_full()
        .h(39.0)
        .px(14.0)
        .items_center()
        .child(text("Thread").font(rune::TextStyle::new(14.0, 600.0)).color(t.text))
        .child(el().grow(1.0))
        .child(follow)
        .child(close);
    let body = col()
        .w_full()
        .h_full()
        .child(header)
        .child(rune_kit::Divider::horizontal().build(&t.kit))
        .child(col().w_full().grow(1.0).min_h(0.0).child(transcript::view(s, Pane::Thread, floating)));
    let p = row().key(format!("thread-{root}")).w(width).h_full();
    // Keyed, so the thread's transcript is the same node beside the
    // channel or over it, and keeps its place as the window crosses over.
    let body = col().key("thread-body").grow(1.0).min_w(0.0).h_full().child(body);
    match placement {
        Placement::Beside => p.child(rune_kit::Divider::vertical().build(&t.kit)).child(body),
        Placement::Whole => p.child(body),
    }
}

/// The strip along the panel's left edge that drags it: left widens it.
fn resize_handle(width: f32, cap: Option<f32>) -> El {
    el().key("thread-resize")
        .w(8.0)
        .pin(None, Some(0.0), Some(width - 4.0), Some(0.0))
        .cursor(Cursor::ResizeColumn)
        .on_drag(move |s: &mut Teams, d: &mut Drag, _: &mut Tx| match d.phase {
            Phase::Down => d.data = s.ui.thread_w,
            Phase::Move => s.drag_thread(d.data, d.dx, cap),
            Phase::Up if d.cancelled() => s.ui.thread_w = d.data,
            Phase::Up => s.thread_drag_ended(),
        })
}

/// Listed channel threads with an unread reply or activity in the past week.
pub fn with_followed_rows(
    rows: Vec<teams_model::SideRow>,
    follows: &[teams_model::activity::FollowedThread],
    open: Option<&str>,
    now: i64,
) -> Vec<teams_model::SideRow> {
    const WEEK_MS: i64 = 7 * 24 * 60 * 60 * 1_000;
    channel_thread_rows(rows, follows, open, 5, |thread| thread.unread || now.saturating_sub(thread.latest_ms) <= WEEK_MS)
}

pub(crate) fn with_unread_thread_rows(
    rows: Vec<teams_model::SideRow>,
    follows: &[teams_model::activity::FollowedThread],
    open: Option<&str>,
) -> Vec<teams_model::SideRow> {
    channel_thread_rows(rows, follows, open, usize::MAX, |thread| thread.unread)
}

fn channel_thread_rows(
    rows: Vec<teams_model::SideRow>,
    follows: &[teams_model::activity::FollowedThread],
    open: Option<&str>,
    limit: usize,
    includes: impl Fn(&teams_model::activity::FollowedThread) -> bool,
) -> Vec<teams_model::SideRow> {
    use teams_model::{SideRow, ThreadRowVm};
    if follows.is_empty() {
        return rows;
    }
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let threads = if let SideRow::Channel(chat) = &row {
            let mut active: Vec<_> = follows.iter().filter(|thread| {
                thread.channel_id == chat.id && !thread.root_id.is_empty() && includes(thread)
            }).collect();
            active.sort_by_key(|thread| std::cmp::Reverse(thread.latest_ms));
            active.truncate(limit);
            let count = active.len();
            active.into_iter().enumerate().map(|(index, thread)| SideRow::Thread(ThreadRowVm {
                channel_id: chat.id.clone(),
                root_id: thread.root_id.clone(),
                title: if thread.title.is_empty() { "Thread".into() } else { thread.title.clone() },
                actor: thread.actor.clone(),
                latest_time: thread.latest_time.clone(),
                unread: thread.unread,
                open: open.is_some_and(|id| id == thread_conv(&chat.id, &thread.root_id)),
                last: index + 1 == count,
            })).collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        out.push(row);
        out.extend(threads);
    }
    out
}
