//! The sidebar's list, as the GPUI app draws it (`src/ui/sidebar.rs`,
//! `render_side_row`): section headers that fold, chats with their avatar
//! (a person's with their presence dot), title, preview, age and unread
//! dot, teams that open to their channels, and "Show N more" under Recent.
//! A virtual list, each row built only while in view and kept by a memo
//! whose version is everything it draws, pictures included; the rows in
//! view ask for their pictures and presence. As in the GPUI app, a click
//! changes the list at once: nothing slides; a secondary press opens the
//! row's menu. The user's sections' headers and chats drag, and the rows
//! that take a drop show it (`sidebar_drag`). The rows stay ours (32 pt
//! faces with presence, an El subtitle, streamer blur, drags across
//! sections; gap G9), drawn on rune-kit's tokens as its `SidebarRow`s
//! are: the kit's hover and press washes, the open chat on the pressed
//! fill, no pointer cursor.

use std::borrow::Cow;
use std::cell::{Cell, OnceCell};
use std::collections::HashMap;
use std::rc::Rc;

use rune::{Drag, El, GrowthSpec, PointerPress, ScrollFade, ScrollSpec, TextStyle, Tx, col, el, icon, memo, row, text};
use anomaly_rune_ui::{Button, ButtonSize, ButtonTone};
use rune_kit::{ControlSize, ListRow};
use teams_core::util::PreviewIcon;
use teams_model::{ChatVm, DraftRowVm, SideRow, TeamVm, ThreadRowVm};

use crate::avatar::{self, Disc, Face};
use crate::icons;
use crate::look::{self, Look};
use crate::media::{Pic, Picture};
use crate::menus::MenuTarget;
use crate::sidebar_drag::{Dragged, DropMark, DropRow, marked, user_section};
use crate::state::{Model, Pane, RECENT_PAGE, Teams};

/// The list's estimate for a row not yet built (a chat's height).
const ROW_H: f32 = 52.0;
/// The kit's sidebar resize grip takes the last six points of the pane.
const RESIZE_GUTTER: f32 = 6.0;
const CALL_IN_PROGRESS: &str = "Call in progress";

/// The height of the section heading pinned over a scrolled list.
const PINNED_HEADING_H: f32 = 28.0;

/// The list: the scroll viewport `sidebar` over the rows. Once it has
/// scrolled, a hairline ends a row cut by what is above it, the heading of
/// the section scrolled past stays pinned over it so a scrolled list
/// keeps its context, and a short shade stands at its foot while rows go
/// on (the GPUI app's).
pub fn list(s: &Teams) -> El {
    let t = Look::current();
    let (row_count, rev, unread_only, listed) = {
        let model = s.m.read();
        (
            model.sidebar.rows.len(),
            model.sidebar.rev,
            model.sidebar.unread_only(),
            model.sidebar.shown_team(&model.prefs).is_none(),
        )
    };
    let drag_mark = s.ui.side_drag.as_ref().filter(|d| d.dragging).and_then(|d| {
        let over = d.over.as_deref()?;
        let (_, mark) = s.side_drop_on(d, over)?;
        Some((over.to_owned(), mark))
    });
    let ctx = RowCtx {
        t: Rc::clone(&t),
        in_chat_view: s.ui.shell.view == teams_model::AppView::Chat,
        filter_highlight: s.filter_highlight(),
        listed,
        // (The GPUI app's estimate, from the sidebar's width.)
        room: ((s.ui.shell.sidebar_w() - 109.0) / 6.4).max(0.0) as usize,
        now: chrono::Utc::now(),
        drag_mark,
        known: OnceCell::new(),
        team_labels: OnceCell::new(),
        team_hint: Cell::new(0),
        waiting_by_channel: OnceCell::new(),
        last_section: Cell::new(None),
    };
    // Rows inset from the sidebar's edges by the pane's padding, as the
    // GPUI app's are.
    let rows = col()
        .key("sidebar-rows")
        .role("list")
        .label(if unread_only { "Unread chats and channels" } else { "Chats and channels" })
        .w_full()
        .growth(GrowthSpec::default())
        .scroll_anchor_off_top()
        .virtual_rows(row_count, ROW_H, |s: &Teams, i| row_key_cow(s, i), move |s: &Teams, i| build_row(s, i, &ctx))
        .virtual_rows_version(rev)
        .on_visible_rows(|s: &mut Teams, rows| {
            let pinned = s.note_pinned_section(rows.start);
            s.on_sidebar_rows(rows) || pinned
        });
    let viewport = col().key("sidebar").w_full().grow(1.0).min_h(0.0)
        .scroll(ScrollSpec { stick_bottom: false })
        .scroll_fade(ScrollFade::strength(22.0).linear().end_only())
        .scroll_margin(PINNED_HEADING_H)
        .child(rows);
    let surface = crate::scrollbar::Surface::Sidebar;
    let viewport = crate::autoscroll::on_middle(s, surface, viewport);
    let edge = el().pin(Some(0.0), Some(0.0), Some(0.0), None).h(1.0).inert().children(crate::scrollbar::scrolled_edge(s, surface, t.kit.c.border_muted));
    let pinned = s.ui.shell.pinned_section.as_ref().map(|label| {
        row()
            .key("sidebar-pinned")
            .pin(Some(0.0), Some(0.0), Some(0.0), None)
            .h(PINNED_HEADING_H)
            .px(crate::view::PANE_PAD + 8.0)
            .gap(5.0)
            .items_center()
            .fill(t.sidebar)
            .border_sides([0.0, 0.0, 1.0, 0.0], t.kit.c.border_muted)
            // It takes the press meant for the row under it, and does nothing.
            .on_press(|_: &mut Teams| {})
            .cursor(rune::Cursor::Default)
            .child(text(label.to_uppercase()).font(TextStyle::new(11.0, 600.0).tracking(0.7)).color(t.sidebar_muted).truncate().shrink())
            .child(icon(&icons::component::CHEVRON_DOWN, 11.0).color(t.ghost))
    });
    let frame = col().w_full().grow(1.0).min_h(0.0);
    let list = crate::scrollbar::framed(s, surface, frame, viewport).child(edge).children(pinned);
    col().w_full().grow(1.0).min_h(0.0).pr(RESIZE_GUTTER).child(list)
}

