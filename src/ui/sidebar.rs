//! The sidebar (header, actions, the virtualized chat/teams list, footer) as
//! its own view, rendered from a snapshot of the app's state rather than by
//! reading the app. That keeps it a *cached* view: gpui reuses its layout
//! and paint on every frame in which the snapshot didn't change, so a
//! scrolling transcript no longer re-lays out the sidebar sixty times a
//! second. Anything that should change what the sidebar shows goes through
//! [`SidebarData`]; `AppRoot` rebuilds it each frame and pushes it here only
//! when it differs.

use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;

use gpui::prelude::*;
use gpui::{
    div, px, size, AnimationExt as _, AnyElement, Context, FontWeight, InteractiveElement, IntoElement,
    ListSizingBehavior, ParentElement, Pixels, Render, SharedString, Size,
    StatefulInteractiveElement, Styled, WeakEntity, Window,
};
use gpui_component::input::{Input, InputState};
use gpui_component::{h_flex, v_flex, v_virtual_list, Icon, IconName, VirtualListScrollHandle};

use super::a11y::Named as _;
use super::app::{rel_time, ActivityCard, AppRoot, CardKind, ChatDrop, ChatVm, SideRow, ThreadRowVm, RECENT_PAGE};
use super::icons::icon as svg_icon;
use super::look::Look;
use super::scrollbar::ScrollbarState;
use crate::theme::{corner, Theme};
use crate::util::PreviewIcon;

pub const SIDEBAR_W: f32 = 280.;

/// One meeting in the calendar's sidebar agenda.
#[derive(Clone, PartialEq)]
pub struct AgendaItem {
    pub id: String,
    /// Its day's heading, on the day's first meeting ("Today").
    pub heading: Option<String>,
    /// "9:00 – 9:30 AM", or "All day".
    pub when: String,
    pub title: String,
    /// It has ended.
    pub past: bool,
    /// It is on now.
    pub now: bool,
    pub cancelled: bool,
    /// It is on a shared calendar, not the user's own: its bar is that
    /// calendar's colour, as its card's edge is on the grid.
    pub shared: bool,
    /// How you answered it ("Accepted", "Not answered"), beside its time.
    pub response: &'static str,
    /// Its join link, while it is on or within five minutes of starting:
    /// its row has Join.
    pub join: Option<String>,
    /// The meeting's whole name, for the call it joins.
    pub join_name: String,
    /// Its group's heading ("2 overlapping · 9:30 – 10:30 AM"), on the
    /// first of the meetings that overlap; and whether it is one of them.
    pub conflict: Option<String>,
    pub in_conflict: bool,
}

/// What the sidebar lists: your own chats (the strip's first tile), or
/// one team's channels (that team's tile).
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum SidebarSpace {
    #[default]
    Home,
    Team(String),
}

/// Something waiting on you (a mention, a reply, an invitation not yet
/// read), as the sidebar lists it over the chats.
#[derive(Clone, Debug, PartialEq)]
pub struct WaitingRow {
    /// Its place in the activity feed, which opening it goes by.
    pub ix: usize,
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

/// A chat with drafts a feed suggests for it, as the sidebar lists it over
/// the chats (`AppRoot::draft_rows`).
#[derive(Clone, PartialEq)]
pub struct DraftRow {
    pub conversation: String,
    /// The chat, where the sidebar knows it.
    pub chat: Option<ChatVm>,
    /// Its first draft's title or first words.
    pub line: String,
    /// That draft answers a message.
    pub reply: bool,
    /// How many drafts wait for this chat.
    pub count: usize,
}

/// Everything the sidebar draws from.
#[derive(Clone, PartialEq)]
pub struct SidebarData {
    pub rows: Vec<SideRow>,
    /// The rows are what is unread alone (beside the Activity feed).
    pub unread_only: bool,
    pub selected: Option<String>,
    /// The chat view is showing (so the selected chat's row is highlighted).
    pub chat_view: bool,
    pub calendar_active: bool,
    /// The month grid under the Calendar row while the calendar shows.
    pub mini_month: Option<MiniMonth>,
    pub activity_active: bool,
    /// Something is unread (what the launcher's badge counts): the bell
    /// carries a dot.
    pub activity_badge: bool,
    /// Unread activity (mentions, replies, reactions, notices): the count
    /// on the Activity row, where the notices that had been cards are.
    pub activity_count: usize,
    /// What the list holds, and the team's name when it is a team's.
    pub space: SidebarSpace,
    pub team_name: Option<String>,
    /// What is waiting on you, newest first, and how many more there are
    /// than are listed.
    pub waiting: Vec<WaitingRow>,
    pub waiting_more: usize,
    /// How many of all that is waiting on you are in each conversation:
    /// the number on a channel's row, which its team's tile adds up.
    pub waiting_in: HashMap<String, usize>,
    /// The chats a draft feed has drafts for, and what the feed calls
    /// itself.
    pub drafts: Vec<DraftRow>,
    pub drafts_from: String,
    /// The meetings of the days shown, in the calendar's sidebar (none
    /// outside it), and those days as a heading ("Nov 9 – 13").
    pub agenda: Option<Vec<AgendaItem>>,
    pub agenda_span: String,
    /// It starts from now (today is its first day, what has ended left
    /// out): headed "Upcoming", not "Agenda".
    pub agenda_upcoming: bool,
    pub recordings_active: bool,
    /// Unread activities for the notification stack, newest first.
    pub activity_cards: Vec<ActivityCard>,
    /// The search field's state (the app owns it; typing filters the rows).
    pub search: gpui::Entity<InputState>,
    /// The caps of the shortcut that goes to the search field, shown in
    /// it while it is idle.
    pub search_keys: Vec<String>,
    /// The match the keyboard is on while filtering, to paint as active.
    pub highlight: Option<String>,
    pub look: Look,
    pub my_id: String,
    pub my_name: String,
    /// Our availability ("Available", "Busy", …), for the footer's dot.
    pub my_availability: Option<String>,
    /// Others' availability by object id, for the dots on 1:1 rows.
    pub presence: HashMap<String, String>,
    /// The chats known to have a call running.
    pub live: std::collections::HashSet<String>,
    /// The chat list is being (re)loaded, and has been for a moment.
    pub loading: bool,
}

/// The sidebar's small month: which month, today, and the days the grid
/// is showing.
#[derive(Clone, PartialEq)]
pub struct MiniMonth {
    pub month: chrono::NaiveDate,
    pub today: chrono::NaiveDate,
    pub range_start: chrono::NaiveDate,
    pub range_end: chrono::NaiveDate,
    /// Its grid of days is shown. In the calendar's pane it folds to its
    /// title, the room going to the agenda (a click on the title opens it).
    pub open: bool,
}

/// A chat row being dragged: rows above it take the drop before them,
/// rows below it after them.
#[derive(Clone)]
struct DraggedChat {
    id: String,
    title: String,
    row: usize,
}

/// A section header being dragged, likewise.
#[derive(Clone)]
struct DraggedSection {
    key: String,
    label: String,
    row: usize,
}

/// What follows the pointer during a drag: the row's name in a pill.
struct DragGhost {
    label: SharedString,
}

impl Render for DragGhost {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::current(cx);
        div()
            .px(px(10.))
            .py(px(6.))
            .rounded(px(7.))
            .bg(t.overlay_strong)
            .border_1()
            .border_color(t.border_strong)
            .shadow_md()
            .text_size(px(13.))
            .text_color(t.text)
            .child(self.label.clone())
    }
}

/// The user's sections can be dragged and dropped into; the built-in
/// groups (Recent, Teams and channels) keep their keys prefixed.
fn user_section(key: &str) -> bool {
    !key.starts_with("__")
}

pub struct SidebarView {
    app: WeakEntity<AppRoot>,
    data: SidebarData,
    scroll: VirtualListScrollHandle,
    bar: Rc<ScrollbarState>,
    /// When this view last rebuilt its element tree (for the debug outline).
    pub last_render: Instant,
    /// The notification stack is fanned out (the pointer is over it).
    stack_open: bool,
    /// The card under the pointer, whose dismiss button shows.
    hovered_card: Option<String>,
    /// The width the app draws it at (`Prefs::sidebar_w`).
    width: f32,
}

impl SidebarView {
    pub fn new(app: WeakEntity<AppRoot>, data: SidebarData, scroll: VirtualListScrollHandle, bar: Rc<ScrollbarState>) -> Self {
        Self { app, data, scroll, bar, last_render: Instant::now(), stack_open: false, hovered_card: None, width: SIDEBAR_W }
    }

    /// Take a fresh snapshot; re-render only if it differs.
    pub fn set_width(&mut self, width: f32, cx: &mut Context<Self>) {
        if (self.width - width).abs() > 0.5 {
            self.width = width;
            cx.notify();
        }
    }

    pub fn set_data(&mut self, data: SidebarData, cx: &mut Context<Self>) {
        if data != self.data {
            self.data = data;
            cx.notify();
        }
    }

