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

use rune::{Drag, El, GrowthSpec, PointerPress, ScrollSpec, TextStyle, Tx, col, el, icon, memo, row, text};
use teams_core::util::PreviewIcon;
use teams_model::{ChatVm, DraftRowVm, SideRow, ThreadRowVm};

use crate::avatar::{self, Face};
use crate::icons;
use crate::look::{self, Look};
use crate::menus::MenuTarget;
use crate::sidebar_drag::{Dragged, DropMark, DropRow, marked, user_section};
use crate::state::{Pane, RECENT_PAGE, Teams};

/// The list's estimate for a row not yet built (a chat's height).
const ROW_H: f32 = 52.0;
/// The kit's sidebar resize grip takes the last six points of the pane.
const RESIZE_GUTTER: f32 = 6.0;

/// The height of the section heading pinned over a scrolled list.
const PINNED_HEADING_H: f32 = 28.0;

/// The list: the scroll viewport `sidebar` over the rows. Once it has
/// scrolled, a hairline ends a row cut by what is above it, the heading of
/// the section scrolled past stays pinned over it so a scrolled list
/// keeps its context, and a short shade stands at its foot while rows go
/// on (the GPUI app's).
pub fn list(s: &Teams) -> El {
    let t = Look::current();
    // Rows inset from the sidebar's edges by the pane's padding, as the
    // GPUI app's are.
    let rows = col()
        .key("sidebar-rows")
        .role("list")
        .label(if s.m.read().sidebar.unread_only { "Unread chats and channels" } else { "Chats and channels" })
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows(s.m.read().sidebar.rows.len(), ROW_H, |s: &Teams, i| Cow::Owned(row_key(s, i)), build_row)
        .virtual_rows_version(s.m.read().sidebar.rev)
        .on_visible_rows(|s: &mut Teams, rows| {
            let pinned = s.note_pinned_section(rows.start);
            s.on_sidebar_rows(rows) || pinned
        });
    let viewport = col().key("sidebar").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(rows);
    let surface = crate::scrollbar::Surface::Sidebar;
    // Whether rows go on below the foot, as the list scrolls and as it
    // was last drawn.
    let below = |at: rune::ScrollPos| if at.offset[1] < at.max[1] - 1.0 { 1.0 } else { 0.0 };
    let more = s.ui.shell.more_below.clone();
    more.set(s.scroll_pos(surface).map_or(0.0, below));
    let viewport = crate::autoscroll::on_middle(s, surface, viewport).on_scroll_offset(move |at| {
        more.set(below(at));
    });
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
    let shade = el()
        .key("sidebar-shade")
        .pin(Some(0.0), None, Some(0.0), Some(0.0))
        .h(22.0)
        .linear_gradient(180.0, [(0.0, t.sidebar.alpha(0.0)), (0.65, t.sidebar)])
        .live_opacity(&s.ui.shell.more_below)
        .inert();
    let frame = col().w_full().grow(1.0).min_h(0.0);
    let list = crate::scrollbar::framed(s, surface, frame, viewport).child(edge).children(pinned).child(shade);
    col().w_full().grow(1.0).min_h(0.0).pr(RESIZE_GUTTER).child(list)
}

impl Teams {
    /// The list shows its rows from `top` down: the section `top` is in,
    /// once that section's own heading is above the view, is the one
    /// pinned. Whether it changed.
    fn note_pinned_section(&mut self, top: usize) -> bool {
        let pinned = {
            let m = self.m.read();
            let rows = &m.sidebar.rows;
            match rows.get(top) {
                // Its own heading heads the view.
                Some(SideRow::Section { .. }) | None => None,
                Some(_) => rows[..top].iter().rev().find_map(|r| match r {
                    SideRow::Section { label, .. } => Some(label.clone()),
                    _ => None,
                }),
            }
        };
        let changed = pinned != self.ui.shell.pinned_section;
        self.ui.shell.pinned_section = pinned;
        changed
    }
}

/// Row `i`'s key.
fn row_key(s: &Teams, i: usize) -> String {
    match s.m.read().sidebar.rows.get(i) {
        Some(r) => side_row_key(r),
        // Past the end: the count and the rows come from the same state, so
        // only a bug gets here.
        None => format!("gone-{i}"),
    }
}