/// Per-frame state shared across all visible sidebar rows so repeated scans
/// (team tile disambiguation, waiting counts, filter highlight, section
/// headers, wall clock, streamer known names) run at most once per frame.
struct RowCtx {
    t: Rc<Look>,
    in_chat_view: bool,
    filter_highlight: Option<String>,
    listed: bool,
    room: usize,
    now: chrono::DateTime<chrono::Utc>,
    drag_mark: Option<(String, DropMark)>,
    known: OnceCell<Rc<Vec<String>>>,
    team_labels: OnceCell<Vec<String>>,
    team_hint: Cell<usize>,
    waiting_by_channel: OnceCell<HashMap<String, usize>>,
    last_section: Cell<Option<(usize, usize, SectionKind)>>,
}

impl RowCtx {
    fn drop_mark(&self, key: &str) -> Option<DropMark> {
        self.drag_mark.as_ref().and_then(|(over, mark)| (over == key).then_some(*mark))
    }

    fn known_names(&self, s: &Teams) -> &[String] {
        self.known.get_or_init(|| s.known_names(Pane::Main)).as_slice()
    }

    fn team_label(&self, teams: &[TeamVm], id: &str) -> &str {
        let labels = self.team_labels.get_or_init(|| crate::spaces::team_tile_labels(teams.iter().map(|team| self.t.shown(&team.name))));
        let hint = self.team_hint.get().min(teams.len());
        let pos = teams[hint..]
            .iter()
            .position(|team| team.id == id)
            .map(|off| hint + off)
            .or_else(|| teams[..hint].iter().position(|team| team.id == id));
        match pos {
            Some(at) => {
                self.team_hint.set(at + 1);
                labels.get(at).map(String::as_str).unwrap_or("")
            }
            None => "",
        }
    }

    fn waiting_in(&self, model: &Model, id: &str) -> usize {
        let counts = self.waiting_by_channel.get_or_init(|| {
            let mut map = HashMap::new();
            for a in model.waiting_on_you() {
                if teams_model::is_channel(&a.thread_id) {
                    *map.entry(a.thread_id.clone()).or_insert(0) += 1;
                }
            }
            map
        });
        counts.get(id).copied().unwrap_or(0)
    }

    fn section_kind_at(&self, rows: &[SideRow], i: usize) -> SectionKind {
        section_kind_at(rows, i, &self.last_section)
    }
}

/// What section kind a chat row sits under, for drag and drop eligibility.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum SectionKind {
    Other,
    Recent,
    User,
}

impl SectionKind {
    fn of_key(key: &str) -> SectionKind {
        if user_section(key) {
            SectionKind::User
        } else if key == "__recent" {
            SectionKind::Recent
        } else {
            SectionKind::Other
        }
    }
}

fn last_section_in(slice: &[SideRow]) -> Option<(usize, SectionKind)> {
    slice.iter().enumerate().rev().find_map(|(ix, r)| match r {
        SideRow::Section { key, .. } => Some((ix, SectionKind::of_key(key))),
        _ => None,
    })
}

/// Resolve the section kind preceding row `i`, maintaining a `[lo..=hi]`
/// section-free cursor so sequential, reverse, and intra-section lookups are O(1).
fn section_kind_at(rows: &[SideRow], i: usize, cursor: &Cell<Option<(usize, usize, SectionKind)>>) -> SectionKind {
    let clamped = i.min(rows.len());
    if let Some((lo, hi, kind)) = cursor.get() {
        if lo <= clamped && clamped <= hi {
            return kind;
        }
        if clamped > hi {
            if let Some((off, sec_kind)) = last_section_in(&rows[hi..clamped]) {
                cursor.set(Some((hi + off + 1, clamped, sec_kind)));
                return sec_kind;
            }
            cursor.set(Some((lo, clamped, kind)));
            return kind;
        }
    }
    match last_section_in(&rows[..clamped]) {
        Some((sec_ix, kind)) => {
            cursor.set(Some((sec_ix + 1, clamped, kind)));
            kind
        }
        None => {
            cursor.set(Some((0, clamped, SectionKind::Other)));
            SectionKind::Other
        }
    }
}

impl Teams {
    /// The list shows its rows from `top` down: the section `top` is in,
    /// once that section's own heading is above the view, is the one
    /// pinned. Whether it changed.
    fn note_pinned_section(&mut self, top: usize) -> bool {
        let m = self.m.read();
        let rows = &m.sidebar.rows;
        let pinned = match rows.get(top) {
            // Its own heading heads the view.
            Some(SideRow::Section { .. }) | None => None,
            Some(_) => rows[..top].iter().rev().find_map(|r| match r {
                SideRow::Section { label, .. } => Some(label.as_str()),
                _ => None,
            }),
        };
        if pinned == self.ui.shell.pinned_section.as_deref() {
            return false;
        }
        self.ui.shell.pinned_section = pinned.map(str::to_owned);
        true
    }
}

/// Row `i`'s key for the virtual list.
fn row_key_cow(s: &Teams, i: usize) -> Cow<'static, str> {
    match s.m.read().sidebar.rows.get(i) {
        Some(SideRow::ShowMore { .. }) => Cow::Borrowed("more"),
        Some(r) => Cow::Owned(side_row_key(r)),
        // Past the end: the count and the rows come from the same state, so
        // only a bug gets here.
        None => Cow::Owned(format!("gone-{i}")),
    }
}

fn prefixed(prefix: &str, id: &str) -> String {
    let mut s = String::with_capacity(prefix.len() + id.len());
    s.push_str(prefix);
    s.push_str(id);
    s
}

/// A row's key: `h-`, `c-`, `t-` or `ch-` and its id, or `more`.
pub(crate) fn side_row_key(r: &SideRow) -> String {
    match r {
        SideRow::Section { key, .. } => prefixed("h-", key),
        SideRow::Conv(c) => prefixed("c-", &c.id),
        SideRow::Team { id, .. } => prefixed("t-", id),
        SideRow::Channel(c) => prefixed("ch-", &c.id),
        SideRow::ShowMore { .. } => "more".to_owned(),
        SideRow::Draft(draft) => prefixed(if draft.unsent { "unsent-" } else { "draft-" }, &draft.conversation),
        SideRow::Thread(thread) => {
            let mut s = String::with_capacity(8 + thread.channel_id.len() + thread.root_id.len());
            s.push_str("thread-");
            s.push_str(&thread.channel_id);
            s.push('-');
            s.push_str(&thread.root_id);
            s
        }
    }
}