    /// Something outside the snapshot moved (the scroll offset, the theme).
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        cx.notify();
    }

    fn with_app(&self, cx: &mut Context<Self>, f: impl FnOnce(&mut AppRoot, &mut Context<AppRoot>)) {
        // The sidebar is the main window's: what it opens, opens there.
        let _ = self.app.update(cx, |app, cx| {
            app.enter(super::app::Pane::Main);
            f(app, cx)
        });
    }

    /// The month under the Calendar row: the grid's days marked, today
    /// ringed; a day opens the grid there, the arrows walk the months.
    fn render_mini_month(&self, m: MiniMonth, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        use chrono::Datelike as _;
        let hover_bg = t.overlay;
        // Inset as the rows above are, its title under their icons.
        // (A day's disc is 22 in its cell: the grid is set out past the
        // sidebar's text edge by what is left over, so the first and last
        // days' discs stand at that edge, under the month's name.)
        let cell_w = (self.width - 2. * TEXT_EDGE + 2. * MINI_OUT) / 7.;
        let header = h_flex()
            .h(px(26.))
            .items_center()
            .justify_between()
            .child(
                // In the pane the title opens and folds the month.
                h_flex()
                    .id("mini-title")
                    .gap(px(5.))
                    .items_center()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.text)
                    .child(m.month.format("%B %Y").to_string()),
            )
            .when(m.open, |d| {
                d.child(
                    h_flex()
                        .child(
                            glyph_button("mini-prev", svg_icon("chevron-up", 14., t.text_secondary), false, t)
                                .a11y_button("Previous month")
                                .on_click(cx.listener(|this, _, _, cx| this.with_app(cx, |app, cx| app.cal_mini_shift(false, cx)))),
                        )
                        .child(
                            glyph_button("mini-next", svg_icon("chevron-down", 14., t.text_secondary), false, t)
                                .a11y_button("Next month")
                                .on_click(cx.listener(|this, _, _, cx| this.with_app(cx, |app, cx| app.cal_mini_shift(true, cx)))),
                        ),
                )
            });
        if !m.open {
            return v_flex().px(px(TEXT_EDGE)).pb(px(4.)).child(header).into_any_element();
        }
        let mut grid = v_flex().gap(px(1.)).mx(px(-MINI_OUT));
        grid = grid.child(h_flex().children(["S", "M", "T", "W", "T", "F", "S"].into_iter().map(|d| {
            div().w(px(cell_w)).h(px(18.)).flex().items_center().justify_center().text_size(px(10.)).text_color(t.text_tertiary).child(d)
        })));
        let lead = m.month.weekday().num_days_from_sunday() as i64;
        let mut day = m.month - chrono::Duration::days(lead);
        for _ in 0..6 {
            let mut week = h_flex();
            for _ in 0..7 {
                let in_month = day.month() == m.month.month();
                let shown = day >= m.range_start && day < m.range_end;
                let is_today = day == m.today;
                let pick = day;
                week = week.child(
                    div()
                        .id(SharedString::from(format!("mini-{day}")))
                        .a11y_button(day.format("%A, %B %-d, %Y").to_string())
                        .w(px(cell_w))
                        .h(px(24.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .when(shown, |d| d.bg(t.sidebar_item_background))
                        .child(
                            div()
                                .size(px(22.))
                                .rounded_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(11.5))
                                .text_color(if is_today { gpui::white() } else if in_month { t.text } else { t.text_ghost })
                                .when(is_today, |d| d.bg(t.accent))
                                .when(!is_today, |d| d.hover(move |d| d.bg(hover_bg)))
                                .child(format!("{}", day.day())),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| this.with_app(cx, |app, cx| app.cal_go_to(pick, cx)))),
                );
                day = day.succ_opt().unwrap_or(day);
            }
            grid = grid.child(week);
        }
        v_flex().id("mini-month").a11y_group(m.month.format("%B %Y").to_string()).px(px(TEXT_EDGE)).pb(px(8.)).gap(px(2.)).child(header).child(grid).into_any_element()
    }

    /// The key of the section row `ix` sits under, if any.
    fn section_at(&self, ix: usize) -> Option<&str> {
        self.data.rows[..ix.min(self.data.rows.len())].iter().rev().find_map(|r| match r {
            SideRow::Section { key, .. } => Some(key.as_str()),
            _ => None,
        })
    }

    fn render_side_row(&self, ix: usize, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = Theme::current(cx);
        let look = self.data.look.clone();
        let Some(row) = self.data.rows.get(ix).cloned() else {
            return div().into_any_element();
        };
        // Rows carry the sidebar's horizontal padding themselves so the
        // virtual list (and its scrollbar) can span the full sidebar width.
        let inner: AnyElement = match row {
            SideRow::Section { key, label, expanded } => {
                let user = user_section(&key);
                let takes_chats = user || key == "__recent";
                let (drag_key, drag_label, drop_key, chat_drop_key) = (key.clone(), label.clone(), key.clone(), key.clone());
                let (accent, hover_bg) = (t.accent, t.sidebar_row_hover);
                div()
                    .id(SharedString::from(format!("h-{key}")))
                    .a11y_fold(label.clone(), expanded)
                    .h(px(32.))
                    .px(px(8.))
                    .pt(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .cursor_pointer()
                    // A section's heading, structure rather than a row: small
                    // spaced capitals, quieter than the names under it, with
                    // room over it that sets its rows off from the last.
                    .text_size(px(SECTION_TEXT))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.sidebar_text_muted)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let key = key.clone();
                        this.with_app(cx, |app, cx| app.toggle(&key, true, cx));
                    }))
                    // A section can be dragged above or below another.
                    .when(user, |d| {
                        d.on_drag(DraggedSection { key: drag_key, label: drag_label, row: ix }, |d, _, _, cx| {
                            cx.new(|_| DragGhost { label: d.label.clone().into() })
                        })
                        .drag_over::<DraggedSection>(move |s, d, _, _| {
                            if d.row == ix {
                                s
                            } else if d.row < ix {
                                s.border_b_2().border_color(accent)
                            } else {
                                s.border_t_2().border_color(accent)
                            }
                        })
                        .on_drop(cx.listener(move |this, d: &DraggedSection, _, cx| {
                            let (key, onto) = (d.key.clone(), drop_key.clone());
                            this.with_app(cx, move |app, cx| app.drop_section(key, onto, cx));
                        }))
                    })
                    // A chat dropped on a header goes to that section's top,
                    // or out of its section on Recent's.
                    .when(takes_chats, |d| {
                        d.drag_over::<DraggedChat>(move |s, _, _, _| s.bg(hover_bg)).on_drop(cx.listener(
                            move |this, d: &DraggedChat, _, cx| {
                                let drop = if chat_drop_key == "__recent" {
                                    ChatDrop::OutOfSections
                                } else {
                                    ChatDrop::SectionTop(chat_drop_key.clone())
                                };
                                let id = d.id.clone();
                                this.with_app(cx, move |app, cx| app.drop_chat(id, drop, cx));
                            },
                        ))
                    })
                    .child(spaced_caps(&label))
                    .child(
                        Icon::new(if expanded { IconName::ChevronDown } else { IconName::ChevronRight })
                            .size(px(11.))
                            .text_color(t.text_ghost),
                    )
                    .into_any_element()
            }
            SideRow::Conv(chat) => self.render_conv_row(ix, &chat, false, self.section_at(ix).map(str::to_string), cx),
            SideRow::Channel(chat) => self.render_conv_row(ix, &chat, true, None, cx),
            // (Its own plate: the line down a channel's threads runs
            // through the gaps between their rows.)
            SideRow::Thread(thread) => return self.render_thread_row(&thread, cx),
            SideRow::ShowMore { remaining } => {
                let next = remaining.min(RECENT_PAGE);
                div()
                    .id("show-more-recent")
                    .a11y_button(format!("Show {next} more"))
                    .w_full()
                    .h(px(32.))
                    // (Its words in the names' column.)
                    .pl(px(8. + FACE + FACE_GAP))
                    .pr(px(8.))
                    .flex()
                    .items_center()
                    .rounded(px(corner::CONTROL))
                    .cursor_pointer()
                    .text_size(px(13.))
                    .text_color(t.link())
                    .hover(|d| d.bg(t.sidebar_item_background))
                    .active(|e| e.opacity(0.7))
                    .on_click(cx.listener(|this, _, _, cx| this.with_app(cx, |app, cx| app.show_more_recent(cx))))
                    .child(format!("Show {next} more"))
                    .into_any_element()
            }
            SideRow::Team { id, name, expanded, unread, muted } => {
                // The team the open channel is in: one of the channels
                // listed under it is the one selected.
                let current = self.data.selected.as_deref().is_some_and(|open| {
                    self.data.rows.get(ix + 1..).unwrap_or_default().iter().take_while(|row| matches!(row, SideRow::Channel(_) | SideRow::Thread(_))).any(|row| matches!(row, SideRow::Channel(channel) if channel.id == open))
                });
                let (menu_id, menu_unread) = (id.clone(), unread);
                // Its tile's colour by its place among the teams (in the
                // order of their ids, so it keeps it): each a golden-angle
                // turn from the last, so no two beside each other match.
                // The hues that read lighter are set darker, for one weight.
                let teams: Vec<(&String, &String)> = self.data.rows.iter().filter_map(|row| match row {
                    SideRow::Team { id, name, .. } => Some((id, name)),
                    _ => None,
                }).collect();
                let mut ids: Vec<&String> = teams.iter().map(|(id, _)| *id).collect();
                ids.sort();
                let hue = (ids.iter().position(|other| **other == id).unwrap_or(0) as f32 * 0.381_966).fract();
                let tile = gpui::hsla(hue, 0.5, if (0.11..0.53).contains(&hue) { 0.36 } else { 0.45 }, 1.0);
                let labels = team_tile_labels(&teams.iter().map(|(_, name)| look.shown_name(name)).collect::<Vec<_>>());
                let tile_label = teams.iter().position(|(other, _)| **other == id).and_then(|at| labels.get(at).cloned()).unwrap_or_default();
                let whole = (!look.streamer && name.chars().count() > ((self.width - 84.) / 6.6) as usize).then(|| SharedString::from(name.clone()));
                h_flex()
                    .id(SharedString::from(format!("t-{id}")))
                    .a11y_fold(look.shown_name(&name), expanded)
                    .when(unread, |d| d.aria_description("Unread"))
                    .when_some(whole, |d, whole| d.tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(whole.clone()).build(window, cx)))
                    .on_mouse_down(
                        gpui::MouseButton::Right,
                        cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                            let (id, pos) = (menu_id.clone(), e.position);
                            this.with_app(cx, move |app, cx| app.open_sidebar_menu(id, super::app::MenuTarget::Team, menu_unread, pos, cx));
                        }),
                    )
                    .w_full()
                    // (A channel's row's height: its weight and its tile
                    // are what set a team over its channels.)
                    .h(px(32.))
                    // (Its name in the chats' names' column: the arrow a
                    // little out and close to the tile.)
                    .pl(px(6.))
                    .pr(px(8.))
                    .gap(px(8.))
                    .rounded(px(corner::CONTROL))
                    .items_center()
                    .cursor_pointer()
                    .hover(|d| d.bg(t.sidebar_item_background))
                    .active(|e| e.opacity(0.7))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let id = id.clone();
                        this.with_app(cx, |app, cx| app.toggle(&id, false, cx));
                    }))
                    .child(
                        div().flex_none().mr(px(-4.)).child(
                            Icon::new(if expanded { IconName::ChevronDown } else { IconName::ChevronRight })
                                .size(px(12.))
                                .text_color(t.text_ghost),
                        ),
                    )
                    // A team is a container: a small tile of its letters
                    // and its name in the text's colour, over
                    // channels a step back behind their # or lock.
                    .child(
                        div()
                            .flex_shrink_0()
                            .size(px(20.))
                            .rounded(px(5.))
                            .flex()
                            .items_center()
                            .justify_center()
                            // A faint tint of the team's own colour, its
                            // letters a lighter step of it: a dozen teams are
                            // told apart without a column of bright squares.
                            .bg(gpui::Hsla { a: 0.42, ..tile })
                            .text_color(crate::theme::mix(tile, t.text, 0.78))
                            .text_size(px(9.5))
                            .font_weight(FontWeight::BOLD)
                            // (See `team_tile_labels`: no two teams
                            // show the same letters.)
                            .child(tile_label),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .map(|d| look.name_clip(d))
                            .text_size(px(13.))
                            // The team you are in, and one with something
                            // new, are bold.
                            .text_color(t.text)
                            .when(current || unread, |d| d.font_weight(FontWeight::SEMIBOLD))
                            .child(look.name_el(&name)),
                    )
                    // Something new in one of its channels.
                    .when(unread, |d| d.child(div().flex_none().mr(px(4.)).size(px(7.)).rounded_full().bg(t.accent)))
                    .when(muted, |d| d.child(svg_icon("bell-off", 12., t.text_ghost)))
                    // The dot a chat row carries, so a glance down the list
                    // finds the team with something unread.
                    .when(unread, |d| d.child(div().flex_none().size(px(7.)).rounded_full().bg(t.accent)))
                    .into_any_element()
            }
        };
        // (A row's plate stands 12 in from the sidebar's edges and a hair off
        // the plates above and below it.)
        div().size_full().px(px(GUTTER)).py(px(1.)).child(inner).into_any_element()
    }

    /// A thread under its channel: a line down from the channel's glyph
    /// turns into each, and its post's words stand under the channel's name.
    fn render_thread_row(&self, thread: &ThreadRowVm, cx: &mut Context<Self>) -> AnyElement {
        let t = Theme::current(cx);
        let look = &self.data.look;
        // Where the channel's glyph is centred and its name starts (see
        // its row): under its team with your chats, or in a team's own list.
        let (glyph_x, name_x) = if self.data.space == SidebarSpace::Home { (32., 50.) } else { (18., 34.) };
        // The plate starts a little before the words, clear of the line.
        let plate_x = name_x - 7.;
        let line = t.text_ghost.opacity(0.55);
        let room = ((self.width - GUTTER * 2. - name_x - 24.) / 6.2) as usize;
        let whole = (!look.streamer && thread.title.chars().count() > room).then(|| SharedString::from(thread.title.clone()));
        let (channel, root) = (thread.channel_id.clone(), thread.root_id.clone());
        let lit = thread.unread;
        div()
            .size_full()
            .px(px(GUTTER))
            .flex()
            .child(
                div()
                    .relative()
                    .flex_none()
                    .w(px(plate_x))
                    .h_full()
                    // The turn into this thread, and the line on down to
                    // the next.
                    .child(div().absolute().left(px(glyph_x)).top_0().w(px(plate_x - glyph_x - 2.)).h(px(THREAD_ROW_H / 2.)).border_l_1().border_b_1().rounded_bl(px(6.)).border_color(line))
                    .when(!thread.last, |d| d.child(div().absolute().left(px(glyph_x)).top_0().bottom_0().w(px(1.)).bg(line))),
            )
            .child(
                h_flex()
                    .id(SharedString::from(format!("th-{}-{}", thread.channel_id, thread.root_id)))
                    .a11y_row(look.shown_name(&thread.title), thread.open && self.data.chat_view)
                    .when(lit, |d| d.aria_description("Unread"))
                    .when_some(whole, |d, whole| d.tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(whole.clone()).build(window, cx)))
                    .flex_1()
                    .min_w_0()
                    .my(px(1.))
                    .pl(px(7.))
                    .pr(px(10.))
                    .gap(px(8.))
                    .rounded(px(corner::CONTROL))
                    .items_center()
                    .cursor_pointer()
                    .when(thread.open && self.data.chat_view, |d| d.bg(t.sidebar_row_active))
                    .hover(|d| d.bg(t.sidebar_row_hover))
                    .active(|e| e.opacity(0.7))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let (channel, root) = (channel.clone(), root.clone());
                        this.with_app(cx, move |app, cx| app.open_followed_thread(&channel, &root, cx));
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .map(|d| look.name_clip(d))
                            .text_size(px(12.5))
                            .text_color(if lit || thread.open { t.sidebar_text } else { t.text_secondary })
                            .when(lit, |d| d.font_weight(FontWeight::SEMIBOLD))
                            .child(look.name_el(&thread.title)),
                    )
                    .when(lit, |d| d.child(div().flex_none().size(px(7.)).rounded_full().bg(t.accent))),
            )
            .into_any_element()
    }

    /// `section` is the key of the section the row sits under (none while
    /// filtering): rows in the user's sections can be dragged, and take
    /// drops; rows in Recent take a chat out of its section.
    fn render_conv_row(&self, ix: usize, chat: &ChatVm, channel: bool, section: Option<String>, cx: &mut Context<Self>) -> AnyElement {
        let t = Theme::current(cx);
        let look = &self.data.look;
        let is_sel = (self.data.chat_view && self.data.selected.as_deref() == Some(chat.id.as_str()))
            || self.data.highlight.as_deref() == Some(chat.id.as_str());
        let id = chat.id.clone();
        let title = chat.title.clone();

        if channel {
            // Listed under its team with your chats, not in a team's own space.
            let listed = self.data.space == SidebarSpace::Home;
            let (menu_id, menu_unread) = (chat.id.clone(), chat.unread);
            // What is waiting on you here (a mention, a reply): the count
            // its team's tile carries, on the channel it is in. It is
            // there whether or not the channel has anything unread, and
            // whether or not it is muted.
            let waiting = self.data.waiting_in.get(&chat.id).copied().unwrap_or(0);
            let lit = waiting > 0 || (chat.unread && !chat.muted);
            return h_flex()
                .id(SharedString::from(format!("ch-{}", chat.id)))
                .a11y_row(look.shown_name(&chat.title), is_sel)
                .when(lit, |d| d.aria_description(if waiting > 0 { format!("{waiting} waiting on you") } else { "Unread".to_string() }))
                .on_mouse_down(
                    gpui::MouseButton::Right,
                    cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                        let (id, pos) = (menu_id.clone(), e.position);
                        this.with_app(cx, move |app, cx| app.open_sidebar_menu(id, super::app::MenuTarget::Channel, menu_unread, pos, cx));
                    }),
                )
                .w_full()
                .h(px(32.))
                // In a team's own list a channel starts at the list's edge;
                // listed under its team with your chats, it stands in from
                // the team's name.
                // (Its glyph under the team's tile, its name under the team's.)
                .pl(px(if listed { 22. } else { 10. }))
                .pr(px(10.))
                .gap(px(8.))
                .rounded(px(corner::CONTROL))
                .items_center()
                .cursor_pointer()
                .when(is_sel, |d| {
                // Where you are: a stronger wash than a hover's, and the
                // accent down the row's leading edge.
                d.bg(t.sidebar_row_active)
            })
                .hover(|d| d.bg(t.sidebar_row_hover))
                .active(|e| e.opacity(0.7))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let (id, title) = (id.clone(), title.clone());
                    this.with_app(cx, |app, cx| app.select_conversation(id, title, cx));
                }))
                // (A slot of one width for the glyph, a hash's or a lock's,
                // so the names after them start in one column.)
                .child(div().w(px(if listed { 20. } else { 16. })).flex_none().flex().justify_center().child(if chat.private_channel {
                    svg_icon("lock", 12., t.text_ghost).into_any_element()
                } else {
                    div().text_size(px(13.)).text_color(t.text_ghost).child("#").into_any_element()
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .map(|d| look.name_clip(d))
                        .text_size(px(13.5))
                        // The channel you're in reads as bright as an unread
                        // one, a step heavier than the rest.
                        .text_color(if is_sel || lit { t.sidebar_text } else { t.text_secondary })
                        .when(is_sel && !lit, |d| d.font_weight(FontWeight::MEDIUM))
                        .when(lit, |d| d.font_weight(FontWeight::SEMIBOLD))
                        .child(look.chat_title_el(chat)),
                )
                .when(chat.muted, |d| d.child(svg_icon("bell-off", 12., t.text_ghost)))
                // The number as the tile has it; with none, the dot of
                // something unread.
                .when(waiting > 0, |d| {
                    d.child(
                        div()
                            .flex_none()
                            .h(px(16.))
                            .min_w(px(16.))
                            .px(px(4.))
                            .rounded_full()
                            .bg(t.accent)
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(10.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(t.on_action)
                            .child(if waiting > 99 { "99+".to_string() } else { waiting.to_string() }),
                    )
                })
                .when(waiting == 0 && chat.unread && !chat.muted, |d| d.child(div().flex_none().size(px(7.)).rounded_full().bg(t.accent)))
                .into_any_element();
        }

        let avatar = look.chat_avatar_el(chat, FACE);
        // A person's avatar opens their profile card on hover.
        let avatar: AnyElement = match chat.user_id.clone() {
            Some(uid) => {
                let name = chat.title.clone();
                div()
                    .id(SharedString::from(format!("person-anchor-{uid}")))
                    .flex_none()
                    .on_hover(cx.listener(move |this, hovered: &bool, window, cx| {
                        let (uid, name, hovered, pos) = (uid.clone(), name.clone(), *hovered, window.mouse_position());
                        this.with_app(cx, move |app, cx| app.person_anchor_hover(&uid, &name, hovered, pos, cx));
                    }))
                    .child(avatar)
                    .into_any_element()
            }
            None => avatar,
        };
        let menu_id = chat.id.clone();
        let menu_unread = chat.unread;
        // A presence dot on people (1:1 chats), as the official client shows.
        let availability = chat.user_id.as_deref().and_then(|id| self.data.presence.get(id)).cloned();
        let avatar: AnyElement = match availability {
            Some(av) => div()
                .relative()
                .flex_none()
                .child(avatar)
                .child(super::app::presence_badge(Some(&av), 11., if is_sel { t.sidebar_item_background } else { t.sidebar }, &t).absolute().right(px(-1.)).bottom(px(-1.)))
                .into_any_element(),
            None => avatar.into_any_element(),
        };
        // The letters a title has room for at the list's width.
        let room = ((self.width - 109.) / 6.4) as usize;
        let short_title = short_group_title(&chat.title, chat.titled, room);
        let whole = (!look.streamer && chat.title.chars().count() > room).then(|| SharedString::from(chat.title.clone()));
        h_flex()
            .id(SharedString::from(format!("c-{}", chat.id)))
            .a11y_row(look.shown_name(&chat.title), is_sel)
            .aria_description(if chat.unread { format!("Unread: {}", chat.preview) } else { chat.preview.clone() })
            // (A name the list cuts is whole under the pointer.)
            .when_some(whole, |d, whole| d.tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(whole.clone()).build(window, cx)))
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                    let (id, pos) = (menu_id.clone(), e.position);
                    this.with_app(cx, move |app, cx| app.open_sidebar_menu(id, super::app::MenuTarget::Chat, menu_unread, pos, cx));
                }),
            )
            .w_full()
            .h(px(50.))
            .px(px(8.))
            .gap(px(FACE_GAP))
            .rounded(px(corner::ROW))
            .items_center()
            .cursor_pointer()
            .when(is_sel, |d| {
                // Where you are: a stronger wash than a hover's, and the
                // accent down the row's leading edge.
                d.bg(t.sidebar_row_active)
            })
            .hover(|d| d.bg(t.sidebar_row_hover))
            .on_click(cx.listener(move |this, _, _, cx| {
                let (id, title) = (id.clone(), title.clone());
                this.with_app(cx, |app, cx| app.select_conversation(id, title, cx));
            }))
            .when_some(section.clone().filter(|k| user_section(k)), |d, section| {
                let (accent, self_id) = (t.accent, chat.id.clone());
                let drop_chat = chat.id.clone();
                d.on_drag(DraggedChat { id: chat.id.clone(), title: chat.title.clone(), row: ix }, |d, _, _, cx| {
                    cx.new(|_| DragGhost { label: d.title.clone().into() })
                })
                .drag_over::<DraggedChat>(move |s, d, _, _| {
                    if d.id == self_id {
                        s
                    } else if d.row < ix {
                        s.border_b_2().border_color(accent)
                    } else {
                        s.border_t_2().border_color(accent)
                    }
                })
                .on_drop(cx.listener(move |this, d: &DraggedChat, _, cx| {
                    let drop = ChatDrop::OnChat { section: section.clone(), chat: drop_chat.clone(), after: d.row < ix };
                    let id = d.id.clone();
                    this.with_app(cx, move |app, cx| app.drop_chat(id, drop, cx));
                }))
            })
            .when(section.as_deref() == Some("__recent"), |d| {
                let hover_bg = t.sidebar_row_hover;
                d.drag_over::<DraggedChat>(move |s, _, _, _| s.bg(hover_bg)).on_drop(cx.listener(|this, d: &DraggedChat, _, cx| {
                    let id = d.id.clone();
                    this.with_app(cx, move |app, cx| app.drop_chat(id, ChatDrop::OutOfSections, cx));
                }))
            })
            .child(avatar)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(1.))
                    .child(
                        div()
                            .map(|d| look.name_clip(d))
                            .text_size(px(13.5))
                            // A chat you have read rests a step greyer, so
                            // an unread one is told by its brightness as
                            // well as its weight; the open one is as bright.
                            .text_color(if chat.unread || is_sel { t.sidebar_text } else { crate::theme::mix(t.sidebar_text, t.text_secondary, 0.6) })
                            .when(chat.unread, |d| d.font_weight(FontWeight::SEMIBOLD))
                            .child(match &short_title {
                                Some(short) => look.name_el(short),
                                None => look.chat_title_el(chat),
                            }),
                    )
                    .child(match chat.preview_icon {
                        None => div()
                            .truncate()
                            .text_size(px(12.5))
                            // The preview well under the title, so the list
                            // reads as names; an unread one a step brighter.
                            .text_color(if chat.unread { t.sidebar_text } else { t.text_tertiary })
                            .child(chat.preview.clone()),
                        Some(kind) => {
                            // "You: " stays in front of the icon.
                            let (prefix, rest) = chat
                                .preview
                                .strip_prefix("You: ")
                                .map(|r| ("You: ", r))
                                .unwrap_or(("", chat.preview.as_str()));
                            let name = match kind {
                                PreviewIcon::Image => "image",
                                PreviewIcon::File => "paperclip",
                                PreviewIcon::Video => "video",
                            };
                            h_flex()
                                .min_w_0()
                                .items_center()
                                .gap(px(3.))
                                .text_size(px(12.5))
                                .text_color(if chat.unread { t.sidebar_text } else { t.text_tertiary })
                                .when(!prefix.is_empty(), |d| d.child(div().flex_none().child(prefix)))
                                .child(svg_icon(name, 13., if chat.unread { t.sidebar_text } else { t.text_tertiary }))
                                .child(div().min_w_0().truncate().child(rest.to_string()))
                        }
                    }),
            )
            .child(
                v_flex()
                    .flex_shrink_0()
                    .h(px(36.))
                    .items_end()
                    .justify_between()
                    .child(if chat.unread {
                        div().size(px(9.)).rounded_full().bg(t.accent).into_any_element()
                    } else {
                        div().into_any_element()
                    })
                    // (A call running in it, where that is known, in the
                    // place of its age: seen without opening the chat.)
                    .children(if self.data.live.contains(&chat.id) {
                        Some(svg_icon("video", 14., t.success).into_any_element())
                    } else {
                        chat.last_time.as_deref().and_then(rel_time).map(|age| div().text_size(px(11.5)).text_color(t.text_tertiary).child(age).into_any_element())
                    }),
            )
            .into_any_element()
    }

    /// Today's meetings under the calendar's month: each one's time and
    /// title, a click opening it; what has ended dimmed, what's on now
    /// said as "Now". A row is marked as its card is on the grid: its
    /// calendar's colour down its bar once accepted (or yours), a hairline
    /// while an answer is owed, with the answer's own mark before its word.
    fn render_agenda(&self, items: Vec<AgendaItem>, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let heading = |text: String| div().px(px(8.)).pt(px(10.)).pb(px(4.)).text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(t.sidebar_text_muted).child(text);
        let empty = items.is_empty();
        // More than the sidebar has room for: the list fades at its foot.
        let long = items.len() > 5;
        // What the pane is, and the days it covers.
        let title = h_flex()
            .px(px(18.))
            .pt(px(10.))
            .gap(px(8.))
            .items_baseline()
            .child(div().flex_none().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).text_color(t.sidebar_text).child(if self.data.agenda_upcoming { "Upcoming" } else { "Agenda" }))
            .child(div().text_size(px(12.)).text_color(t.text_tertiary).child(self.data.agenda_span.clone()));
        let mut list = v_flex().id("agenda").a11y_list("Agenda").size_full().overflow_y_scroll().px(px(10.)).pb(px(24.));
        for item in items {
            let id = item.id.clone();
            list = list.children(item.heading.clone().map(heading));
            // Meetings that overlap, under a line that says so, in the
            // tone their ground has in the grid.
            list = list.children(item.conflict.clone().map(|text| div().px(px(8.)).pt(px(6.)).pb(px(3.)).text_size(px(11.5)).font_weight(FontWeight::SEMIBOLD).text_color(t.warning).child(text)));
            let in_conflict = item.in_conflict;
            // On now, or about to be: the way in, on the row.
            let join = item.join.clone().map(|url| {
                let name = item.join_name.clone();
                div()
                    .id(SharedString::from(format!("agenda-join-{}", item.id)))
                    .a11y_button(format!("Join {}", item.title))
                    .flex_none()
                    .h(px(20.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .rounded(px(6.))
                    .bg(t.accent)
                    .text_size(px(11.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(gpui::white())
                    .cursor_pointer()
                    .hover(|d| d.opacity(0.9))
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child("Join")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        let (url, name) = (url.clone(), name.clone());
                        this.with_app(cx, move |app, cx| app.start_call(&url, Some(name), cx));
                    }))
            });
            list = list.child(
                h_flex()
                    .id(SharedString::from(format!("agenda-{}", item.id)))
                    .a11y_row(format!("{}, {}", item.title, item.when), false)
                    .px(px(8.))
                    .py(px(5.))
                    .gap(px(10.))
                    .rounded(px(7.))
                    .items_stretch()
                    .cursor_pointer()
                    // (One of a group that shares a time: a thin rule in the
                    // conflict's tone beside it, its own bar kept.)
                    .when(in_conflict, |d| d.border_l_2().border_color(t.warning.opacity(0.7)).rounded_l_none())
                    .hover(|d| d.bg(t.sidebar_item_background))
                    .when(item.past, |d| d.opacity(0.7))
                    // The meeting's bar: its calendar's colour once
                    // accepted, the conflict's tone in a group.
                    .child({
                        let hue = if item.shared { t.success } else { t.calendar_own() };
                        let answered = matches!(item.response, "Accepted" | "Yours");
                        div().w(px(3.)).flex_none().rounded(px(2.)).bg(if item.cancelled {
                            // (Called off: no bar, as it has no card on the grid.)
                            gpui::transparent_black()
                        } else if answered {
                            hue
                        } else {
                            t.border_strong
                        })
                    })
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(1.))
                            // The whole title, on two lines if it needs them:
                            // the grid's narrow cards can't hold it. Join,
                            // on a meeting that is on or about to be, shares
                            // the title's line, so the line under it (when,
                            // and your answer) has the row's width.
                            .child(
                                h_flex()
                                    .items_start()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .line_clamp(2)
                                            .text_ellipsis()
                                            .text_size(px(13.))
                                            .line_height(px(18.))
                                            .text_color(t.text)
                                            .when(item.cancelled, |d| d.line_through().text_color(t.text_tertiary))
                                            .child(item.title),
                                    )
                                    .children(join),
                            )
                            // When, and how you answered it.
                            .child(
                                // (Set apart by their tones and a gap, with no
                                // dots between: where the row is short of room
                                // the answer goes to a line of its own, whole.)
                                h_flex()
                                    .flex_wrap()
                                    .gap_x(px(8.))
                                    .text_size(px(12.))
                                    .line_height(px(16.))
                                    .items_center()
                                    // (On now: said, not left to a colour.)
                                    .when(item.now, |d| d.child(div().flex_none().font_weight(FontWeight::SEMIBOLD).text_color(t.link()).child("Now")))
                                    .child(div().flex_none().text_color(t.text_secondary).child(item.when))
                                    .when(!item.response.is_empty(), |d| {
                                        // (The grid's mark for an answer still owed.)
                                        let mark: Option<AnyElement> = match item.response {
                                            "Not answered" => Some(div().size(px(8.)).rounded_full().border_1().border_color(t.text).into_any_element()),
                                            "Tentative" => Some(svg_icon("circle-help", 11., t.text).into_any_element()),
                                            "Declined" => Some(svg_icon("ban", 11., t.text_secondary).into_any_element()),
                                            _ => None,
                                        };
                                        d.child(h_flex().flex_none().gap(px(4.)).items_center().children(mark).child(div().text_color(t.text_tertiary).child(item.response)))
                                    }),
                            ),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let id = id.clone();
                        this.with_app(cx, move |app, cx| app.open_event_by_id(&id, cx));
                    })),
            );
        }
        if empty {
            list = list.child(div().px(px(8.)).pt(px(8.)).text_size(px(12.5)).text_color(t.text_tertiary).child("Nothing in the days shown."));
        }
        v_flex()
            .flex_1()
            .min_h_0()
            .child(title)
            .child(div().relative().flex_1().min_h_0().child(list).when(long, |d| {
                d.child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .h(px(28.))
                        .bg(gpui::linear_gradient(180., gpui::linear_color_stop(gpui::Hsla { a: 0., ..t.sidebar }, 0.), gpui::linear_color_stop(t.sidebar, 1.))),
                )
            }))
            .into_any_element()
    }

    /// Unread activity as a stack of cards above the footer, the way Fluid
    /// Functionalism's sidebar callouts sit: collapsed, the newest card is
    /// in front with the next two peeking out above it, smaller; under the
    /// pointer the stack fans out into a list. A card opens its message;
    /// its dismiss button (on hover) takes it off the stack.
    fn render_activity_stack(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        const CARD_H: f32 = 54.;
        const GAP: f32 = 6.;
        const PEEK: f32 = 12.;
        const PEEK_INSET: f32 = 7.;
        const COLLAPSED_SHOWN: usize = 3;
        const EXPANDED_SHOWN: usize = 5;
        let t = Theme::current(cx);
        let cards = &self.data.activity_cards;
        if cards.is_empty() {
            return None;
        }
        let open = self.stack_open;
        let shown = cards.len().min(if open { EXPANDED_SHOWN } else { COLLAPSED_SHOWN });
        let more = cards.len().saturating_sub(shown);
        // Where card `i` (0 = newest, in front) rests in each state: its
        // distance from the bottom and how far it is inset on each side.
        let rest = |i: usize, open: bool| -> (f32, f32) {
            if open {
                (i as f32 * (CARD_H + GAP), 0.)
            } else {
                (i as f32 * PEEK, i as f32 * PEEK_INSET)
            }
        };
        let height = |open: bool| -> f32 {
            let n = cards.len().min(if open { EXPANDED_SHOWN } else { COLLAPSED_SHOWN });
            if open {
                n as f32 * (CARD_H + GAP) - GAP + if more > 0 { 22. } else { 0. }
            } else {
                CARD_H + (n as f32 - 1.) * PEEK
            }
        };
        let (from_h, to_h) = (height(!open), height(open));
        let reduce = super::motion::reduced();
        let mut stack = div()
            .id("activity-stack")
            .a11y_list("Recent activity")
            .relative()
            .mx(px(GUTTER))
            .mt(px(6.))
            .mb(px(8.))
            .h(px(to_h))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if this.stack_open != *hovered {
                    this.stack_open = *hovered;
                    if !*hovered {
                        this.hovered_card = None;
                    }
                    cx.notify();
                }
            }));
        // Back to front, so the newest paints on top.
        for i in (0..shown).rev() {
            let card = &cards[i];
            let id = card.id.clone();
            let hovered = self.hovered_card.as_deref() == Some(card.id.as_str());
            let (from_b, from_x) = rest(i, !open);
            let (to_b, to_x) = rest(i, open);
            let meeting = card.kind == CardKind::Meeting;
            // A meeting card leads with a calendar mark; an activity with
            // the actor's face.
            let avatar = if meeting {
                div()
                    .size(px(20.))
                    .rounded_full()
                    .bg(t.accent.opacity(0.18))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(svg_icon("calendar", 12., t.accent))
                    .into_any_element()
            } else {
                self.data.look.avatar_el(&card.actor, &card.actor_id, Some(&card.actor_id), 20.)
            };
            let (open_id, dismiss_id, hover_id) = (id.clone(), id.clone(), id.clone());
            let (join_id, snooze_id) = (id.clone(), id.clone());
            let body = div()
                .id(SharedString::from(format!("activity-card-{id}")))
                .a11y_row(card.line.clone(), false)
                .when(!card.preview.is_empty(), |d| d.aria_description(card.preview.clone()))
                .absolute()
                .h(px(CARD_H))
                .rounded(px(10.))
                .border_1()
                .border_color(t.border)
                .bg(if hovered { t.overlay } else { t.raised })
                .cursor_pointer()
                .overflow_hidden()
                .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                    let now = if *h { Some(hover_id.clone()) } else { None };
                    if this.hovered_card != now && (*h || this.hovered_card.as_deref() == Some(hover_id.as_str())) {
                        this.hovered_card = now;
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let id = open_id.clone();
                    this.with_app(cx, move |app, cx| app.open_activity_card(&id, cx));
                }))
                .child(
                    h_flex()
                        .px(px(10.))
                        .h_full()
                        .gap(px(8.))
                        .items_center()
                        .child(div().flex_none().child(avatar))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap(px(1.))
                                // The text ends before a meeting card's buttons.
                                .when(hovered && open && meeting, |d| d.pr(px(150.)))
                                .child(div().min_w_0().truncate().text_size(px(12.5)).text_color(t.text).child(card.line.clone()))
                                .when(!card.preview.is_empty(), |d| {
                                    d.child(div().min_w_0().truncate().text_size(px(11.5)).text_color(t.text_tertiary).child(card.preview.clone()))
                                }),
                        )
                        .when(!hovered && !meeting, |d| d.children(rel_time(&card.when).map(|age| div().flex_none().text_size(px(12.)).text_color(t.text_tertiary).child(age)))),
                )
                // A meeting's Join and Snooze, beside its Dismiss.
                .when(hovered && open && meeting, |d| {
                    let pill = |id: String, label: &'static str, icon_name: &'static str, accent: bool| {
                        h_flex()
                            .id(SharedString::from(id))
                            .a11y_button(label)
                            .h(px(26.))
                            .px(px(8.))
                            .gap(px(5.))
                            .items_center()
                            .rounded(px(6.))
                            .text_size(px(11.5))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .cursor_pointer()
                            .bg(if accent { t.accent } else { t.raised })
                            .text_color(if accent { gpui::white() } else { t.text_secondary })
                            .hover(move |e| if accent { e.opacity(0.9) } else { e.bg(t.sidebar_item_background) })
                            .child(svg_icon(icon_name, 12., if accent { gpui::white() } else { t.text_secondary }))
                            .child(label)
                    };
                    d.child(
                        h_flex()
                            .absolute()
                            .top(px(13.))
                            .right(px(42.))
                            .gap(px(4.))
                            // The buttons act on the press: the card slides
                            // as it opens under the pointer, and a click
                            // (press and release on one spot) pressed during
                            // the slide fell through to the card, opening
                            // the meeting.
                            .child(pill(format!("meeting-snooze-{id}"), "Snooze", "clock", false).on_mouse_down(gpui::MouseButton::Left, cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                                let id = snooze_id.trim_start_matches("meeting:").to_string();
                                let pos = e.position;
                                this.with_app(cx, move |app, cx| app.open_snooze_menu(id, pos, cx));
                                cx.stop_propagation();
                            })))
                            .child(pill(format!("meeting-join-{id}"), "Join", "video", true).on_mouse_down(gpui::MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                let id = join_id.trim_start_matches("meeting:").to_string();
                                this.with_app(cx, move |app, cx| app.join_meeting_alert(&id, cx));
                                cx.stop_propagation();
                            }))),
                    )
                })
                .when(hovered && open, |d| {
                    d.child(
                        div()
                            .id(SharedString::from(format!("activity-dismiss-{id}")))
                            .a11y_button("Dismiss")
                            .absolute()
                            .top(px(13.))
                            .right(px(8.))
                            .size(px(26.))
                            .rounded(px(6.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .bg(t.raised)
                            .hover(|e| e.bg(t.sidebar_item_background))
                            .child(svg_icon("x", 13., t.text_secondary))
                            // On the press, as the meeting buttons (see them).
                            .on_mouse_down(gpui::MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                let id = dismiss_id.clone();
                                this.with_app(cx, move |app, cx| app.dismiss_activity(&id, cx));
                                cx.stop_propagation();
                            })),
                    )
                });
            let animation_id = SharedString::from(format!("activity-card-motion-{id}-{}", open as u8));
            let card_el: AnyElement = if reduce {
                body.bottom(px(to_b)).left(px(to_x)).right(px(to_x)).into_any_element()
            } else {
                body.with_animation(
                    animation_id,
                    gpui::Animation::new(super::motion::panel()).with_easing(super::motion::ease_out()),
                    move |card, k| {
                        let b = from_b + (to_b - from_b) * k;
                        let x = from_x + (to_x - from_x) * k;
                        card.bottom(px(b)).left(px(x)).right(px(x))
                    },
                )
                .into_any_element()
            };
            stack = stack.child(card_el);
        }
        if open && more > 0 {
            stack = stack.child(
                div()
                    .id("activity-stack-more")
                    .a11y_button(format!("{more} more in Activity"))
                    .absolute()
                    .top(px(0.))
                    .left(px(0.))
                    .right(px(0.))
                    .h(px(18.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(11.))
                    .text_color(t.text_tertiary)
                    .cursor_pointer()
                    .hover(|e| e.text_color(t.text))
                    .child(format!("{more} more in Activity"))
                    .on_click(cx.listener(|this, _, _, cx| this.with_app(cx, |app, cx| app.show_activity(cx)))),
            );
        }
        let stack: AnyElement = if reduce || (from_h - to_h).abs() < 0.5 {
            stack.into_any_element()
        } else {
            stack
                .with_animation(
                    SharedString::from(format!("activity-stack-height-{}", open as u8)),
                    gpui::Animation::new(super::motion::panel()).with_easing(super::motion::ease_out()),
                    move |stack, k| stack.h(px(from_h + (to_h - from_h) * k)),
                )
                .into_any_element()
        };
        Some(stack)
    }
}

