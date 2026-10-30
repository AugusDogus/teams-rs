//! The sidebar: a virtual list of the cached chats, sections and teams,
//! one plain row each, built only while in view and kept by a memo per row
//! (its version is everything the row draws).

use std::borrow::Cow;

use rune::{Cursor, El, GrowthSpec, ScrollSpec, Tx, col, memo, row, spacer, text};
use teams_model::{ChatVm, SideRow};

use crate::look::{self, Look};
use crate::state::{Pane, RECENT_PAGE, Teams};

/// The GPUI app's sidebar width.
const WIDTH: f32 = 280.0;
/// A chat row's height, and the list's estimate for rows not yet built.
const ROW_H: f32 = 52.0;

pub fn view(s: &Teams) -> El {
    let t = Look::current();
    let title = text("Chat").font(look::HEADING).color(t.text);
    let header = row().key("sidebar-header").w_full().h(44.0).px(18.0).items_center().child(title);
    let body = if s.m.sidebar.is_empty() {
        col().key("sidebar-note").w_full().px(18.0).py(12.0).child(
            text(
                "No cached chats to show: ~/.cache/teams-client/sidebar.json is missing or doesn't parse. \
                 This build only reads what teams-client has cached, so open teams-client once, then this again.",
            )
            .font(look::NOTE)
            .color(t.secondary)
            .wrap()
            .w_full(),
        )
    } else {
        // Rows inset from the sidebar's edges, as the GPUI app's are.
        let rows = col()
            .key("sidebar-rows")
            .w_full()
            .px(10.0)
            .growth(GrowthSpec::default())
            .virtual_rows(s.m.sidebar.rows.len(), ROW_H, |s: &Teams, i| Cow::Owned(row_key(s, i)), build_row)
            .virtual_rows_version(s.m.sidebar.rev);
        col().key("sidebar").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(rows)
    };
    col().key("sidebar-pane").w(WIDTH).h_full().fill(t.sidebar).child(header).child(body)
}

/// A row's key: `h-`, `c-`, `t-` or `ch-` and its id, or `more`.
fn row_key(s: &Teams, i: usize) -> String {
    match s.m.sidebar.rows.get(i) {
        Some(SideRow::Section { key, .. }) => format!("h-{key}"),
        Some(SideRow::Conv(c)) => format!("c-{}", c.id),
        Some(SideRow::Team { id, .. }) => format!("t-{id}"),
        Some(SideRow::Channel(c)) => format!("ch-{}", c.id),
        Some(SideRow::ShowMore { .. }) => "more".to_owned(),
        // Past the end: the count and the rows come from the same state, so
        // only a bug gets here.
        None => format!("gone-{i}"),
    }
}

fn build_row(s: &Teams, i: usize) -> El {
    let key = row_key(s, i);
    let Some(side_row) = s.m.sidebar.rows.get(i) else {
        return col().key(key);
    };
    match side_row {
        SideRow::Section { key: section, label, expanded } => {
            let (section, expanded) = (section.clone(), *expanded);
            memo(key, (label, expanded), || {
                let t = Look::current();
                let label = text(label).font(look::SECTION).color(t.secondary);
                // Sections are open unless closed.
                heading_row(&t, label, expanded, 28.0).on_press(move |s: &mut Teams| s.toggle(&section, true))
            })
        }
        SideRow::Team { id, name, expanded, unread, .. } => {
            let (id, expanded, unread) = (id.clone(), *expanded, *unread);
            memo(key, (name, expanded, unread), || {
                let t = Look::current();
                let label = text(name).font(if unread { look::ROW_TITLE_UNREAD } else { look::ROW_TITLE }).color(t.text);
                // Teams are closed unless opened.
                heading_row(&t, label, expanded, 36.0).child(unread_dot(&t, unread)).on_press(move |s: &mut Teams| s.toggle(&id, false))
            })
        }
        SideRow::Conv(chat) | SideRow::Channel(chat) => {
            let line = ConvLine::of(chat, s.open_id(Pane::Main) == Some(chat.id.as_str()));
            let id = chat.id.clone();
            let open = move |s: &mut Teams, tx: &mut Tx| s.select(Pane::Main, &id, tx);
            memo(key, &line, || conv_row(&line).on_press_tx(open))
        }
        SideRow::ShowMore { remaining } => {
            let next = (*remaining).min(RECENT_PAGE);
            memo(key, next, || {
                let t = Look::current();
                row()
                    .w_full()
                    .h(32.0)
                    .pl(26.0)
                    .items_center()
                    .radius(7.0)
                    .hover(t.row_active)
                    .cursor(Cursor::Pointer)
                    .child(text(format!("Show {next} more")).font(look::ROW_TITLE).color(t.accent))
                    .on_press(|s: &mut Teams| s.show_more_recent())
            })
        }
    }
}

/// What a chat or channel row draws, all of it: the row's memo version.
#[derive(Hash)]
struct ConvLine {
    title: String,
    preview: String,
    /// How long ago its last message came ("5m"), when known.
    when: Option<String>,
    unread: bool,
    muted: bool,
    /// Open in the main pane.
    open: bool,
}

impl ConvLine {
    fn of(chat: &ChatVm, open: bool) -> ConvLine {
        ConvLine {
            title: chat.title.clone(),
            preview: chat.preview.clone(),
            when: chat.last_time.as_deref().and_then(teams_model::vm::rel_time),
            unread: chat.unread,
            muted: chat.muted,
            open,
        }
    }
}

fn conv_row(line: &ConvLine) -> El {
    let t = Look::current();
    let unread = line.unread && !line.muted;
    let title = text(&line.title)
        .font(if unread { look::ROW_TITLE_UNREAD } else { look::ROW_TITLE })
        .color(if line.muted { t.secondary } else { t.text })
        .truncate()
        .shrink();
    let preview = text(&line.preview).font(look::ROW_PREVIEW).color(t.tertiary).truncate().shrink();
    let age = text(line.when.clone().unwrap_or_default()).font(look::META).color(t.ghost);
    let row = row()
        .w_full()
        .h(ROW_H)
        .px(8.0)
        .gap(10.0)
        .items_center()
        .radius(7.0)
        .cursor(Cursor::Pointer)
        .child(col().grow(1.0).min_w(0.0).gap(1.0).child(title).child(preview))
        .child(col().h(36.0).items_end().justify_between().child(unread_dot(&t, unread)).child(age));
    // The open chat's row keeps the hover's tint, as the GPUI app's does.
    if line.open { row.fill(t.row_active) } else { row.hover(t.row_active) }
}

/// A section's or team's row: a chevron and the label.
fn heading_row(t: &Look, label: El, expanded: bool, h: f32) -> El {
    let chevron = text(if expanded { "\u{25BE}" } else { "\u{25B8}" }).font(look::META).color(t.ghost).w(12.0);
    row()
        .w_full()
        .h(h)
        .px(8.0)
        .gap(6.0)
        .items_center()
        .radius(7.0)
        .hover(t.row_active)
        .cursor(Cursor::Pointer)
        .child(chevron)
        .child(label.truncate().shrink())
        .child(spacer())
}

/// The accent dot an unread row carries, or the room for it.
fn unread_dot(t: &Look, unread: bool) -> El {
    let dot = col().w(7.0).h(7.0).radius(3.5);
    if unread { dot.fill(t.accent) } else { dot }
}