/// A row's key: `h-`, `c-`, `t-` or `ch-` and its id, or `more`.
pub(crate) fn side_row_key(r: &SideRow) -> String {
    match r {
        SideRow::Section { key, .. } => format!("h-{key}"),
        SideRow::Conv(c) => format!("c-{}", c.id),
        SideRow::Team { id, .. } => format!("t-{id}"),
        SideRow::Channel(c) => format!("ch-{}", c.id),
        SideRow::ShowMore { .. } => "more".to_owned(),
        SideRow::Draft(draft) => format!("draft-{}", draft.conversation),
        SideRow::Thread(thread) => format!("thread-{}-{}", thread.channel_id, thread.root_id),
    }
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

fn build_row(s: &Teams, i: usize) -> El {
    let model = s.m.read();
    let key = row_key(s, i);
    let Some(side_row) = model.sidebar.rows.get(i) else {
        return col().key(key);
    };
    let t = Look::current();
    match side_row {
        SideRow::Section { key: section, label, expanded } => {
            let (section, expanded) = (section.clone(), *expanded);
            let mark = s.drop_mark(&key);
            memo(key.clone(), (label, expanded, t.rev, mark), || {
                let name = text(label.to_uppercase()).font(TextStyle::new(11.0, 600.0).tracking(0.7))
                    .color(t.sidebar_muted).truncate().shrink();
                let header = row().w_full().h(32.0).pt(8.0).px(8.0).gap(5.0).items_center().child(name)
                    .child(icon(if expanded { &icons::component::CHEVRON_DOWN } else { &icons::component::CHEVRON_RIGHT }, 11.0).color(t.ghost));
                let (user, recent) = (user_section(&section), section == "__recent");
                let (dragged, row_key, label) = (Dragged::Section { key: section.clone() }, key.clone(), label.clone());
                // Sections are open unless closed.
                let mut slot = slot(34.0, marked(header, mark, &t)).role("button").label(label.clone()).expanded(expanded)
                    .on_press(move |s: &mut Teams, tx: &mut Tx| {
                    s.toggle(&section, true);
                    tx.instant();
                });
                // One of the user's own drags above or below another; it
                // and Recent take a chat.
                if user {
                    let row_key = row_key.clone();
                    slot = slot.on_drag(move |s: &mut Teams, d: &mut Drag, tx: &mut Tx| s.drag_side_row(&dragged, &row_key, &label, d, tx));
                }
                if user || recent {
                    slot = slot.data(DropRow(row_key));
                }
                slot
            })
        }
        SideRow::Team { id, name, expanded, unread, muted } => {
            let (id, expanded, unread, muted) = (id.clone(), *expanded, *unread, *muted);
            // The team the open channel is in: one of the channels listed
            // under it is the one open (the GPUI app's `current`).
            let open = model.open_id(Pane::Main);
            let current = open.is_some_and(|open| {
                model.sidebar.rows.get(i + 1..).unwrap_or_default().iter().take_while(|r| matches!(r, SideRow::Channel(_) | SideRow::Thread(_)))
                    .any(|r| matches!(r, SideRow::Channel(channel) if channel.id == open))
            });
            // Its tile's letters, which no other team's tile shows (the
            // rail's: `spaces::team_tile_labels`).
            let labels = crate::spaces::team_tile_labels(&model.sidebar.teams.iter().map(|team| t.shown(&team.name).into_owned()).collect::<Vec<_>>());
            let letters = model.sidebar.teams.iter().position(|team| team.id == id).and_then(|at| labels.get(at).cloned()).unwrap_or_default();
            memo(key, (name, expanded, unread, muted, current, &letters, t.rev), || {
                // The team you are in, and one with something new, are firm.
                let label = whole_when_cut(&t, t.name(name).font(if current || unread { look::LABEL_STRONG } else { look::LABEL }).color(t.text).truncate().shrink().grow(1.0), name)
                    .key(if current { "row-title-current" } else { "row-title" });
                let menu_id = id.clone();
                let team = t
                    .kit
                    .interactive(row().w_full().h(36.0).px(6.0).gap(6.0).items_center().radius(t.kit.radius.md))
                    .child(chevron(&t, expanded))
                    .child(avatar::team_square(&letters, &id))
                    .child(label)
                    .children(muted.then(|| icon(&icons::BELL_OFF, 12.0).color(t.ghost)))
                    .children(unread.then(|| dot(&t)))
                    // Teams are closed unless opened.
                    .on_press(move |s: &mut Teams, tx: &mut Tx| {
                        s.toggle(&id, false);
                        tx.instant();
                    });
                slot(38.0, team).on_secondary_press(move |s: &mut Teams, p, tx| row_menu(s, &menu_id, MenuTarget::Team, unread, p, tx))
            })
        }
        SideRow::Conv(chat) => {
            if s.ui.layers.rename_dialog.as_ref().is_some_and(|d| d.inline && d.conv == chat.id) {
                return col().key(key).w_full().pl(crate::view::PANE_PAD).pr(crate::view::PANE_PAD - RESIZE_GUTTER)
                    .child(crate::menus::dialogs::inline_rename(s, chat.id.clone(), &t));
            }
            let mut line = ConvLine::of(s, chat, t.rev);
            line.section = s.section_at(i);
            line.mark = s.drop_mark(&key);
            let (id, menu_id, unread) = (chat.id.clone(), chat.id.clone(), chat.unread);
            memo(key.clone(), &line, || {
                let mut slot = slot(52.0, marked(conv_row(&t, &line), line.mark, &t))
                    .on_press(move |s: &mut Teams, tx: &mut Tx| s.open_from_sidebar(&id, tx))
                    .on_secondary_press(move |s: &mut Teams, p, tx| row_menu(s, &menu_id, MenuTarget::Chat, unread, p, tx));
                let section = line.section.as_deref();
                // A chat in one of the user's sections drags; it drops onto
                // another such chat, or onto Recent's.
                if section.is_some_and(user_section) {
                    let (dragged, row_key, label) = (Dragged::Chat { id: chat.id.clone() }, key.clone(), line.title.clone());
                    slot = slot.on_drag(move |s: &mut Teams, d: &mut Drag, tx: &mut Tx| s.drag_side_row(&dragged, &row_key, &label, d, tx));
                }
                if section.is_some_and(|k| user_section(k) || k == "__recent") {
                    let row_key = key.clone();
                    slot = slot.data(DropRow(row_key));
                }
                slot
            })
        }
        SideRow::Channel(chat) => {
            let line = ConvLine::of(s, chat, t.rev);
            let (id, menu_id, unread) = (chat.id.clone(), chat.id.clone(), chat.unread);
            memo(key, &line, || {
                let channel = channel_row(&t, &line).on_press(move |s: &mut Teams, tx: &mut Tx| s.open_from_sidebar(&id, tx));
                slot(32.0, channel).on_secondary_press(move |s: &mut Teams, p, tx| row_menu(s, &menu_id, MenuTarget::Channel, unread, p, tx))
            })
        }
        SideRow::Draft(draft) => {
            let id = draft.conversation.clone();
            let title = draft.chat.as_ref().map_or("A chat not in the sidebar", |chat| chat.title.as_str());
            let face = draft.chat.as_ref().filter(|chat| !teams_model::is_channel(&chat.id)).map(|chat| Face::of(chat, &model.media));
            let said = format!("{} for {}", if draft.reply { "Reply drafted" } else { "Draft" }, t.shown(title));
            slot(ROW_H, draft_row(&t, draft, title, face)).key(key).role("button").label(said)
                .on_press(move |s: &mut Teams, tx: &mut Tx| s.open_draft_chat(&id, tx))
        }
        SideRow::Thread(thread) => {
            let listed = model.sidebar.shown_team(&model.prefs).is_none();
            // The thread open beside the chat now (the rows are made
            // again only when the list changes, not when a thread opens).
            let conv = crate::threads::thread_conv(&thread.channel_id, &thread.root_id);
            let open = s.ui.shell.view == teams_model::AppView::Chat && model.open_id(Pane::Thread) == Some(conv.as_str());
            thread_row(&t, thread, listed, open).key(key)
        }
        SideRow::ShowMore { remaining } => {
            let next = (*remaining).min(RECENT_PAGE);
            memo(key, (next, t.rev), || {
                let more = t
                    .kit
                    .interactive(row().w_full().h(32.0).pl(40.0).pr(8.0).items_center().radius(t.kit.radius.md))
                    .child(text(format!("Show {next} more")).font(look::LABEL).color(t.accent_text))
                    .on_press(|s: &mut Teams, tx: &mut Tx| {
                        s.show_more_recent();
                        tx.instant();
                    });
                slot(34.0, more)
            })
        }
    }
}

/// A chat with drafts suggested for it, as the GPUI app's
/// `render_draft_row`: a chat's row, its own face (`face`), a channel's
/// `#` on a tile, and the notebook's tile only for a chat the sidebar
/// doesn't list; its first draft's words where the last message's would
/// be, and how many more it has.
fn draft_row(t: &Look, draft: &DraftRowVm, title: &str, face: Option<Face>) -> El {
    let glyph = if draft.reply { &icons::REPLY } else { &icons::NOTEBOOK_PEN };
    let tile = |inside: El| el().key("draft-tile").size(32.0, 32.0).shrink_by(0.0).center().radius(t.kit.radius.md).fill(t.sidebar_item).child(inside);
    let picture = match (face, &draft.chat) {
        (Some(face), _) => el().key("draft-face").size(32.0, 32.0).shrink_by(0.0).child(face.el(32.0)),
        (None, Some(_)) => tile(text("#").font(TextStyle::new(15.0, 440.0)).color(t.secondary)),
        (None, None) => tile(icon(&icons::NOTEBOOK_PEN, 15.0).color(t.secondary)),
    };
    let preview = row().min_w(0.0).gap(4.0).items_center()
        .child(icon(glyph, 12.0).color(t.tertiary))
        .child(text(&draft.line).font(look::ROW_PREVIEW).color(t.tertiary).grow(1.0).min_w(0.0).truncate())
        .children((draft.count > 1).then(|| text(format!("+{}", draft.count - 1)).font(look::AGE).color(t.tertiary)));
    let name = match &draft.chat {
        Some(_) => whole_when_cut(t, t.name(title).font(look::ROW_TITLE).color(t.sidebar_text).truncate(), title),
        None => text(title).font(look::ROW_TITLE).color(t.sidebar_text).truncate(),
    };
    t.kit.interactive(row().w_full().h(50.0).px(8.0).gap(10.0).items_center().radius(t.kit.radius.md))
        .child(picture)
        .child(col().grow(1.0).min_w(0.0).gap(1.0)
            .child(name)
            .child(preview))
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
        .color(if lit || open { t.sidebar_text } else { t.secondary }).truncate().shrink().grow(1.0), &thread.title);
    let plate = row().key("thread-plate").grow(1.0).min_w(0.0).h(THREAD_ROW_H - 2.0).my(1.0).pl(7.0).pr(10.0).gap(8.0).items_center().radius(t.kit.radius.md)
        .child(words)
        .children(lit.then(|| dot(t)));
    let (channel, root) = (thread.channel_id.clone(), thread.root_id.clone());
    let said = if lit { format!("{}, unread", t.shown(&thread.title)) } else { t.shown(&thread.title).into_owned() };
    let plate = self::lit(t, plate, open).role("button").label(said).on_press(move |s: &mut Teams, tx: &mut Tx| {
        s.open_from_sidebar(&channel, tx);
        s.open_thread_from_pill(&root, tx);
        s.jump_to_message(Pane::Main, &root);
    });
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
    if titled || title.chars().count() <= room || !title.contains(", ") {
        return None;
    }
    let (names, more) = match title.rsplit_once(" +") {
        Some((names, more)) if !more.is_empty() && more.chars().all(|c| c.is_ascii_digit()) => (names, Some(more)),
        _ => (title, None),
    };
    let firsts: Vec<&str> = names.split(", ").filter_map(|name| name.split_whitespace().next()).collect();
    let distinct = firsts.iter().collect::<std::collections::HashSet<_>>().len() == firsts.len();
    distinct.then(|| match more {
        Some(more) => format!("{} +{more}", firsts.join(", ")),
        None => firsts.join(", "),
    })
}