/// A 26 px square icon button (settings, calendar, activity):
/// one rhythm along the footer.
fn glyph_button(id: &'static str, glyph: impl IntoElement, selected: bool, t: &Theme) -> gpui::Stateful<gpui::Div> {
    let hover = t.overlay;
    div()
        .id(id)
        .relative()
        .size(px(26.))
        .flex_none()
        .rounded(px(corner::SMALL))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .when(selected, |e| e.bg(t.sidebar_item_background))
        .hover(move |e| e.bg(hover))
        .active(|e| e.opacity(0.7))
        .child(glyph)
}

/// A list row's height, by kind: the virtual list's sizes, and where a
/// row sits for scrolling to it.
pub(crate) fn row_height(row: &SideRow) -> f32 {
    match row {
        SideRow::Section { .. } => 34.,
        SideRow::Conv(_) => 52.,
        SideRow::Team { .. } => 34.,
        SideRow::Channel(_) => 34.,
        SideRow::ShowMore { .. } => 34.,
        SideRow::Thread(_) => THREAD_ROW_H,
    }
}

/// A thread's row under its channel: lower than the channel's.
const THREAD_ROW_H: f32 = 28.;

/// The height of the section heading pinned over a scrolled list.
pub(crate) const PINNED_HEADING_H: f32 = 28.;