/// Whether `open` equals `threads::thread_conv(channel, root)` without allocating.
fn is_thread_conv(open: &str, channel: &str, root: &str) -> bool {
    open.strip_prefix(channel).and_then(|rest| rest.strip_prefix(";messageid=")) == Some(root)
}

/// Whether `id` is listed as a channel (keyed `ch-`) rather than a chat.
pub fn is_channel_row(rows: &[SideRow], id: &str) -> bool {
    rows.iter().any(|r| matches!(r, SideRow::Channel(c) if c.id == id))
}

/// A row's slot: the GPUI app's list gives each kind of row its height, the
/// row sitting at the top of it.
fn slot(h: f32, inner: El) -> El {
    col().w_full().h(h).pl(crate::view::PANE_PAD).pr(crate::view::PANE_PAD - RESIZE_GUTTER).child(inner)
}

fn build_row(s: &Teams, i: usize, ctx: &RowCtx) -> El {
    let model = s.m.read();
    let Some(side_row) = model.sidebar.rows.get(i) else {
        return col().key(format!("gone-{i}"));
    };
    let key = side_row_key(side_row);
    match side_row {
        SideRow::Section { key: section, .. } if section == "__unread" => {
            col().key(key).child(crate::sidebar::caption("sidebar-unread", "UNREAD CONVERSATIONS", &ctx.t))
        }
        SideRow::Section { key: section, .. } if section == "__channels" => {
            col().key(key).child(crate::sidebar::caption("sidebar-channels", "CHANNELS", &ctx.t))
        }
        SideRow::Section { key: section, label, expanded } => {
            let expanded = *expanded;
            let mark = ctx.drop_mark(&key);
            memo(key, (label.as_str(), expanded, ctx.t.rev, mark), || {
                let t: &Look = &ctx.t;
                let name = text(label.to_uppercase()).font(TextStyle::new(11.0, 600.0).tracking(0.7))
                    .color(t.sidebar_muted).truncate().shrink();
                let header = row().w_full().h(32.0).pt(8.0).px(8.0).gap(5.0).items_center().child(name)
                    .child(icon(if expanded { &icons::component::CHEVRON_DOWN } else { &icons::component::CHEVRON_RIGHT }, 11.0).color(t.ghost));
                let (user, recent) = (user_section(section), section == "__recent");
                let toggle_key = section.clone();
                // Sections are open unless closed.
                let mut slot = slot(34.0, marked(header, mark, t)).role("button").label(label.clone()).expanded(expanded)
                    .on_press(move |s: &mut Teams, tx: &mut Tx| {
                        s.toggle(&toggle_key, true);
                        tx.instant();
                    });
                // One of the user's own drags above or below another; it
                // and Recent take a chat.
                if user {
                    let dragged = Dragged::Section { key: section.clone() };
                    let row_key = prefixed("h-", section);
                    let drag_label = label.clone();
                    slot = slot.on_drag(move |s: &mut Teams, d: &mut Drag, tx: &mut Tx| s.drag_side_row(&dragged, &row_key, &drag_label, d, tx));
                }
                if user || recent {
                    slot = slot.data(DropRow(prefixed("h-", section)));
                }
                slot
            })
        }
        SideRow::Team { id, name, expanded, unread, muted } => {
            let (expanded, unread, muted) = (*expanded, *unread, *muted);
            // The team the open channel is in: one of the channels listed
            // under it is the one open (the GPUI app's `current`).
            let open = model.open_id(Pane::Main);
            let current = open.is_some_and(|open| {
                model.sidebar.rows.get(i + 1..).unwrap_or_default().iter().take_while(|r| matches!(r, SideRow::Channel(_) | SideRow::Thread(_)))
                    .any(|r| matches!(r, SideRow::Channel(channel) if channel.id == open))
            });
            // Its tile's letters, which no other team's tile shows (the
            // rail's: `spaces::team_tile_labels`).
            let letters = ctx.team_label(&model.sidebar.teams, id);
            memo(key, (name.as_str(), expanded, unread, muted, current, letters, ctx.t.rev), || {
                let t: &Look = &ctx.t;
                // The team you are in, and one with something new, are firm.
                let label = whole_when_cut(t, t.name(name).font(if current || unread { look::LABEL_STRONG } else { look::LABEL }).color(t.text).truncate().w_full(), name)
                    .key(if current { "row-title-current" } else { "row-title" });
                let (press_id, menu_id) = (id.clone(), id.clone());
                let team = ListRow::new(t.shown(name)).key("team-row")
                    .control_size(ControlSize::Mini)
                    .leading(chevron(t, expanded))
                    .leading(avatar::team_square(letters, id))
                    .title_with(move |_, _| label)
                    // Teams are closed unless opened.
                    .on_press(move |s: &mut Teams, tx: &mut Tx| {
                        s.toggle(&press_id, false);
                        tx.instant();
                    });
                let team = navigation_row(team, muted, unread, 0, t).expanded(expanded);
                slot(34.0, team).on_secondary_press(move |s: &mut Teams, p, tx| row_menu(s, &menu_id, MenuTarget::Team, unread, p, tx))
            })
        }
        SideRow::Conv(chat) => {
            if s.ui.layers.rename_dialog.as_ref().is_some_and(|d| d.inline && d.conv == chat.id) {
                return col().key(key).w_full().pl(crate::view::PANE_PAD).pr(crate::view::PANE_PAD - RESIZE_GUTTER)
                    .child(crate::menus::dialogs::inline_rename(s, chat.id.clone(), &ctx.t));
            }
            let open = ctx.in_chat_view && model.open_id(Pane::Main) == Some(chat.id.as_str());
            let live = model.call.chat_is_live(&chat.id);
            let v = ConvVersion {
                title: &chat.title,
                preview: &chat.preview,
                media: chat.preview_icon.map(PreviewMedia::of),
                face: FaceState::of(chat, &model),
                person: chat.user_id.as_deref(),
                presence: chat.user_id.as_deref().and_then(|id| model.people.of(id)),
                when: (!live).then(|| chat.last_time.as_deref().and_then(|iso| RelAge::parse(iso, ctx.now))).flatten(),
                unread: chat.unread,
                chosen: open || ctx.filter_highlight.as_deref() == Some(chat.id.as_str()),
                titled: chat.titled,
                room: if !chat.titled && chat.title.contains(", ") { ctx.room } else { 0 },
                live,
                look: ctx.t.rev,
                known_key: model.prefs.streamer_mode.then_some((
                    model.sidebar.rev,
                    model.panes[Pane::Main.ix()].rev,
                    model.sidebar.names.len(),
                    model.me.name.as_str(),
                )),
                section: ctx.section_kind_at(&model.sidebar.rows, i),
                mark: ctx.drop_mark(&key),
            };
            memo(key, &v, || {
                let t: &Look = &ctx.t;
                // In streamer mode the names the window knows of are scrambled in
                // the last message's line.
                let preview: Cow<'_, str> = if model.prefs.streamer_mode {
                    Cow::Owned(crate::streamer::scramble_names(v.preview, ctx.known_names(s)))
                } else {
                    Cow::Borrowed(v.preview)
                };
                let (id, menu_id, unread) = (chat.id.clone(), chat.id.clone(), chat.unread);
                let mut slot = slot(52.0, marked(conv_row(t, chat, &v, &preview), v.mark, t))
                    .role("button").label(t.shown(&chat.title).into_owned()).focusable(true).keyboard_focus_only().press_on_return()
                    .on_press(move |s: &mut Teams, tx: &mut Tx| s.open_from_sidebar(&id, tx))
                    .on_secondary_press(move |s: &mut Teams, p, tx| row_menu(s, &menu_id, MenuTarget::Chat, unread, p, tx));
                if v.live {
                    slot = slot.description(CALL_IN_PROGRESS);
                }
                // A chat in one of the user's sections drags; it drops onto
                // another such chat, or onto Recent's.
                if v.section == SectionKind::User {
                    let (dragged, row_key, label) = (Dragged::Chat { id: chat.id.clone() }, prefixed("c-", &chat.id), chat.title.clone());
                    slot = slot.on_drag(move |s: &mut Teams, d: &mut Drag, tx: &mut Tx| s.drag_side_row(&dragged, &row_key, &label, d, tx));
                }
                if matches!(v.section, SectionKind::User | SectionKind::Recent) {
                    slot = slot.data(DropRow(prefixed("c-", &chat.id)));
                }
                slot
            })
        }
        SideRow::Channel(chat) => {
            let open = ctx.in_chat_view && model.open_id(Pane::Main) == Some(chat.id.as_str());
            let chosen = open || ctx.filter_highlight.as_deref() == Some(chat.id.as_str());
            let waiting = if teams_model::is_channel(&chat.id) { ctx.waiting_in(&model, &chat.id) } else { 0 };
            let version = (
                chat.title.as_str(),
                chat.unread,
                chat.muted,
                chat.private_channel,
                chosen,
                ctx.listed,
                waiting,
                ctx.t.rev,
            );
            memo(key, version, || {
                let t: &Look = &ctx.t;
                let (menu_id, unread) = (chat.id.clone(), chat.unread);
                let channel = channel_row(t, chat, chosen, ctx.listed, waiting);
                slot(34.0, channel)
                    .on_secondary_press(move |s: &mut Teams, p, tx| row_menu(s, &menu_id, MenuTarget::Channel, unread, p, tx))
            })
        }
        SideRow::Draft(draft) => {
            let inbox = &model.compose.suggested;
            let recipients = inbox.recipient_chat(&draft.conversation);
            let finding = inbox.finding(&draft.conversation);
            let title = draft.chat.as_ref().map(|c| c.title.as_str());
            let face = draft
                .chat
                .as_ref()
                .filter(|chat| !teams_model::is_channel(&chat.id))
                .map(|chat| FaceState::of(chat, &model));
            let preview = if draft.unsent && !ctx.t.streamer {
                model.compose.drafts.get(&draft.conversation).and_then(|words| words.trim_start().lines().next())
                    .map(|line| line.chars().take(160).collect::<String>())
            } else {
                None
            };
            let line = preview.as_deref().unwrap_or(&draft.line);
            let version = (draft.reply, line, draft.count, recipients.map(|chat| &chat.users), finding, title, &face, ctx.t.rev);
            memo(key, version, || {
                let face = face.as_ref().zip(draft.chat.as_ref()).map(|(state, chat)| state.to_face(chat));
                let loader = finding.then(|| crate::sidebar::loader(s, "draft-lookup", 16.0, &ctx.t));
                draft_row(&ctx.t, draft, recipients, line, face, loader)
            })
        }
        SideRow::Thread(thread) => {
            // The thread open beside the chat now (the rows are made
            // again only when the list changes, not when a thread opens).
            let open = ctx.in_chat_view
                && model
                    .open_id(Pane::Thread)
                    .is_some_and(|open| is_thread_conv(open, &thread.channel_id, &thread.root_id));
            let version = (thread.title.as_str(), thread.unread, thread.last, ctx.listed, open, ctx.t.rev);
            memo(key, version, || thread_row(&ctx.t, thread, ctx.listed, open))
        }
        SideRow::ShowMore { remaining } => {
            let next = (*remaining).min(RECENT_PAGE);
            memo(key, (next, ctx.t.rev), || {
                let more = Button::new(format!("Show {next} more"))
                    .tone(ButtonTone::Ghost).size(ButtonSize::Small)
                    .on_press(|s: &mut Teams, tx: &mut Tx| {
                        s.show_more_recent();
                        tx.instant();
                    })
                    .build(ctx.t.paint()).w_full();
                slot(34.0, more)
            })
        }
    }
}