/// A secondary press on a row at `p`: its menu (`menus::sidebar`),
/// popping in from the press as the GPUI app's popovers do (nothing else
/// changes, so nothing else moves).
fn row_menu(s: &mut Teams, id: &str, target: MenuTarget, unread: bool, p: PointerPress, _tx: &mut Tx) {
    s.open_sidebar_menu(id, target, unread, (p.x, p.y));
}

/// What a chat or channel row draws, all of it: the row's memo version.
#[derive(Hash)]
struct ConvLine {
    title: String,
    preview: String,
    /// Drawn before the preview's text when the last message was media.
    media: Option<Media>,
    face: Face,
    /// The person a 1:1's avatar is, whose card resting the pointer on it
    /// opens.
    person: Option<String>,
    /// A person's presence, once the service has said: the dot on their
    /// avatar.
    presence: Option<String>,
    /// How long ago its last message came ("5m"), when known.
    when: Option<String>,
    unread: bool,
    muted: bool,
    private: bool,
    /// Open in the chat view, or the filter's keyboard is on it.
    chosen: bool,
    /// The chat's title is its own, not its members' names.
    titled: bool,
    /// The letters a title has room for at the list's width.
    room: usize,
    /// A channel listed under its team with your chats, not in a team's
    /// own list.
    listed: bool,
    /// A call is known to be running in it.
    live: bool,
    /// What is waiting on you in it (a mention, a reply): the count its
    /// team's tile carries, on the channel it is in.
    waiting: usize,
    look: u64,
    /// The section it is listed under (its drags and drops), and what a
    /// drag over it draws.
    section: Option<String>,
    mark: Option<DropMark>,
}