/// How far a row's plate stands in from the sidebar's edges.
pub(crate) const GUTTER: f32 = 12.;
/// Where a row's words and faces start: the plate's edge and its padding.
pub(crate) const TEXT_EDGE: f32 = GUTTER + 8.;
/// The size of a section's name.
pub(crate) const SECTION_TEXT: f32 = 11.;
/// A face in the sidebar, and its distance from the name beside it: one
/// size and one gap, so every name starts in one column.
const FACE: f32 = 32.;
const FACE_GAP: f32 = 10.;
/// How far a plain input sets its text in from its own edge.
const INPUT_INSET: f32 = 12.;
/// How far the mini month's grid is set out past the text edge.
const MINI_OUT: f32 = 6.;

/// A section's name in capitals a hair apart (the text system sets no
/// tracking, and capitals this small close up without it).
pub(crate) fn spaced_caps(label: &str) -> String {
    let mut out = String::with_capacity(label.len() * 4);
    for (ix, c) in label.to_uppercase().chars().enumerate() {
        if ix > 0 {
            out.push('\u{200a}');
        }
        out.push(c);
    }
    out
}

/// A key's cap, beside what it does.
pub(crate) fn keycap(label: String, t: &Theme) -> gpui::Div {
    div()
        .flex_none()
        .h(px(18.))
        .min_w(px(18.))
        .px(px(5.))
        .rounded(px(corner::MARK))
        .bg(t.overlay)
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(10.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(t.text_tertiary)
        .child(label)
}

impl SidebarView {
    /// What is waiting on you, over the chats: the mentions, replies and
    /// invitations not yet read, each opening its conversation at the
    /// message, and the way to everything that has happened.
    fn render_waiting(&self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let look = &self.data.look;
        let hover_bg = t.sidebar_item_background;
        let total = self.data.waiting.len() + self.data.waiting_more;
        let head = h_flex()
            .h(px(28.))
            .pl(px(8.))
            .pr(px(2.))
            .gap(px(6.))
            .items_center()
            .text_size(px(12.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(t.text)
            .child("Waiting on you")
            .child(
                div()
                    .h(px(16.))
                    .min_w(px(16.))
                    .px(px(5.))
                    .rounded_full()
                    .bg(t.accent)
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(10.5))
                    .text_color(t.on_action)
                    .child(total.to_string()),
            );
        let rows = self.data.waiting.iter().map(|w| {
            let ix = w.ix;
            let picture = if w.meeting {
                div().size(px(FACE)).flex_none().rounded(px(corner::CONTROL)).bg(t.sidebar_item_background).flex().items_center().justify_center().child(Icon::new(IconName::Calendar).size(px(15.)).text_color(t.text_secondary)).into_any_element()
            } else {
                look.avatar_el(&look.shown_name(&w.actor), &w.actor_id, Some(&w.actor_id), FACE)
            };
            h_flex()
                .id(("waiting", ix))
                .a11y_row(format!("{}: {}", w.kind, look.shown_name(&w.title)), false)
                .aria_description(w.line.clone())
                .h(px(44.))
                .px(px(8.))
                .gap(px(FACE_GAP))
                .items_center()
                .rounded(px(corner::ROW))
                .cursor_pointer()
                .hover(move |d| d.bg(hover_bg))
                .active(|d| d.opacity(0.7))
                .child(picture)
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(
                            h_flex()
                                .min_w_0()
                                .gap(px(5.))
                                .items_center()
                                .child(div().flex_none().text_size(px(9.5)).font_weight(FontWeight::BOLD).text_color(if w.hot { t.link() } else { t.text_tertiary }).child(w.kind))
                                .child(div().flex_1().min_w_0().map(|d| look.name_clip(d)).text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(t.sidebar_text).child(look.name_el(&w.title))),
                        )
                        // (Its time at the end of its second line, as a chat
                        // row's is: the name has the first to itself.)
                        .child(
                            h_flex()
                                .min_w_0()
                                .gap(px(6.))
                                .items_center()
                                .child(div().flex_1().min_w_0().truncate().text_size(px(12.5)).text_color(t.sidebar_text).child(w.line.clone()))
                                .children(w.when.clone().map(|when| div().flex_none().text_size(px(11.5)).text_color(t.text_tertiary).child(when))),
                        ),
                )
                .on_click(cx.listener(move |this, _, _, cx| this.with_app(cx, move |app, cx| app.open_activity(ix, cx))))
        });
        let more = self.data.waiting_more;
        v_flex()
            .id("waiting-on-you")
            .a11y_list("Waiting on you")
            .px(px(GUTTER))
            .pb(px(2.))
            .child(head)
            .children(rows)
            .when(more > 0, |d| {
                d.child(
                    div()
                        .id("waiting-more")
                        .a11y_button(format!("{more} more waiting on you"))
                        .h(px(24.))
                        .pl(px(45.))
                        .flex()
                        .items_center()
                        .rounded(px(7.))
                        .text_size(px(12.))
                        .text_color(t.text_tertiary)
                        .cursor_pointer()
                        .hover(move |d| d.bg(hover_bg).text_color(t.text))
                        .child(format!("{more} more"))
                        .on_click(cx.listener(|this, _, _, cx| this.with_app(cx, |app, cx| app.view_button(super::app::AppView::Activity, cx)))),
                )
            })
            .into_any_element()
    }

    /// The drafts a feed suggests, under what is waiting on you: a row a
    /// chat with drafts for it, opening that chat, where its draft stands
    /// over the box to be used or dismissed. More than four chats scroll,
    /// the fifth half shown.
    fn render_drafts(&self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let look = &self.data.look;
        let hover_bg = t.sidebar_item_background;
        let total: usize = self.data.drafts.iter().map(|row| row.count).sum();
        let from = &self.data.drafts_from;
        let head = h_flex()
            .h(px(28.))
            .pl(px(8.))
            .pr(px(2.))
            .gap(px(6.))
            .items_center()
            .text_size(px(12.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(t.text)
            .child("Drafts")
            .child(
                div()
                    .h(px(16.))
                    .min_w(px(16.))
                    .px(px(5.))
                    .rounded_full()
                    .bg(t.sidebar_item_background)
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(10.5))
                    .text_color(t.text_secondary)
                    .child(total.to_string()),
            )
            .when(!from.is_empty(), |d| d.child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::NORMAL).text_color(t.text_tertiary).child(format!("from {from}"))));
        let rows = self.data.drafts.iter().enumerate().map(|(ix, row)| {
            let conversation = row.conversation.clone();
            let (picture, name, said) = match &row.chat {
                Some(chat) if teams_model::is_channel(&chat.id) => (
                    div().size(px(FACE)).flex_none().rounded(px(corner::CONTROL)).bg(t.sidebar_item_background).flex().items_center().justify_center().text_size(px(15.)).text_color(t.text_secondary).child("#").into_any_element(),
                    look.chat_title_el(chat),
                    look.shown_name(&chat.title),
                ),
                Some(chat) => (look.chat_avatar_el(chat, FACE), look.chat_title_el(chat), look.shown_name(&chat.title)),
                None => (
                    div().size(px(FACE)).flex_none().rounded(px(corner::CONTROL)).bg(t.sidebar_item_background).flex().items_center().justify_center().child(svg_icon("notebook-pen", 15., t.text_secondary)).into_any_element(),
                    "A chat not in the sidebar".into_any_element(),
                    "A chat not in the sidebar".to_string(),
                ),
            };
            let kind = if row.reply { "REPLY" } else { "DRAFT" };
            h_flex()
                .id(("draft", ix))
                .a11y_row(format!("{kind} for {said}"), false)
                .aria_description(if row.count > 1 { format!("{}, and {} more", row.line, row.count - 1) } else { row.line.clone() })
                .h(px(44.))
                .flex_none()
                .px(px(8.))
                .gap(px(FACE_GAP))
                .items_center()
                .rounded(px(corner::ROW))
                .cursor_pointer()
                .hover(move |d| d.bg(hover_bg))
                .active(|d| d.opacity(0.7))
                .child(picture)
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(
                            h_flex()
                                .min_w_0()
                                .gap(px(5.))
                                .items_center()
                                .child(div().flex_none().text_size(px(9.5)).font_weight(FontWeight::BOLD).text_color(t.text_tertiary).child(kind))
                                .child(div().flex_1().min_w_0().map(|d| look.name_clip(d)).text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(t.sidebar_text).child(name)),
                        )
                        .child(
                            h_flex()
                                .min_w_0()
                                .gap(px(6.))
                                .items_center()
                                .child(div().flex_1().min_w_0().truncate().text_size(px(12.5)).text_color(t.sidebar_text).child(row.line.clone()))
                                .children((row.count > 1).then(|| div().flex_none().text_size(px(11.5)).text_color(t.text_tertiary).child(format!("+{}", row.count - 1)))),
                        ),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let conversation = conversation.clone();
                    this.with_app(cx, move |app, cx| app.open_suggested_chat(&conversation, cx));
                }))
        });
        v_flex()
            .id("suggested-drafts")
            .a11y_list("Drafts")
            .px(px(GUTTER))
            .pb(px(2.))
            .child(head)
            .child(v_flex().id("suggested-drafts-rows").max_h(px(44. * 4.5)).overflow_y_scroll().children(rows))
            .into_any_element()
    }

    /// You, at the sidebar's foot: your picture and presence (a press
    /// opens the presence menu), and beside them the places besides the
    /// chats (everything that has happened, the calendar, the recordings)
    /// and the way to Settings.
    fn render_me(&self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let look = &self.data.look;
        let hover_bg = t.sidebar_item_background;
        let availability = self.data.my_availability.clone();
        let label = super::app::availability_label(availability.as_deref());
        let tone = |shown: bool| if shown { t.text } else { t.text_secondary };
        let place = |id: &'static str, name: &'static str, glyph: AnyElement, shown: bool| {
            glyph_button(id, glyph, shown, t).a11y_toggle(name, shown).tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(name).build(window, cx))
        };
        h_flex()
            .flex_none()
            .h(px(52.))
            .pl(px(GUTTER))
            .pr(px(6.))
            .gap(px(1.))
            .items_center()
            .border_t_1()
            .border_color(t.sidebar_border)
            .child(
                h_flex()
                    .id("me")
                    .a11y_button(format!("{}, {label}", look.shown_name(&self.data.my_name)))
                    .flex_1()
                    .min_w_0()
                    .h(px(40.))
                    .pl(px(8.))
                    .pr(px(2.))
                    .gap(px(FACE_GAP))
                    .items_center()
                    .rounded(px(corner::ROW))
                    .cursor_pointer()
                    .hover(move |d| d.bg(hover_bg))
                    .child(
                        div()
                            .relative()
                            .flex_none()
                            .child(look.avatar_el(&look.shown_name(&self.data.my_name), &self.data.my_id, Some(&self.data.my_id), FACE))
                            .child(super::app::presence_badge(availability.as_deref(), 11., t.sidebar, t).absolute().right(px(-2.)).bottom(px(-2.))),
                    )
                    .child(
                        v_flex()
                            .min_w_0()
                            .child(div().map(|d| look.name_clip(d)).text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(t.sidebar_text).child(look.name_el(&self.data.my_name)))
                            .when(label != "Unknown", |d| d.child(div().text_size(px(11.5)).text_color(t.text_tertiary).child(label))),
                    )
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|this, e: &gpui::MouseDownEvent, _, cx| {
                            let pos = e.position;
                            this.with_app(cx, move |app, cx| app.open_presence_menu(pos, cx));
                        }),
                    ),
            )
            .child(
                place("open-activity", "Activity", svg_icon("bell", 16., tone(self.data.activity_active)).into_any_element(), self.data.activity_active)
                    // Something new there: a dot, the number being the list's.
                    .when(self.data.activity_badge, |d| {
                        d.child(div().absolute().top(px(3.)).right(px(3.)).size(px(8.)).rounded_full().bg(t.accent).border_2().border_color(t.sidebar))
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.with_app(cx, |app, cx| app.view_button(super::app::AppView::Activity, cx)))),
            )
            .child(
                place("open-calendar", "Calendar", Icon::new(IconName::Calendar).size(px(16.)).text_color(tone(self.data.calendar_active)).into_any_element(), self.data.calendar_active)
                    .on_click(cx.listener(|this, _, _, cx| this.with_app(cx, |app, cx| app.view_button(super::app::AppView::Calendar, cx)))),
            )
            .child(
                place("open-recordings", "Recordings", svg_icon("video", 16., tone(self.data.recordings_active)).into_any_element(), self.data.recordings_active)
                    .on_click(cx.listener(|this, _, _, cx| this.with_app(cx, |app, cx| app.view_button(super::app::AppView::Recordings, cx)))),
            )
            .child(
                glyph_button("open-settings", Icon::new(IconName::Settings).size(px(16.)).text_color(t.text_secondary), false, t)
                    .a11y_button("Settings")
                    .tooltip(|window, cx| gpui_component::tooltip::Tooltip::new("Settings").build(window, cx))
                    .on_click(cx.listener(|this, _, _, cx| this.with_app(cx, |app, cx| app.open_settings(super::settings::SettingsPage::General, cx)))),
            )
            .into_any_element()
    }
}