/// A channel composer or a chat with drafts suggested for it, as the GPUI app's
/// `render_draft_row`: a chat's row, its own face (`face`), a channel's
/// `#` on a tile, and the notebook's tile only for a chat the sidebar
/// doesn't list; its first draft's words where the last message's would
/// be, and how many more it has.
fn draft_row(t: &Look, draft: &DraftRowVm, recipients: Option<&teams_model::suggested::NewChat>, line: &str, face: Option<Face>, loader: Option<El>) -> El {
    let addresses = recipients.map(|chat| chat.users.join(", "));
    let title = draft.chat.as_ref().map(|c| c.title.as_str()).or(addresses.as_deref()).unwrap_or("A chat not in the sidebar");
    let short = recipients.filter(|_| draft.chat.is_none()).and_then(|chat| chat.short_names());
    let glyph = if draft.reply { &icons::REPLY } else { &icons::NOTEBOOK_PEN };
    let tile = |inside: El| el().key("draft-tile").size(32.0, 32.0).shrink_by(0.0).center().radius(t.kit.radius.md).fill(t.sidebar_item).child(inside);
    let picture = match (loader, face, &draft.chat) {
        (Some(loader), _, _) => tile(loader),
        (_, Some(face), _) => el().key("draft-face").size(32.0, 32.0).shrink_by(0.0).child(face.el(32.0)),
        (_, None, Some(_)) => tile(text("#").font(TextStyle::new(15.0, 440.0)).color(t.secondary)),
        (_, None, None) if short.is_some() => tile(icon(&icons::USERS, 16.0).color(t.secondary)),
        (_, None, None) => tile(icon(&icons::NOTEBOOK_PEN, 15.0).color(t.secondary)),
    };
    let preview = row().min_w(0.0).gap(4.0).items_center()
        .child(icon(glyph, 12.0).color(t.tertiary))
        .child(whole_when_cut(t, text(line).font(look::ROW_PREVIEW).color(t.tertiary).grow(1.0).min_w(0.0).truncate(), line))
        .children((draft.count > 1).then(|| text(format!("+{}", draft.count - 1)).font(look::AGE).color(t.tertiary)));
    let name = t.name(short.as_deref().unwrap_or(title)).font(look::ROW_TITLE).color(t.sidebar_text).truncate();
    let name = match addresses.as_deref() {
        Some(addresses) if !t.streamer && addresses != title => name.help(format!("{title}\n{addresses}")),
        Some(_) if !t.streamer && short.is_some() => name.help(title),
        _ => whole_when_cut(t, name, title),
    };
    let body = col().w_full().gap(1.0).child(name).child(preview);
    let said = if draft.unsent && t.streamer {
        format!("{} in {}", draft.line, t.shown(title))
    } else if draft.unsent {
        format!("{} in {}, {line}", draft.line, t.shown(title))
    } else {
        format!("{} for {}", if draft.reply { "Reply drafted" } else { "Draft" }, t.shown(title))
    };
    let id = draft.conversation.clone();
    let unsent = draft.unsent;
    let item = ListRow::new(said)
        .leading(picture)
        .title_with(move |_, _| body)
        .on_press(move |s: &mut Teams, tx: &mut Tx| {
            if unsent { s.open_unsent(&id, tx) } else { s.open_draft_chat(&id, tx) }
        })
        .build(&t.kit);
    // The full virtual slot is clickable. Align its face with the chats below.
    let inset = crate::view::PANE_PAD + 8.0;
    crate::chrome::keeps_focus(item.h(ROW_H).pl(inset).pr(inset - RESIZE_GUTTER))
}

