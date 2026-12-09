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
use teams_model::{ChatVm, DraftRowVm, SideRow};

use crate::avatar::{self, Face};
use crate::icons;
use crate::look::{self, Look};
use crate::menus::MenuTarget;
use crate::sidebar_drag::{DropMark, Dragged, marked, user_section};
use crate::state::{Pane, RECENT_PAGE, Teams};

/// The list's estimate for a row not yet built (a chat's height).
const ROW_H: f32 = 52.0;
/// The kit's sidebar resize grip takes the last six points of the pane.
const RESIZE_GUTTER: f32 = 6.0;

/// The list: the scroll viewport `sidebar` over the rows.
pub fn list(s: &Teams) -> El {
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
        .on_visible_rows(|s: &mut Teams, rows| s.on_sidebar_rows(rows));
    let viewport = col().key("sidebar").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(rows);
    let surface = crate::scrollbar::Surface::Sidebar;
    let list = crate::scrollbar::framed(s, surface, col().w_full().grow(1.0).min_h(0.0), crate::autoscroll::on_middle(s, surface, viewport));
    col().w_full().grow(1.0).min_h(0.0).pr(RESIZE_GUTTER).child(list)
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
                    .on_press_tx(move |s: &mut Teams, tx: &mut Tx| {
                    s.toggle(&section, true);
                    tx.instant();
                });
                // One of the user's own drags above or below another; it
                // and Recent take a chat.
                if user {
                    let row_key = row_key.clone();
                    slot = slot.on_drag(move |s: &mut Teams, d: &mut Drag, _: &mut Tx| s.drag_side_row(&dragged, &row_key, &label, d));
                }
                if user || recent {
                    slot = slot.on_hover_change(move |s: &mut Teams, inside, tx| s.side_row_hovered(&row_key, inside, tx));
                }
                slot
            })
        }
        SideRow::Team { id, name, expanded, unread, muted } => {
            let (id, expanded, unread, muted) = (id.clone(), *expanded, *unread, *muted);
            memo(key, (name, expanded, unread, muted, t.rev), || {
                let label = t.name(name).font(if unread { look::LABEL_STRONG } else { look::LABEL }).color(t.text).truncate().shrink().grow(1.0);
                let menu_id = id.clone();
                let team = t
                    .kit
                    .interactive(row().w_full().h(36.0).px(6.0).gap(6.0).items_center().radius(t.kit.radius.md))
                    .child(chevron(&t, expanded))
                    .child(avatar::team_square(name, &id))
                    .child(label)
                    .children(muted.then(|| icon(&icons::BELL_OFF, 12.0).color(t.ghost)))
                    .children(unread.then(|| dot(&t)))
                    // Teams are closed unless opened.
                    .on_press_tx(move |s: &mut Teams, tx: &mut Tx| {
                        s.toggle(&id, false);
                        tx.instant();
                    });
                slot(38.0, team).on_secondary_press(move |s: &mut Teams, p, tx| row_menu(s, &menu_id, MenuTarget::Team, unread, p, tx))
            })
        }
        SideRow::Conv(chat) => {
            let mut line = ConvLine::of(s, chat, t.rev);
            line.section = s.section_at(i);
            line.mark = s.drop_mark(&key);
            let (id, menu_id, unread) = (chat.id.clone(), chat.id.clone(), chat.unread);
            memo(key.clone(), &line, || {
                let mut slot = slot(52.0, marked(conv_row(&t, &line), line.mark, &t))
                    .on_press_tx(move |s: &mut Teams, tx: &mut Tx| s.open_from_sidebar(&id, tx))
                    .on_secondary_press(move |s: &mut Teams, p, tx| row_menu(s, &menu_id, MenuTarget::Chat, unread, p, tx));
                let section = line.section.as_deref();
                // A chat in one of the user's sections drags; it drops onto
                // another such chat, or onto Recent's.
                if section.is_some_and(user_section) {
                    let (dragged, row_key, label) = (Dragged::Chat { id: chat.id.clone() }, key.clone(), line.title.clone());
                    slot = slot.on_drag(move |s: &mut Teams, d: &mut Drag, _: &mut Tx| s.drag_side_row(&dragged, &row_key, &label, d));
                }
                if section.is_some_and(|k| user_section(k) || k == "__recent") {
                    let row_key = key.clone();
                    slot = slot.on_hover_change(move |s: &mut Teams, inside, tx| s.side_row_hovered(&row_key, inside, tx));
                }
                slot
            })
        }
        SideRow::Channel(chat) => {
            let line = ConvLine::of(s, chat, t.rev);
            let (id, menu_id, unread) = (chat.id.clone(), chat.id.clone(), chat.unread);
            memo(key, &line, || {
                let channel = channel_row(&t, &line).on_press_tx(move |s: &mut Teams, tx: &mut Tx| s.open_from_sidebar(&id, tx));
                slot(32.0, channel).on_secondary_press(move |s: &mut Teams, p, tx| row_menu(s, &menu_id, MenuTarget::Channel, unread, p, tx))
            })
        }
        SideRow::Draft(draft) => {
            let id = draft.conversation.clone();
            let title = draft.chat.as_ref().map_or("A chat not in the sidebar", |chat| chat.title.as_str());
            slot(ROW_H, draft_row(&t, draft, title)).key(key).role("button").label(format!("Draft for {}", t.shown(title)))
                .on_press_tx(move |s: &mut Teams, tx: &mut Tx| s.open_draft_chat(&id, tx))
        }
        SideRow::Thread(thread) => {
            let (channel, root) = (thread.channel_id.clone(), thread.root_id.clone());
            let title = if t.streamer { t.name(&thread.title) } else { text(&thread.title) };
            let item = row().px(24.0).gap(6.0).items_center().child(title.font(t.kit.ty.small).color(if thread.unread { t.text } else { t.secondary }).truncate());
            slot(28.0, item).key(key).role("button").label(thread.title.clone()).on_press_tx(move |s: &mut Teams, tx: &mut Tx| {
                s.open_from_sidebar(&channel, tx);
                s.open_thread_from_pill(&root, tx);
                s.jump_to_message(Pane::Main, &root);
            })
        }
        SideRow::ShowMore { remaining } => {
            let next = (*remaining).min(RECENT_PAGE);
            memo(key, (next, t.rev), || {
                let more = t
                    .kit
                    .interactive(row().w_full().h(32.0).pl(40.0).pr(8.0).items_center().radius(t.kit.radius.md))
                    .child(text(format!("Show {next} more")).font(look::LABEL).color(t.accent_text))
                    .on_press_tx(|s: &mut Teams, tx: &mut Tx| {
                        s.show_more_recent();
                        tx.instant();
                    });
                slot(34.0, more)
            })
        }
    }
}