impl Render for SidebarView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.last_render = Instant::now();
        let t = Theme::current(cx);
        let w = self.width;
        // Nothing typed and the cursor elsewhere: the field shows its keys.
        let search_idle = {
            let search = self.data.search.read(cx);
            search.value().is_empty() && self.data.highlight.is_none() && !gpui::Focusable::focus_handle(search, cx).is_focused(window)
        };
        let home = self.data.space == SidebarSpace::Home;
        let sizes: Rc<Vec<Size<Pixels>>> = Rc::new(
            self.data
                .rows
                .iter()
                .map(|r| size(px(w), px(row_height(r))))
                .collect(),
        );


        let scroll_handle = self.scroll.base_handle().clone();
        // The section the list's top row is in, once its own heading has
        // scrolled out of sight.
        let pinned_section: Option<String> = {
            let top = -f32::from(scroll_handle.offset().y);
            let mut y = 0.;
            let mut current = None;
            for row in &self.data.rows {
                if y > top {
                    break;
                }
                if let SideRow::Section { label, .. } = row {
                    current = Some((label.clone(), y));
                }
                y += row_height(row);
            }
            current.filter(|(_, at)| *at < top - 1.).map(|(label, _)| label)
        };
        let more_below = scroll_handle.offset().y > -scroll_handle.max_offset().y + px(1.);
        v_flex()
            .id("sidebar-pane")
            .a11y_group("Sidebar")
            .w(px(w))
            .h_full()
            .flex_none()
            .relative()
            .bg(t.sidebar)
            .child(super::grain::grain())
            .border_r_1()
            .border_color(t.sidebar_border)
            // A team's space is headed by its name; your own by Search.
            .when_some(self.data.team_name.clone(), |d, name| {
                d.child(
                    h_flex()
                        .h(px(40.))
                        .mb(px(-6.))
                        .px(px(TEXT_EDGE))
                        .items_end()
                        .text_size(px(14.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.text)
                        .child(div().min_w_0().map(|d| self.data.look.name_clip(d)).child(self.data.look.name_el(&name))),
                )
            })
            // Search, the width of the sidebar.
            .child(
                h_flex()
                    // (The window's bar's height less its rule, so the
                    // hairline under this row, once the list has scrolled,
                    // meets the bar's across the sidebar's edge.)
                    .h(px(43.))
                    .px(px(GUTTER))
                    .gap(px(6.))
                    .items_center()
                    .child(
                        // A field, drawn as one: an outline, and the keys
                        // that put the cursor in it while it is empty.
                        div()
                            .id("act-search")
                            .flex_1()
                            .min_w_0()
                            .h(px(32.))
                            // (10 in from each end, its outline counted.)
                            .px(px(9.))
                            .rounded(px(corner::CONTROL))
                            .border_1()
                            .border_color(t.border)
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .hover(|e| e.bg(t.sidebar_item_background))
                            .child(Icon::new(IconName::Search).size(px(15.)).text_color(t.text_tertiary))
                            // (The input sets its text in from its own edge:
                            // taken back, so the word is 8 from the glyph.)
                            .child(div().flex_1().min_w_0().mx(px(-INPUT_INSET)).text_size(px(13.)).child(Input::new(&self.data.search).appearance(false)))
                            .when(search_idle, |d| {
                                d.child(h_flex().flex_none().gap(px(3.)).children(self.data.search_keys.iter().map(|cap| keycap(cap.clone(), &t))))
                            })
                            .when(self.data.highlight.is_some() || !self.data.search.read(cx).value().is_empty(), |d| {
                                d.child(
                                    div()
                                        .id("act-search-clear")
                                        .a11y_button("Clear search")
                                        .size(px(18.))
                                        .flex_none()
                                        .rounded(px(5.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .hover(|e| e.bg(t.overlay))
                                        .child(svg_icon("x", 11., t.text_tertiary))
                                        .on_click(cx.listener(|this, _, window, cx| this.with_app(cx, |app, cx| app.clear_sidebar_filter(window, cx)))),
                                )
                            }),
                    )
                    .when(self.data.loading, |d| d.child(super::motion::spinner("sidebar-loading", 13., t.text_tertiary)))
                    .child(
                        glyph_button("act-new", svg_icon("square-pen", 15., t.text_secondary), false, &t)
                            .a11y_button("New chat")
                            // (A control of the field's height and outline beside it.)
                            .size(px(32.))
                            .rounded(px(corner::CONTROL))
                            .border_1()
                            .border_color(t.border)
                            .tooltip(|window, cx| gpui_component::tooltip::Tooltip::new("New chat").build(window, cx))
                            .on_click(cx.listener(|this, _, _, cx| this.with_app(cx, |app, cx| app.open_new_chat(cx)))),
                    ),
            )
            // Under Search your own space has the list alone (the places
            // besides the chats are at the foot, beside you): the
            // calendar's month while the calendar shows, and what is
            // waiting on you while something is. A team's has its channels.
            .when(home, |d| {
                let waiting = self.data.waiting.len() + self.data.waiting_more > 0;
                d.children(self.data.mini_month.clone().map(|m| self.render_mini_month(m, &t, cx)))
                    .when(waiting && self.data.agenda.is_none() && self.data.highlight.is_none(), |d| d.child(self.render_waiting(&t, cx)))
                    .when(!self.data.drafts.is_empty() && self.data.agenda.is_none(), |d| d.child(self.render_drafts(&t, cx)))
            })
            .when(!home, |d| d.child(div().px(px(TEXT_EDGE)).pt(px(6.)).pb(px(4.)).text_size(px(SECTION_TEXT)).font_weight(FontWeight::SEMIBOLD).text_color(t.sidebar_text_muted).child(spaced_caps("Channels"))))
            // Beside the Activity feed the list is what is unread, said so.
            .when(self.data.unread_only, |d| {
                d.child(div().px(px(TEXT_EDGE)).pt(px(6.)).pb(px(4.)).text_size(px(SECTION_TEXT)).font_weight(FontWeight::SEMIBOLD).text_color(t.sidebar_text_muted).child(spaced_caps("Unread")))
                    .when(self.data.rows.is_empty(), |d| {
                        d.child(
                            v_flex()
                                .px(px(TEXT_EDGE))
                                .pt(px(6.))
                                .gap(px(3.))
                                .child(div().text_size(px(13.)).text_color(t.sidebar_text).child("You're all caught up."))
                                .child(div().text_size(px(12.)).text_color(t.text_tertiary).child("Chats and channels with something new are listed here.")),
                        )
                    })
            })
            // In the calendar, today's meetings in the list's place.
            .children(self.data.agenda.clone().map(|items| self.render_agenda(items, &t, cx)))
            // Virtualized chat / teams list, under a hairline once it scrolls
            // so a row cut by the places above it ends at an edge.
            .when(self.data.agenda.is_none(), |d| d.child(
                div()
                    .id("sidebar-list")
                    .a11y_list(if home { "Chats" } else { "Channels" })
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .when(self.scroll.base_handle().offset().y < px(-1.), |d| d.border_t_1().border_color(t.sidebar_border))

                    .child(
                        // The scrollbar overlays the list's viewport, so the
                        // list must span the full sidebar width for the thumb
                        // to hug the edge — rows carry the horizontal padding.
                        v_virtual_list(cx.entity(), "sidebar", sizes, move |this, range, w, cx| {
                            range.map(|i| this.render_side_row(i, w, cx)).collect::<Vec<_>>()
                        })
                        .size_full()
                        .with_sizing_behavior(ListSizingBehavior::Auto)
                        .track_scroll(&self.scroll),
                    )
                    .on_scroll_wheel(cx.listener(|this, e: &gpui::ScrollWheelEvent, window, cx| {
                        let e = e.clone();
                        let size = window.viewport_size();
                        this.with_app(cx, |app, cx| app.sidebar_wheel(&e, size, cx));
                    }))
                    .on_mouse_down(
                        gpui::MouseButton::Middle,
                        cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                            let handle = scroll_handle.clone();
                            let at = e.position;
                            this.with_app(cx, |app, cx| app.start_autoscroll(super::scroll_target::ScrollTarget::Handle(handle), at, cx));
                            cx.stop_propagation();
                        }),
                    )
                    .child(super::scrollbar::vertical(&super::scroll_target::ScrollTarget::from(self.scroll.base_handle()), &self.bar))
                    // The heading of the section scrolled past stays pinned
                    // over the list, so a scrolled list keeps its context.
                    .children(pinned_section.map(|label| {
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .right_0()
                            .h(px(PINNED_HEADING_H))
                            .px(px(TEXT_EDGE))
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .bg(t.sidebar)
                            .border_b_1()
                            .border_color(t.sidebar_border)
                            .occlude()
                            .text_size(px(SECTION_TEXT))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.sidebar_text_muted)
                            .child(spaced_caps(&label))
                            .child(Icon::new(IconName::ChevronDown).size(px(11.)).text_color(t.text_ghost))
                    }))
                    // A short shade at the bottom, over the footer, while rows go on.
                    .when(more_below, |d| {
                        d.child(
                            div()
                                .absolute()
                                .bottom_0()
                                .left_0()
                                .right_0()
                                .h(px(22.))
                                .bg(gpui::linear_gradient(180., gpui::linear_color_stop(gpui::Hsla { a: 0., ..t.sidebar }, 0.), gpui::linear_color_stop(t.sidebar, 0.65))),
                        )
                    }),
            ))
            .children(self.render_activity_stack(cx))
            .child(self.render_me(&t, cx))
    }
}