/// A thread under its channel, as the GPUI app's `render_thread_row`: a
/// line down from the channel's glyph turns into each, and its post's
/// words stand under the channel's name, on a plate lit under the pointer,
/// filled while its thread is the one open beside the chat, firm and
/// dotted while it holds unread replies. `listed`: under its team with
/// your chats, not in a team's own list.
fn thread_row(t: &Look, thread: &ThreadRowVm, listed: bool, open: bool) -> El {
    // Where the channel's glyph is centred and its name starts (see
    // `channel_row`).
    let (glyph_x, name_x) = if listed { (32.0, 50.0) } else { (18.0, 34.0) };
    // The plate starts a little before the words, clear of the line.
    let plate_x = name_x - 7.0;
    let line = t.ghost.alpha(t.ghost.a * 0.55);
    let lit = thread.unread;
    // The turn into this thread, and the line on down to the next.
    let turn = el().w(plate_x - glyph_x - 2.0).h(THREAD_ROW_H / 2.0).corners([0.0, 0.0, 0.0, 6.0]).border_sides([0.0, 0.0, 1.0, 1.0], line)
        .pin(Some(glyph_x), Some(0.0), None, None);
    let down = (!thread.last).then(|| el().w(1.0).fill(line).pin(Some(glyph_x), Some(0.0), None, Some(0.0)));
    let gutter = el().key("thread-line").w(plate_x).h_full().shrink_by(0.0).child(turn).children(down);
    let words = whole_when_cut(t, t.name(&thread.title).font(if lit { look::XSMALL_MEDIUM } else { look::XSMALL })
        .color(if lit || open { t.sidebar_text } else { t.secondary }).truncate().w_full(), &thread.title);
    let (channel, root) = (thread.channel_id.clone(), thread.root_id.clone());
    let said = if lit { format!("{}, unread", t.shown(&thread.title)) } else { t.shown(&thread.title).into_owned() };
    let mut plate = ListRow::new(said).key("thread-plate")
        .control_size(ControlSize::Mini)
        .title_with(move |_, _| words)
        .selected(open)
        .on_press(move |s: &mut Teams, tx: &mut Tx| {
            s.open_from_sidebar(&channel, tx);
            s.open_thread_from_pill(&root, tx);
            s.jump_to_message(Pane::Main, &root);
        });
    if lit {
        plate = plate.trailing_accessory(dot(t));
    }
    let plate = crate::chrome::keeps_focus(plate.build(&t.kit))
        .shrink().min_w(0.0).h(THREAD_ROW_H - 2.0).my(1.0).pl(7.0);
    slot(THREAD_ROW_H, row().w_full().h(THREAD_ROW_H).child(gutter).child(plate))
}

/// A thread's row under its channel: lower than the channel's.
const THREAD_ROW_H: f32 = 28.0;

/// `name`, a title's truncated text, with the whole of it (`whole`) under
/// the pointer while it is cut, as the GPUI app's rows have their tooltip;
/// none in streamer mode, where the name is scrambled.
fn whole_when_cut(t: &Look, name: El, whole: &str) -> El {
    if t.streamer { name } else { name.help_when_truncated(whole) }
}