impl ConvLine {
    fn of(s: &Teams, chat: &ChatVm, look: u64) -> ConvLine {
        let model = s.m.read();
        let open = s.ui.shell.view == teams_model::AppView::Chat && s.open_id(Pane::Main).as_deref() == Some(chat.id.as_str());
        // In streamer mode the names the window knows of are scrambled in
        // the last message's line.
        let preview = match model.prefs.streamer_mode {
            true => crate::streamer::scramble_names(&chat.preview, &s.known_names(Pane::Main)),
            false => chat.preview.clone(),
        };
        ConvLine {
            title: chat.title.clone(),
            preview,
            media: chat.preview_icon.map(|kind| match kind {
                PreviewIcon::Image => Media::Image,
                PreviewIcon::File => Media::File,
                PreviewIcon::Video => Media::Video,
            }),
            face: Face::of(chat, &model.media),
            person: chat.user_id.clone(),
            presence: chat.user_id.as_deref().and_then(|id| model.people.of(id)).map(str::to_owned),
            when: chat.last_time.as_deref().and_then(teams_model::vm::rel_time),
            unread: chat.unread,
            muted: chat.muted,
            private: chat.private_channel,
            chosen: open || s.filter_highlight().as_deref() == Some(chat.id.as_str()),
            titled: chat.titled,
            // (The GPUI app's estimate, from the sidebar's width.)
            room: ((s.ui.shell.sidebar_w() - 109.0) / 6.4).max(0.0) as usize,
            listed: model.sidebar.shown_team(&model.prefs).is_none(),
            // The call known to be running: the open chat's (the GPUI
            // app's `open_chat_is_live`).
            live: model.call.live_meeting.is_some() && model.open_id(Pane::Main) == Some(chat.id.as_str()),
            waiting: if teams_model::is_channel(&chat.id) { model.waiting_in(&chat.id) } else { 0 },
            look,
            section: None,
            mark: None,
        }
    }
}