/// An unnamed group's title where the list has no room for it whole: its
/// members' first names ("Miles, Julian, Nora +2"), so the names that tell
/// it from the next group are not the ones cut. None where the title fits,
/// is the group's own, or two members share a first name.
fn short_group_title(title: &str, titled: bool, room: usize) -> Option<String> {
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

#[cfg(test)]
mod group_title_tests {
    use super::short_group_title;

    #[test]
    fn a_long_unnamed_group_is_its_first_names() {
        let title = "Miles Carrington, Julian Ashford, Nora Ellison +2";
        assert_eq!(short_group_title(title, false, 27).as_deref(), Some("Miles, Julian, Nora +2"));
        // One that fits, or has a name of its own, is left as it is.
        assert_eq!(short_group_title("Julian Ashford, Henry Langford", false, 27), None);
        assert_eq!(short_group_title(title, true, 27), None);
        // Two of one first name would read as one person twice.
        assert_eq!(short_group_title("Julian Ashford, Julian Marx, Nora Ellison", false, 27), None);
    }
}

/// The letters on each team's tile, in the teams' order, in capitals:
/// its first two words' initials ("AP"; a name of one word gives its
/// first two letters, "IT"). Teams that would show the same letters move
/// on together to their first and last words' initials, and then to their
/// first word's first two letters, until no two match (or none has
/// another form to try).
pub(crate) fn team_tile_labels(names: &[String]) -> Vec<String> {
    let upper = |word: &str| word.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default();
    let forms: Vec<[String; 3]> = names
        .iter()
        .map(|name| {
            let words: Vec<&str> = name.split_whitespace().filter(|word| word.chars().next().is_some_and(char::is_alphanumeric)).collect();
            let head = words.first().copied().unwrap_or_default();
            let two = head.chars().take(2).collect::<String>().to_uppercase();
            match (words.get(1), words.last()) {
                (Some(second), Some(last)) => [format!("{}{}", upper(head), upper(second)), format!("{}{}", upper(head), upper(last)), two],
                _ => [two.clone(), two.clone(), two],
            }
        })
        .collect();
    let mut level = vec![0usize; forms.len()];
    for _ in 0..2 {
        let shown: Vec<&String> = forms.iter().zip(&level).map(|(forms, level)| &forms[*level]).collect();
        let clashing: Vec<bool> = shown.iter().map(|label| shown.iter().filter(|other| other == &label).count() > 1).collect();
        for (level, clashing) in level.iter_mut().zip(clashing) {
            if clashing && *level < 2 {
                *level += 1;
            }
        }
    }
    forms.iter().zip(level).map(|(forms, level)| forms[level].clone()).collect()
}

#[cfg(test)]
mod team_tile_tests {
    use super::team_tile_labels;

    #[test]
    fn two_teams_never_show_the_same_letters_where_their_names_differ() {
        let names: Vec<String> = ["IT", "Pricing Platform", "Development - Larkspur Golden Triangle", "Disposition - Larkspur Escena", "Ask Larkspur", "AppDev Larkspur Website", "AppDev Larkspur Notifications"]
            .iter()
            .map(|name| name.to_string())
            .collect();
        assert_eq!(team_tile_labels(&names), ["IT", "PP", "DT", "DE", "AA", "AW", "AN"]);
        // Where two teams' second forms match as well, both go on to their third.
        let more: Vec<String> = ["Ask Larkspur", "AppDev Larkspur Apps", "AppDev Micro Apps"].iter().map(|name| name.to_string()).collect();
        assert_eq!(team_tile_labels(&more), ["AS", "AP", "AM"]);
    }
}