/// An unnamed group's title where the list has no room for it whole: its
/// members' first names ("Miles, Julian, Nora +2"), so the names that tell
/// it from the next group are not the ones cut. None where the title fits,
/// is the group's own, or two members share a first name (the GPUI app's
/// `short_group_title`).
pub(crate) fn short_group_title(title: &str, titled: bool, room: usize) -> Option<String> {
    if titled || title.len() <= room || !title.contains(", ") || title.chars().count() <= room {
        return None;
    }
    let (names, more) = match title.rsplit_once(" +") {
        Some((names, more)) if !more.is_empty() && more.chars().all(|c| c.is_ascii_digit()) => (names, Some(more)),
        _ => (title, None),
    };
    let firsts: Vec<&str> = names.split(", ").filter_map(|name| name.split_whitespace().next()).collect();
    let distinct = !(0..firsts.len()).any(|i| firsts[i + 1..].contains(&firsts[i]));
    distinct.then(|| {
        let extra = more.map_or(0, |m| 2 + m.len());
        let len = firsts.iter().map(|s| s.len()).sum::<usize>() + firsts.len().saturating_sub(1) * 2 + extra;
        let mut out = String::with_capacity(len);
        for (i, first) in firsts.iter().enumerate() {
            if i > 0 {
                out.push_str(", ");
            }
            out.push_str(first);
        }
        if let Some(more) = more {
            out.push_str(" +");
            out.push_str(more);
        }
        out
    })
}

/// A secondary press on a row at `p`: its menu (`menus::sidebar`),
/// popping in from the press as the GPUI app's popovers do (nothing else
/// changes, so nothing else moves).
fn row_menu(s: &mut Teams, id: &str, target: MenuTarget, unread: bool, p: PointerPress, _tx: &mut Tx) {
    s.open_sidebar_menu(id, target, unread, (p.x, p.y));
}

/// Relative age bucket matching `teams_model::vm::rel_time`, stored without
/// allocating a `String` on memo hits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum RelAge {
    Now,
    Mins(i64),
    Hours(i64),
    Days(i64),
    Weeks(i64),
}

impl RelAge {
    fn parse(iso: &str, now: chrono::DateTime<chrono::Utc>) -> Option<RelAge> {
        let then = chrono::DateTime::parse_from_rfc3339(iso).ok()?;
        let secs = (now - then.with_timezone(&chrono::Utc)).num_seconds();
        Some(match secs {
            i64::MIN..=59 => RelAge::Now,
            60..=3_599 => RelAge::Mins(secs / 60),
            3_600..=86_399 => RelAge::Hours(secs / 3_600),
            86_400..=604_799 => RelAge::Days(secs / 86_400),
            _ => RelAge::Weeks(secs / 604_800),
        })
    }

    fn format(self) -> String {
        match self {
            RelAge::Now => "now".into(),
            RelAge::Mins(n) => format!("{n}m"),
            RelAge::Hours(n) => format!("{n}h"),
            RelAge::Days(n) => format!("{n}d"),
            RelAge::Weeks(n) => format!("{n}w"),
        }
    }
}

/// Borrowed avatar inputs hashed by `memo`; converted into `Face` only on miss.
#[derive(Hash)]
#[cfg_attr(not(target_arch = "wasm32"), expect(clippy::large_enum_variant, reason = "Hash borrowed avatar inputs on the stack without allocating per visible group on every render."))]
enum FaceState<'a> {
    Meeting,
    Group {
        members_label: &'a str,
        ids: &'a [String],
        pics: [Option<Picture>; 3],
    },
    One {
        key: &'a str,
        pic: Option<Picture>,
    },
}