/// A preview's media mark (teams-core's `PreviewIcon`, which doesn't hash).
#[derive(Clone, Copy, Hash)]
enum Media {
    Image,
    File,
    Video,
}

/// A chat: its avatar, title over its last message, and its age under the
/// unread dot.
fn conv_row(t: &Look, line: &ConvLine) -> El {
    // A chat you have read rests a step greyer, so an unread one is told
    // by its brightness as well as its weight; the open one is as bright
    // (the GPUI app's).
    let ink = if line.unread || line.chosen { t.sidebar_text } else { t.sidebar_text.mix(t.secondary, 0.6) };
    let short = short_group_title(&line.title, line.titled, line.room);
    let title = t
        .name(short.as_deref().unwrap_or(&line.title))
        .font(if line.unread { look::ROW_TITLE_UNREAD } else { look::ROW_TITLE })
        .color(ink)
        .truncate()
        .shrink();
    // A name the list cuts is whole under the pointer; one shortened to
    // first names always.
    let title = match short {
        Some(_) if !t.streamer => title.help(line.title.as_str()),
        _ => whole_when_cut(t, title, &line.title),
    }
    .key("row-title");
    // The preview well under the title, so the list reads as names; an
    // unread one a step brighter.
    let said = if line.unread { t.sidebar_text } else { t.tertiary };
    let preview = match line.media {
        None => text(&line.preview).font(look::ROW_PREVIEW).color(said).truncate().shrink(),
        Some(kind) => {
            // "You: " stays in front of the icon.
            let (prefix, rest) = line.preview.strip_prefix("You: ").map(|r| ("You: ", r)).unwrap_or(("", line.preview.as_str()));
            let glyph = match kind {
                Media::Image => &icons::IMAGE,
                Media::File => &icons::PAPERCLIP,
                Media::Video => &icons::VIDEO,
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
        true => icon(&icons::VIDEO, 14.0).color(t.success).key("row-live").role("image").label("Call in progress"),
        false => text(line.when.clone().unwrap_or_default()).font(look::AGE).color(t.tertiary),
    };
    let side = col().h(36.0).items_end().justify_between().child(if line.unread { dot(t) } else { el() }).child(age);
    let mut avatar = el().size(32.0, 32.0).child(line.face.el(32.0));
    // A person's presence, as the official client shows it: a dot ringed
    // in the row's ground at the avatar's foot.
    if let Some(availability) = &line.presence {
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
    if let Some(uid) = &line.person {
        let (who, name, under) = (uid.clone(), line.title.clone(), format!("person-anchor-{uid}"));
        let (ask, ask_name) = (uid.clone(), line.title.clone());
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
    lit(t, row, line.chosen)
}

/// A channel under its team: `#` (or a lock), its name, and its mute and
/// unread marks. Listed under its team with your chats it stands in from
/// the team's name, its glyph under the team's tile and its name under the
/// team's; in a team's own list it starts at the list's edge. The glyph
/// has a slot of one width, a hash's or a lock's, so the names after them
/// start in one column (the GPUI app's).
fn channel_row(t: &Look, line: &ConvLine) -> El {
    // What waits on you here is there whether or not the channel has
    // anything unread, and whether or not it is muted.
    let lit = line.waiting > 0 || (line.unread && !line.muted);
    let mark = if line.private { icon(&icons::LOCK, 12.0).color(t.ghost) } else { text("#").font(look::LABEL).color(t.ghost) };
    let mark = row().key("channel-glyph").w(if line.listed { 20.0 } else { 16.0 }).shrink_by(0.0).justify_center().items_center().child(mark);
    // The channel you're in reads as bright as an unread one, and as firm.
    let name = whole_when_cut(
        t,
        t.name(&line.title)
            .font(if lit || line.chosen { look::LABEL_STRONG } else { look::LABEL })
            .color(if lit || line.chosen { t.sidebar_text } else { t.secondary })
            .truncate()
            .shrink()
            .grow(1.0),
        &line.title,
    )
    .key("row-title");
    let row = row()
        .w_full()
        .h(30.0)
        .pl(if line.listed { 22.0 } else { 10.0 })
        .pr(10.0)
        .gap(8.0)
        .items_center()
        .radius(t.kit.radius.md)
        .child(mark)
        .child(name)
        .children(line.muted.then(|| icon(&icons::BELL_OFF, 12.0).color(t.ghost)))
        // The number as the tile has it; with none, the dot of something
        // unread.
        .children((line.waiting > 0).then(|| crate::activity::waiting_count(line.waiting, t).key("channel-waiting")))
        .children((line.waiting == 0 && lit).then(|| dot(t)));
    self::lit(t, row, line.chosen)
}

/// A chat's or channel's row under the kit's washes (a `SidebarRow`'s):
/// the open one, or the one the filter's keyboard is on, on the pressed
/// fill.
fn lit(t: &Look, row: El, chosen: bool) -> El {
    let row = t.kit.interactive(row);
    if chosen { row.fill(t.row_active) } else { row }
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