fn draft_row(t: &Look, draft: &DraftRowVm, title: &str) -> El {
    let glyph = if draft.reply { &icons::REPLY } else { &icons::NOTEBOOK_PEN };
    let plate = el().size(32.0, 32.0).shrink_by(0.0).center().radius(t.kit.radius.md).fill(t.sidebar_item)
        .child(icon(&icons::NOTEBOOK_PEN, 15.0).color(t.secondary));
    let preview = row().min_w(0.0).gap(4.0).items_center()
        .child(icon(glyph, 12.0).color(t.tertiary))
        .child(text(&draft.line).font(look::ROW_PREVIEW).color(t.tertiary).grow(1.0).min_w(0.0).truncate())
        .children((draft.count > 1).then(|| text(format!("+{}", draft.count - 1)).font(look::AGE).color(t.tertiary)));
    t.kit.interactive(row().w_full().h(50.0).px(8.0).gap(10.0).items_center().radius(t.kit.radius.md))
        .child(plate)
        .child(col().grow(1.0).min_w(0.0).gap(1.0)
            .child(t.name(title).font(look::ROW_TITLE).color(t.sidebar_text).truncate())
            .child(preview))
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
    let title = t
        .name(&line.title)
        .font(if line.unread { look::ROW_TITLE_UNREAD } else { look::ROW_TITLE })
        .color(t.sidebar_text)
        .truncate()
        .shrink();
    let preview = match line.media {
        None => text(&line.preview).font(look::ROW_PREVIEW).color(t.sidebar_muted).truncate().shrink(),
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
                .children((!prefix.is_empty()).then(|| text(prefix).font(look::ROW_PREVIEW).color(t.tertiary)))
                .child(icon(glyph, 13.0).color(t.tertiary))
                .child(text(rest).font(look::ROW_PREVIEW).color(t.tertiary).truncate().shrink())
        }
    };
    let age = text(line.when.clone().unwrap_or_default()).font(look::AGE).color(t.tertiary);
    let side = col().h(36.0).items_end().justify_between().child(if line.unread { dot(t) } else { el() }).child(age);
    let mut avatar = el().size(32.0, 32.0).child(line.face.el(32.0));
    // A person's presence, as the official client shows it: a dot ringed
    // in the row's ground at the avatar's foot.
    if let Some(availability) = &line.presence {
        let ring = if line.chosen { t.sidebar_item } else { t.sidebar };
        avatar = avatar.child(
            col()
                .key("presence")
                .size(11.0, 11.0)
                .radius(5.5)
                .fill(crate::people::color(Some(availability), t))
                .border(2.0, ring)
                .pin(None, None, Some(-1.0), Some(-1.0)),
        );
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
/// unread marks.
fn channel_row(t: &Look, line: &ConvLine) -> El {
    let lit = line.unread && !line.muted;
    let mark = if line.private { icon(&icons::LOCK, 12.0).color(t.ghost) } else { text("#").font(look::LABEL).color(t.ghost) };
    let name = t
        .name(&line.title)
        .font(if lit { look::LABEL_STRONG } else { look::LABEL })
        .color(if lit { t.sidebar_text } else { t.secondary })
        .truncate()
        .shrink()
        .grow(1.0);
    let row = row()
        .w_full()
        .h(30.0)
        .pl(30.0)
        .pr(8.0)
        .gap(6.0)
        .items_center()
        .radius(t.kit.radius.md)
        .child(mark)
        .child(name)
        .children(line.muted.then(|| icon(&icons::BELL_OFF, 12.0).color(t.ghost)))
        .children(lit.then(|| dot(t)));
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