impl<'a> FaceState<'a> {
    fn of(chat: &'a ChatVm, model: &Model) -> FaceState<'a> {
        let media = &model.media;
        if chat.is_meeting() {
            return FaceState::Meeting;
        }
        if chat.user_id.is_none() && chat.member_ids.len() >= 2 {
            let ids = &chat.member_ids[..chat.member_ids.len().min(3)];
            let pics = std::array::from_fn(|k| ids.get(k).and_then(|id| media.picture(&Pic::Avatar(id.clone()))));
            return FaceState::Group { members_label: &chat.members_label, ids, pics };
        }
        let pic = avatar::chat_picture(chat, model);
        FaceState::One { key: chat.user_id.as_deref().unwrap_or(chat.id.as_str()), pic }
    }

    fn to_face(&self, chat: &ChatVm) -> Face {
        match self {
            FaceState::Meeting => Face::Meeting,
            FaceState::Group { members_label, ids, pics } => {
                let mut names = members_label.split(", ");
                let members = ids
                    .iter()
                    .zip(pics.iter())
                    .map(|(id, picture)| Disc {
                        name: names.next().unwrap_or("?").to_owned(),
                        key: id.clone(),
                        picture: picture.clone(),
                    })
                    .collect();
                Face::Group(members)
            }
            FaceState::One { key, pic } => Face::One(Disc {
                name: chat.title.clone(),
                key: (*key).to_owned(),
                picture: pic.clone(),
            }),
        }
    }
}

/// What a chat row draws, borrowed for `memo` without cloning strings on hits.
#[derive(Hash)]
struct ConvVersion<'a> {
    title: &'a str,
    preview: &'a str,
    /// Drawn before the preview's text when the last message was media.
    media: Option<PreviewMedia>,
    face: FaceState<'a>,
    /// The person a 1:1's avatar is, whose card resting the pointer on it
    /// opens.
    person: Option<&'a str>,
    /// A person's presence, once the service has said: the dot on their
    /// avatar.
    presence: Option<&'a str>,
    /// How long ago its last message came ("5m"), when known.
    when: Option<RelAge>,
    unread: bool,
    /// Open in the chat view, or the filter's keyboard is on it.
    chosen: bool,
    /// The chat's title is its own, not its members' names.
    titled: bool,
    /// The letters a title has room for at the list's width (only relevant
    /// for unnamed multi-member groups).
    room: usize,
    /// A call is known to be running in it.
    live: bool,
    look: u64,
    /// Matches `Teams::known_names(Pane::Main)`'s cache key in streamer mode.
    known_key: Option<(u64, u64, usize, &'a str)>,
    /// The section kind it is listed under (its drags and drops), and what a
    /// drag over it draws.
    section: SectionKind,
    mark: Option<DropMark>,
}

/// A preview's media mark (teams-core's `PreviewIcon`, which doesn't hash).
#[derive(Clone, Copy, Hash)]
enum PreviewMedia {
    Image,
    File,
    Video,
}

impl PreviewMedia {
    fn of(kind: PreviewIcon) -> PreviewMedia {
        match kind {
            PreviewIcon::Image => PreviewMedia::Image,
            PreviewIcon::File => PreviewMedia::File,
            PreviewIcon::Video => PreviewMedia::Video,
        }
    }
}

/// A chat: its avatar, title over its last message, and its age under the
/// unread dot.
fn conv_row(t: &Look, chat: &ChatVm, line: &ConvVersion<'_>, preview: &str) -> El {
    // A chat you have read rests a step greyer, so an unread one is told
    // by its brightness as well as its weight; the open one is as bright
    // (the GPUI app's).
    let ink = if line.unread || line.chosen { t.sidebar_text } else { t.sidebar_text.mix(t.secondary, 0.6) };
    let short = short_group_title(line.title, line.titled, line.room);
    let title = t
        .name(short.as_deref().unwrap_or(line.title))
        .font(if line.unread { look::ROW_TITLE_UNREAD } else { look::ROW_TITLE })
        .color(ink)
        .truncate()
        .shrink();
    // A name the list cuts is whole under the pointer; one shortened to
    // first names always.
    let title = match short {
        Some(_) if !t.streamer => title.help(line.title),
        _ => whole_when_cut(t, title, line.title),
    }
    .key("row-title");
    // The preview well under the title, so the list reads as names; an
    // unread one a step brighter.
    let said = if line.unread { t.sidebar_text } else { t.tertiary };
    let preview = match line.media {
        None => text(preview).font(look::ROW_PREVIEW).color(said).truncate().shrink(),
        Some(kind) => {
            // "You: " stays in front of the icon.
            let (prefix, rest) = preview.strip_prefix("You: ").map(|r| ("You: ", r)).unwrap_or(("", preview));
            let glyph = match kind {
                PreviewMedia::Image => &icons::IMAGE,
                PreviewMedia::File => &icons::PAPERCLIP,
                PreviewMedia::Video => &icons::VIDEO,
            };
            row()
                .min_w(0.0)
                .gap(3.0)
                .items_center()
                .children((!prefix.is_empty()).then(|| text(prefix).font(look::ROW_PREVIEW).color(said)))
                .child(icon(glyph, 13.0).color(said))
                .child(text(rest).font(look::ROW_PREVIEW).color(said).truncate().shrink())
        }
    }
    .key("row-preview");
    // A call running in it, where that is known, in the place of its age:
    // seen without opening the chat.
    let age = match line.live {
        true => icon(&icons::PHONE, 14.0).color(t.success).key("row-live").help(CALL_IN_PROGRESS).a11y_hidden(),
        false => text(line.when.map(RelAge::format).unwrap_or_default()).font(look::AGE).color(t.tertiary),
    };
    let side = col().h(36.0).items_end().justify_between().child(if line.unread { dot(t) } else { el() }).child(age);
    let face = line.face.to_face(chat);
    let mut avatar = el().size(32.0, 32.0).child(face.el(32.0));
    // A person's presence, as the official client shows it: a dot ringed
    // in the row's ground at the avatar's foot.
    if let Some(availability) = line.presence {
        let ring = if line.chosen { t.sidebar_item } else { t.sidebar };
        // (Out of office is the official client's ring, the ground showing
        // through it, as everywhere else: `people::badge`.)
        let mark = if availability == "OutOfOffice" {
            crate::people::badge(Some(availability), 11.0, ring, t)
        } else {
            col().size(11.0, 11.0).radius(5.5).fill(crate::people::color(Some(availability), t)).border(2.0, ring)
        };
        avatar = avatar.child(mark.key("presence").pin(None, None, Some(-1.0), Some(-1.0)));
    }
    // A person's avatar opens their card when the pointer rests on it
    // (the GPUI app's `person-anchor-{uid}`), under it; the card is asked
    // for as the pointer arrives, so it is usually in by then.
    if let Some(uid) = line.person {
        let (who, name, under) = (uid.to_owned(), line.title.to_owned(), prefixed("person-anchor-", uid));
        let (ask, ask_name) = (uid.to_owned(), line.title.to_owned());
        let anchor = avatar
            .key(under.clone())
            .on_hover_change(move |s: &mut Teams, inside, tx| {
                s.note_avatar_hover(&who, &name, &under, inside);
                s.wake_for_timers(tx);
            });
        avatar = el().child(anchor).on_hover_change(move |s: &mut Teams, inside, _| {
            if inside && ask != s.m.read().me.id {
                s.ensure_people_card(&ask, &ask_name);
            }
        });
    }
    let row = row()
        .w_full()
        .h(52.0)
        .px(8.0)
        .gap(10.0)
        .items_center()
        .radius(t.kit.radius.md)
        .child(avatar)
        .child(col().grow(1.0).min_w(0.0).gap(1.0).child(title).child(preview))
        .child(side);
    let row = t.kit.interactive(row);
    if line.chosen { row.fill(t.row_active) } else { row }
}

/// A channel under its team: `#` (or a lock), its name, and its mute and
/// unread marks. Listed under its team with your chats it stands in from
/// the team's name, its glyph under the team's tile and its name under the
/// team's; in a team's own list it starts at the list's edge. The glyph
/// has a slot of one width, a hash's or a lock's, so the names after them
/// start in one column (the GPUI app's).
fn channel_row(t: &Look, chat: &ChatVm, chosen: bool, listed: bool, waiting: usize) -> El {
    // What waits on you here is there whether or not the channel has
    // anything unread, and whether or not it is muted.
    let lit = waiting > 0 || (chat.unread && !chat.muted);
    let mark = if chat.private_channel { icon(&icons::LOCK, 12.0).color(t.ghost) } else { text("#").font(look::LABEL).color(t.ghost) };
    let mark = row().key("channel-glyph").w(if listed { 20.0 } else { 16.0 }).shrink_by(0.0).justify_center().items_center().child(mark);
    // The channel you're in reads as bright as an unread one, and as firm.
    let name = whole_when_cut(
        t,
        t.name(&chat.title)
            .font(if lit || chosen { look::LABEL_STRONG } else { look::LABEL })
            .color(if lit || chosen { t.sidebar_text } else { t.secondary })
            .truncate()
            .w_full(),
        &chat.title,
    )
    .key("row-title");
    let id = chat.id.clone();
    let channel = ListRow::new(t.shown(&chat.title)).key("channel-row")
        .control_size(ControlSize::Small)
        .leading(mark)
        .title_with(move |_, _| name)
        .selected(chosen)
        .on_press(move |s: &mut Teams, tx: &mut Tx| {
            if s.ui.shell.view != teams_model::AppView::Activity || !s.open_unread_channel(&id, tx) {
                s.open_from_sidebar(&id, tx);
            }
        });
    navigation_row(channel, chat.muted, lit, waiting, t).pl(if listed { 22.0 } else { 10.0 }).pr(10.0)
}

/// Team and channel indicators share the row's target. Kit hides decorative
/// accessories, so announce the same state on the row itself.
fn navigation_row(mut item: ListRow, muted: bool, unread: bool, waiting: usize, t: &Look) -> El {
    let mut status = Vec::new();
    if muted {
        item = item.trailing_accessory(icon(&icons::BELL_OFF, 12.0).color(t.ghost));
        status.push("Muted".to_owned());
    }
    if waiting > 0 {
        item = item.trailing_accessory(crate::activity::waiting_count(waiting, t).key("channel-waiting"));
        status.push(format!("{waiting} waiting on you"));
    } else if unread {
        item = item.trailing_accessory(dot(t));
        status.push("Unread".to_owned());
    }
    let row = item.build(&t.kit).keyboard_focus_only().preserve_focus_on_press(true).press_on_return().h(32.0);
    if status.is_empty() { row } else { row.description(status.join(", ")) }
}

/// The open-or-closed chevron of a section or team.
fn chevron(t: &Look, expanded: bool) -> El {
    let glyph = if expanded { &icons::component::CHEVRON_DOWN } else { &icons::component::CHEVRON_RIGHT };
    icon(glyph, 12.0).color(t.ghost)
}

/// The accent dot of something unread.
fn dot(t: &Look) -> El {
    col().size(7.0, 7.0).radius(3.5).fill(t.accent)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stub_chat(id: &str) -> ChatVm {
        serde_json::from_value(serde_json::json!({
            "id": id, "title": id, "preview": "", "unread": false, "user_id": null, "member_ids": [],
        }))
        .unwrap_or_else(|e| panic!("fixture chat: {e}"))
    }

    #[test]
    fn section_kind_cursor_matches_backward_scan_in_any_order() {
        let rows = vec![
            SideRow::Section { key: "__drafts".into(), label: "Drafts".into(), expanded: true },
            SideRow::Conv(stub_chat("c0")),
            SideRow::Section { key: "fx-pinned".into(), label: "Pinned".into(), expanded: true },
            SideRow::Conv(stub_chat("c1")),
            SideRow::Conv(stub_chat("c2")),
            SideRow::Section { key: "__recent".into(), label: "Other chats".into(), expanded: true },
            SideRow::Conv(stub_chat("c3")),
            SideRow::Conv(stub_chat("c4")),
            SideRow::Section { key: "__teams".into(), label: "Teams".into(), expanded: true },
            SideRow::Conv(stub_chat("c5")),
        ];
        let reference = |i: usize| {
            rows[..i.min(rows.len())]
                .iter()
                .rev()
                .find_map(|r| match r {
                    SideRow::Section { key, .. } => Some(SectionKind::of_key(key)),
                    _ => None,
                })
                .unwrap_or(SectionKind::Other)
        };
        let cursor = Cell::new(None);
        // Forward
        for i in 0..=rows.len() {
            assert_eq!(section_kind_at(&rows, i, &cursor), reference(i), "forward {i}");
        }
        // Reverse
        for i in (0..=rows.len()).rev() {
            assert_eq!(section_kind_at(&rows, i, &cursor), reference(i), "reverse {i}");
        }
        // Alternating jumps across sections
        for i in [7, 3, 9, 1, 6, 4, 0, 8, 5, 2] {
            assert_eq!(section_kind_at(&rows, i, &cursor), reference(i), "jump {i}");
        }
    }

    #[test]
    fn rel_age_matches_expected_buckets() {
        let now = chrono::DateTime::parse_from_rfc3339("2026-10-29T12:00:00Z").expect("valid").with_timezone(&chrono::Utc);
        let check = |iso: &str, want: Option<&str>| {
            assert_eq!(RelAge::parse(iso, now).map(RelAge::format).as_deref(), want, "{iso}");
        };
        check("2026-10-29T12:05:00Z", Some("now"));
        check("2026-10-29T11:59:01Z", Some("now"));
        check("2026-10-29T11:55:00Z", Some("5m"));
        check("2026-10-29T09:30:00Z", Some("2h"));
        check("2026-10-26T12:00:00Z", Some("3d"));
        check("2026-10-01T12:00:00Z", Some("4w"));
        check("not-a-timestamp", None);
    }

    #[test]
    fn is_thread_conv_matches_threads_helper() {
        let conv = crate::threads::thread_conv("19:fx-eng@thread.tacv2", "1761749900001");
        assert!(is_thread_conv(&conv, "19:fx-eng@thread.tacv2", "1761749900001"));
        assert!(!is_thread_conv(&conv, "19:fx-eng@thread.tacv2", "1761749900002"));
        assert!(!is_thread_conv(&conv, "19:fx-ops@thread.tacv2", "1761749900001"));
        assert!(!is_thread_conv("19:fx-eng@thread.tacv2", "19:fx-eng@thread.tacv2", ""));
    }

    #[test]
    fn short_group_title_preserves_distinct_and_duplicate_first_names() {
        assert_eq!(
            short_group_title("Clara Whitmore, Felix Calder, Sloane Avery +2", false, 20).as_deref(),
            Some("Clara, Felix, Sloane +2")
        );
        assert_eq!(short_group_title("Clara Whitmore, Clara Ashford", false, 10), None);
        assert_eq!(short_group_title("Clara Whitmore, Felix Calder", true, 10), None);
        assert_eq!(short_group_title("Clara Whitmore, Felix Calder", false, 40), None);
    }
}
