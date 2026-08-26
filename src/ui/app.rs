use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use futures::channel::oneshot;
use gpui::prelude::FluentBuilder as _;
use std::rc::Rc;

use gpui::{
    div, hsla, px, size, AnyElement, App, AppContext as _, Context, Entity, FocusHandle, Focusable,
    FontWeight, Hsla, InteractiveElement, IntoElement, ListSizingBehavior, ParentElement, Pixels,
    Render, ScrollHandle, SharedString, Size, StatefulInteractiveElement, Styled, Window,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::scroll::Scrollbar;
use gpui_component::text::TextView;
use gpui_component::{
    h_flex, v_flex, v_virtual_list, ActiveTheme as _, Selectable as _, Sizable as _, Theme,
    ThemeMode, VirtualListScrollHandle,
};

use crate::api::models::{CalendarEvent, Chat, Message, UpdatesResponse};
use crate::api::TeamsClient;
use crate::util::{html_to_text, short_time};

#[derive(Clone, Copy, PartialEq, Eq)]
enum AppView {
    Chat,
    Calendar,
}

#[derive(Clone)]
struct ChatVm {
    id: String,
    title: String,
    preview: String,
    unread: bool,
    other_mri: Option<String>,
}

#[derive(Clone)]
struct FolderVm {
    id: String,
    name: String,
    chats: Vec<ChatVm>,
}

#[derive(Clone)]
struct TeamVm {
    id: String,
    name: String,
    channels: Vec<ChatVm>,
}

struct EventVm {
    subject: String,
    time_range: String,
    location: String,
    organizer: String,
    online: bool,
}

struct MessageVm {
    id: String,
    sender: String,
    html: String,
    time: String,
    from_me: bool,
}

/// One rendered row of the (virtualized) sidebar list.
#[derive(Clone)]
enum SideRow {
    /// Small-caps section divider (PINNED, Larkspur, RECENT, TEAMS AND CHANNELS…).
    Section { key: String, label: String },
    /// A chat or direct message.
    Conv(ChatVm),
    /// An expandable team row.
    Team { id: String, name: String },
    /// A channel nested under a team.
    Channel(ChatVm),
}

pub struct AppRoot {
    client: Arc<TeamsClient>,
    rt: tokio::runtime::Handle,
    my_id: String,
    my_name: String,
    focus_handle: FocusHandle,

    dark: bool,
    view: AppView,

    folders: Vec<FolderVm>,
    recent: Vec<ChatVm>,
    teams: Vec<TeamVm>,
    events: Vec<EventVm>,
    expanded: HashMap<String, bool>,
    /// Flattened, cached rows for the virtualized sidebar (rebuilt each render).
    side_rows: Vec<SideRow>,

    selected: Option<String>,
    selected_title: String,
    messages: Vec<MessageVm>,
    last_message_id: Option<String>,

    sidebar_scroll: VirtualListScrollHandle,
    transcript_scroll: ScrollHandle,
    input: Entity<InputState>,
    search: Entity<InputState>,
    search_query: String,

    sending: bool,
    pending_clear: bool,
    status: Option<String>,
    poll_tick: u64,
}

impl AppRoot {
    pub fn new(
        client: Arc<TeamsClient>,
        rt: tokio::runtime::Handle,
        my_id: String,
        my_name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Theme::change(ThemeMode::Dark, Some(window), cx);

        let input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Type a message, press Enter"));
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search chats"));

        cx.subscribe(&input, |this, _input, event: &InputEvent, cx| {
            if let InputEvent::PressEnter { .. } = event {
                this.send_current_message(cx);
            }
        })
        .detach();
        cx.subscribe(&search, |this, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.search_query = input.read(cx).value().to_string();
                cx.notify();
            }
        })
        .detach();

        // Real-time-ish updates: poll the open conversation every few seconds and
        // refresh the sidebar periodically.
        cx.spawn(async move |this, cx| {
            let mut n = 0u64;
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(3))
                    .await;
                let alive = this.update(cx, |this, cx| {
                    if this.selected.is_some() {
                        this.load_messages(true, cx);
                    }
                    if n % 10 == 0 {
                        this.load_updates(true, cx);
                    }
                    this.poll_tick = n;
                });
                if alive.is_err() {
                    break;
                }
                n += 1;
            }
        })
        .detach();

        let mut this = Self {
            client,
            rt,
            my_id,
            my_name,
            focus_handle: cx.focus_handle(),
            dark: true,
            view: match std::env::var("TEAMS_VIEW").as_deref() {
                Ok("calendar") => AppView::Calendar,
                _ => AppView::Chat,
            },
            folders: Vec::new(),
            recent: Vec::new(),
            teams: Vec::new(),
            events: Vec::new(),
            expanded: HashMap::new(),
            side_rows: Vec::new(),
            selected: None,
            selected_title: "Select a chat".into(),
            messages: Vec::new(),
            last_message_id: None,
            sidebar_scroll: VirtualListScrollHandle::new(),
            transcript_scroll: ScrollHandle::new(),
            input,
            search,
            search_query: String::new(),
            sending: false,
            pending_clear: false,
            status: Some("Loading…".into()),
            poll_tick: 0,
        };
        this.load_updates(false, cx);
        this.load_calendar(cx);
        this
    }

    fn spawn_api<T, Fut, Done>(&self, cx: &mut Context<Self>, fut: Fut, on_done: Done)
    where
        T: Send + 'static,
        Fut: std::future::Future<Output = Result<T>> + Send + 'static,
        Done: FnOnce(&mut Self, Result<T>, &mut Context<Self>) + 'static,
    {
        let (tx, rx) = oneshot::channel();
        self.rt.spawn(async move {
            let _ = tx.send(fut.await);
        });
        cx.spawn(async move |this, cx| {
            let result = rx
                .await
                .unwrap_or_else(|_| Err(anyhow::anyhow!("background task was dropped")));
            let _ = this.update(cx, |this, cx| on_done(this, result, cx));
        })
        .detach();
    }

    fn load_updates(&mut self, silent: bool, cx: &mut Context<Self>) {
        if !silent {
            self.status = Some("Loading chats…".into());
            cx.notify();
        }
        let client = self.client.clone();
        let my_id = self.my_id.clone();
        let my_name = self.my_name.clone();
        self.spawn_api(
            cx,
            async move { client.list_updates().await },
            move |this, result, cx| {
                match result {
                    Ok(updates) => {
                        let (folders, recent, teams) = build_sidebar(&my_id, &my_name, updates);
                        log::info!(
                            "sidebar: folders=[{}] recent={} teams={}",
                            folders
                                .iter()
                                .map(|f| format!("{}({})", f.name, f.chats.len()))
                                .collect::<Vec<_>>()
                                .join(", "),
                            recent.len(),
                            teams.len()
                        );
                        this.folders = folders;
                        this.recent = recent;
                        this.teams = teams;
                        // Optional: auto-open a conversation on first load (dev aid).
                        if this.selected.is_none() {
                            if let Ok(open) = std::env::var("TEAMS_OPEN") {
                                if let Some(c) = this.find_chat(&open) {
                                    let title = c.title.clone();
                                    this.select_conversation(open, title, cx);
                                }
                            }
                        }
                        if !silent {
                            this.status = None;
                        }
                        this.resolve_profiles(cx);
                    }
                    Err(e) => this.status = Some(format!("Failed to load chats: {e}")),
                }
                cx.notify();
            },
        );
    }

    fn load_calendar(&mut self, cx: &mut Context<Self>) {
        let now = chrono::Local::now();
        let start = now
            .date_naive()
            .and_hms_opt(0, 0, 0)
            .unwrap()
            .and_utc()
            .to_rfc3339();
        let end = (now + chrono::Duration::days(7))
            .date_naive()
            .and_hms_opt(0, 0, 0)
            .unwrap()
            .and_utc()
            .to_rfc3339();
        let client = self.client.clone();
        self.spawn_api(
            cx,
            async move { client.list_calendar(&start, &end).await },
            |this, result, cx| {
                if let Ok(events) = result {
                    this.events = events.into_iter().map(build_event).collect();
                    log::info!("calendar: {} events", this.events.len());
                    cx.notify();
                }
            },
        );
    }

    /// Collect distinct 1:1 MRIs across folders + recent and resolve real names.
    fn resolve_profiles(&mut self, cx: &mut Context<Self>) {
        let mut seen = std::collections::HashSet::new();
        let mris: Vec<String> = self
            .folders
            .iter()
            .flat_map(|f| f.chats.iter())
            .chain(self.recent.iter())
            .filter_map(|c| c.other_mri.clone())
            .filter(|m| seen.insert(m.clone()))
            .collect();
        if mris.is_empty() {
            return;
        }
        let client = self.client.clone();
        self.spawn_api(
            cx,
            async move { client.fetch_profiles(&mris).await },
            |this, result, cx| {
                if let Ok(names) = result {
                    let apply = |c: &mut ChatVm| {
                        if let Some(mri) = &c.other_mri {
                            if let Some(name) = names.get(mri) {
                                c.title = name.clone();
                            }
                        }
                    };
                    for f in this.folders.iter_mut() {
                        f.chats.iter_mut().for_each(apply);
                    }
                    this.recent.iter_mut().for_each(apply);
                    if let Some(sel) = &this.selected {
                        if let Some(c) = this.find_chat(sel) {
                            this.selected_title = c.title.clone();
                        }
                    }
                    cx.notify();
                }
            },
        );
    }

    fn find_chat(&self, id: &str) -> Option<&ChatVm> {
        self.folders
            .iter()
            .flat_map(|f| f.chats.iter())
            .chain(self.recent.iter())
            .chain(self.teams.iter().flat_map(|t| t.channels.iter()))
            .find(|c| c.id == id)
    }

    fn select_conversation(&mut self, id: String, title: String, cx: &mut Context<Self>) {
        if self.selected.as_deref() == Some(id.as_str()) {
            return;
        }
        self.selected = Some(id);
        self.selected_title = title;
        self.messages.clear();
        self.last_message_id = None;
        self.load_messages(false, cx);
        cx.notify();
    }

    fn load_messages(&mut self, silent: bool, cx: &mut Context<Self>) {
        let Some(conv_id) = self.selected.clone() else {
            return;
        };
        let conv_for_check = conv_id.clone();
        let my_id = self.my_id.clone();
        let client = self.client.clone();
        if !silent {
            self.status = Some("Loading messages…".into());
            cx.notify();
        }
        self.spawn_api(
            cx,
            async move { client.get_messages(&conv_id, 50).await },
            move |this, result, cx| {
                // Ignore results for a conversation the user already navigated away from.
                if this.selected.as_deref() != Some(conv_for_check.as_str()) {
                    return;
                }
                match result {
                    Ok(msgs) => {
                        this.messages = build_message_list(&my_id, msgs);
                        let new_last = this.messages.last().map(|m| m.time.clone());
                        let changed = new_last != this.last_message_id;
                        this.last_message_id = new_last;
                        if changed || !silent {
                            this.transcript_scroll.scroll_to_bottom();
                        }
                        if !silent {
                            this.status = None;
                        }
                    }
                    Err(e) => {
                        if !silent {
                            this.status = Some(format!("Failed to load messages: {e}"));
                        }
                    }
                }
                cx.notify();
            },
        );
    }

    fn send_current_message(&mut self, cx: &mut Context<Self>) {
        if self.sending {
            return;
        }
        let Some(conv_id) = self.selected.clone() else {
            return;
        };
        let text = self.input.read(cx).value().trim().to_string();
        if text.is_empty() {
            return;
        }
        let html = format!("<p>{}</p>", escape_html(&text));
        self.pending_clear = true;
        self.sending = true;
        cx.notify();
        let client = self.client.clone();
        self.spawn_api(
            cx,
            async move { client.send_message(&conv_id, &html).await },
            |this, result, cx| {
                this.sending = false;
                match result {
                    Ok(()) => this.load_messages(false, cx),
                    Err(e) => this.status = Some(format!("Send failed: {e}")),
                }
                cx.notify();
            },
        );
    }

    fn is_expanded(&self, key: &str) -> bool {
        self.expanded.get(key).copied().unwrap_or(true)
    }

    fn expanded_or(&self, key: &str, default: bool) -> bool {
        self.expanded.get(key).copied().unwrap_or(default)
    }

    fn toggle(&mut self, key: &str, cx: &mut Context<Self>) {
        let cur = self.is_expanded(key);
        self.expanded.insert(key.to_string(), !cur);
        cx.notify();
    }

    /// Flatten the chat sidebar tree into virtualizable rows.
    fn sidebar_rows(&self) -> Vec<SideRow> {
        let mut rows = Vec::new();
        let q = self.search_query.trim().to_lowercase();

        if !q.is_empty() {
            // Flat, header-less filtered list across chats and channels.
            for c in self
                .folders
                .iter()
                .flat_map(|f| f.chats.iter())
                .chain(self.recent.iter())
                .chain(self.teams.iter().flat_map(|t| t.channels.iter()))
            {
                if c.title.to_lowercase().contains(&q) || c.preview.to_lowercase().contains(&q) {
                    rows.push(SideRow::Conv(c.clone()));
                }
            }
            return rows;
        }

        for f in &self.folders {
            rows.push(SideRow::Section {
                key: f.id.clone(),
                label: f.name.clone(),
            });
            if self.is_expanded(&f.id) {
                rows.extend(f.chats.iter().cloned().map(SideRow::Conv));
            }
        }
        rows.push(SideRow::Section {
            key: "__recent".into(),
            label: "Recent".into(),
        });
        if self.is_expanded("__recent") {
            rows.extend(self.recent.iter().cloned().map(SideRow::Conv));
        }

        if !self.teams.is_empty() {
            rows.push(SideRow::Section {
                key: "__teams".into(),
                label: "Teams and channels".into(),
            });
            if self.expanded_or("__teams", false) {
                for t in &self.teams {
                    rows.push(SideRow::Team {
                        id: t.id.clone(),
                        name: t.name.clone(),
                    });
                    if self.expanded_or(&t.id, false) {
                        rows.extend(t.channels.iter().cloned().map(SideRow::Channel));
                    }
                }
            }
        }
        rows
    }

    fn render_nav(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let nav_button = |view: AppView, label: &'static str, cx: &mut Context<Self>| {
            Button::new(label)
                .label(label)
                .ghost()
                .small()
                .selected(self.view == view)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.view = view;
                    cx.notify();
                }))
        };
        h_flex()
            .w_full()
            .px_3()
            .py_2()
            .gap_1()
            .items_center()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(nav_button(AppView::Chat, "Chat", cx))
            .child(nav_button(AppView::Calendar, "Calendar", cx))
            .child(div().flex_1())
            .child(
                Button::new("theme")
                    .label(if self.dark { "☾ Dark" } else { "☀ Light" })
                    .ghost()
                    .small()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.dark = !this.dark;
                        let mode = if this.dark {
                            ThemeMode::Dark
                        } else {
                            ThemeMode::Light
                        };
                        Theme::change(mode, Some(window), cx);
                        cx.notify();
                    })),
            )
    }

    fn render_sidebar(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        self.side_rows = self.sidebar_rows();
        let sizes: Rc<Vec<Size<Pixels>>> = Rc::new(
            self.side_rows
                .iter()
                .map(|r| match r {
                    SideRow::Section { .. } => size(px(288.), px(30.)),
                    SideRow::Conv(_) => size(px(288.), px(58.)),
                    SideRow::Team { .. } => size(px(288.), px(40.)),
                    SideRow::Channel(_) => size(px(288.), px(34.)),
                })
                .collect(),
        );

        v_flex()
            .w(px(288.))
            .h_full()
            .flex_shrink_0()
            .border_r_1()
            .border_color(cx.theme().border)
            .when(self.view == AppView::Chat, |this| {
                this.child(
                    div()
                        .p_2()
                        .border_b_1()
                        .border_color(cx.theme().border)
                        .child(Input::new(&self.search).cleanable(true)),
                )
            })
            .child(
                div().relative().flex_1().min_h_0().child(
                    v_virtual_list(
                        cx.entity(),
                        "sidebar",
                        sizes,
                        move |this, range, window, cx| {
                            range
                                .map(|i| this.render_side_row(i, window, cx))
                                .collect::<Vec<_>>()
                        },
                    )
                    .size_full()
                    .with_sizing_behavior(ListSizingBehavior::Auto)
                    .track_scroll(&self.sidebar_scroll),
                )
                .child(Scrollbar::vertical(&self.sidebar_scroll)),
            )
    }

    fn render_side_row(&self, ix: usize, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(row) = self.side_rows.get(ix).cloned() else {
            return div().into_any_element();
        };
        match row {
            SideRow::Section { key, label } => {
                let expanded = self.expanded_or(&key, key != "__teams");
                div()
                    .id(SharedString::from(format!("h-{key}")))
                    .h(px(30.))
                    .px_3()
                    .flex()
                    .items_center()
                    .gap_1()
                    .cursor_pointer()
                    .text_xs()
                    .font_weight(FontWeight::BOLD)
                    .text_color(cx.theme().muted_foreground)
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle(&key, cx)))
                    .child(if expanded { "▾" } else { "▸" })
                    .child(label.to_uppercase())
                    .into_any_element()
            }
            SideRow::Conv(chat) => self.render_conv_row(&chat, false, cx),
            SideRow::Channel(chat) => self.render_conv_row(&chat, true, cx),
            SideRow::Team { id, name } => {
                let expanded = self.expanded_or(&id, false);
                let (bg, fg) = avatar_colors(&name);
                h_flex()
                    .id(SharedString::from(format!("t-{id}")))
                    .h(px(40.))
                    .px_3()
                    .gap_2()
                    .items_center()
                    .cursor_pointer()
                    .hover(|d| d.bg(cx.theme().accent.opacity(0.6)))
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle(&id, cx)))
                    .child(
                        div()
                            .w_3()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(if expanded { "▾" } else { "▸" }),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .size_6()
                            .rounded_md()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(bg)
                            .text_color(fg)
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .child(initials(&name)),
                    )
                    .child(div().flex_1().min_w_0().truncate().text_sm().child(name))
                    .into_any_element()
            }
        }
    }

    fn render_conv_row(&self, chat: &ChatVm, channel: bool, cx: &mut Context<Self>) -> AnyElement {
        let is_sel = self.selected.as_deref() == Some(chat.id.as_str());
        let (bg, fg) = avatar_colors(&chat.title);
        let id = chat.id.clone();
        let title = chat.title.clone();

        if channel {
            // Compact, indented channel row: "# name".
            return h_flex()
                .id(SharedString::from(format!("ch-{}", chat.id)))
                .h(px(34.))
                .pl_8()
                .pr_3()
                .gap_2()
                .items_center()
                .cursor_pointer()
                .when(is_sel, |d| d.bg(cx.theme().accent))
                .when(!is_sel, |d| d.hover(|d| d.bg(cx.theme().accent.opacity(0.6))))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.select_conversation(id.clone(), title.clone(), cx)
                }))
                .child(div().text_color(cx.theme().muted_foreground).child("#"))
                .child(div().flex_1().min_w_0().truncate().text_sm().child(chat.title.clone()))
                .into_any_element();
        }

        h_flex()
            .id(SharedString::from(format!("c-{}", chat.id)))
            .h(px(58.))
            .px_3()
            .gap_2()
            .items_center()
            .cursor_pointer()
            .when(is_sel, |d| d.bg(cx.theme().accent))
            .when(!is_sel, |d| d.hover(|d| d.bg(cx.theme().accent.opacity(0.6))))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.select_conversation(id.clone(), title.clone(), cx)
            }))
            .child(
                div()
                    .flex_shrink_0()
                    .size_8()
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(bg)
                    .text_color(fg)
                    .text_xs()
                    .font_weight(FontWeight::BOLD)
                    .child(initials(&chat.title)),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_0p5()
                    .child(
                        div()
                            .truncate()
                            .text_sm()
                            .when(chat.unread, |d| d.font_weight(FontWeight::BOLD))
                            .child(chat.title.clone()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(chat.preview.clone()),
                    ),
            )
            .when(chat.unread, |d| {
                d.child(
                    div()
                        .flex_shrink_0()
                        .size_2()
                        .rounded_full()
                        .bg(cx.theme().primary),
                )
            })
            .into_any_element()
    }

    fn render_transcript(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let has_selection = self.selected.is_some();
        let sending = self.sending;

        let mut list = v_flex().p_2().gap_1();
        for msg in &self.messages {
            list = list.child(render_message(msg, cx));
        }

        v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(
                div()
                    .px_5()
                    .py_3()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .font_weight(FontWeight::BOLD)
                    .child(self.selected_title.clone()),
            )
            .child(
                div().relative().flex_1().min_h_0().child(
                    div()
                        .id("transcript")
                        .size_full()
                        .overflow_y_scroll()
                        .track_scroll(&self.transcript_scroll)
                        .child(list),
                )
                .child(Scrollbar::vertical(&self.transcript_scroll)),
            )
            .when(has_selection, |this| {
                this.child(
                    div()
                        .p_3()
                        .border_t_1()
                        .border_color(cx.theme().border)
                        .child(Input::new(&self.input).disabled(sending)),
                )
            })
    }

    fn render_calendar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut list = v_flex().p_4().gap_2();
        if self.events.is_empty() {
            list = list.child(div().text_color(cx.theme().muted_foreground).child("No events"));
        }
        for e in &self.events {
            list = list.child(
                v_flex()
                    .p_3()
                    .gap_1()
                    .rounded(cx.theme().radius)
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().secondary)
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .font_weight(FontWeight::BOLD)
                                    .child(e.subject.clone()),
                            )
                            .when(e.online, |d| {
                                d.child(
                                    div()
                                        .text_xs()
                                        .px_1()
                                        .rounded_sm()
                                        .bg(cx.theme().primary)
                                        .text_color(cx.theme().primary_foreground)
                                        .child("Teams"),
                                )
                            }),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(e.time_range.clone()),
                    )
                    .when(!e.location.is_empty(), |d| {
                        d.child(div().text_xs().child(e.location.clone()))
                    })
                    .when(!e.organizer.is_empty(), |d| {
                        d.child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(format!("Organizer: {}", e.organizer)),
                        )
                    }),
            );
        }
        div()
            .flex_1()
            .h_full()
            .child(
                div()
                    .px_5()
                    .py_3()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .font_weight(FontWeight::BOLD)
                    .child("Calendar — next 7 days"),
            )
            .child(
                div()
                    .id("calendar")
                    .h_full()
                    .overflow_y_scroll()
                    .child(list),
            )
    }
}

impl Focusable for AppRoot {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for AppRoot {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.pending_clear {
            self.pending_clear = false;
            self.input
                .update(cx, |state, cx| state.set_value("", window, cx));
        }

        let body = match self.view {
            AppView::Calendar => div()
                .flex_1()
                .min_h_0()
                .child(self.render_calendar(cx))
                .into_any_element(),
            _ => h_flex()
                .flex_1()
                .min_h_0()
                .child(self.render_sidebar(cx))
                .child(self.render_transcript(cx))
                .into_any_element(),
        };

        v_flex()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(self.render_nav(cx))
            .child(body)
            .child(
                div()
                    .px_4()
                    .py_1()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(self.footer_text()),
            )
    }
}

impl AppRoot {
    /// Contextual footer text: a transient status if present, else a summary of
    /// the current view.
    fn footer_text(&self) -> String {
        if let Some(status) = &self.status {
            return status.clone();
        }
        match self.view {
            AppView::Calendar => format!("{} events · next 7 days", self.events.len()),
            AppView::Chat => {
                let n = self.folders.iter().map(|f| f.chats.len()).sum::<usize>()
                    + self.recent.len();
                format!("{n} chats")
            }
        }
    }
}

fn render_message(msg: &MessageVm, cx: &App) -> AnyElement {
    v_flex()
        .px_3()
        .py_1()
        .gap_0p5()
        .child(
            h_flex()
                .gap_2()
                .items_center()
                .child(
                    div()
                        .font_weight(FontWeight::BOLD)
                        .text_sm()
                        .text_color(if msg.from_me {
                            cx.theme().primary
                        } else {
                            cx.theme().foreground
                        })
                        .child(msg.sender.clone()),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(msg.time.clone()),
                ),
        )
        .child(
            div()
                .text_sm()
                .child(TextView::html(SharedString::from(format!("m-{}", msg.id)), msg.html.clone())),
        )
        .into_any_element()
}

/// Prepare Teams message HTML for the native HTML renderer. Emoji images are
/// replaced with their Unicode `alt`; other inline images (AMS/asyncgw) need an
/// authenticated fetch, so they become a small marker rather than a broken image.
fn sanitize_message_html(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(start) = rest.find("<img") {
        out.push_str(&rest[..start]);
        let Some(end) = rest[start..].find('>') else {
            rest = &rest[start + 4..];
            continue;
        };
        let tag = &rest[start..start + end + 1];
        if tag.contains("schema.skype.com/Emoji") {
            out.push_str(&attr(tag, "alt").unwrap_or_else(|| "🙂".into()));
        } else {
            out.push_str("🖼️ [image]");
        }
        rest = &rest[start + end + 1..];
    }
    out.push_str(rest);
    out
}

/// Extract an HTML attribute value (double-quoted) from a tag string.
fn attr(tag: &str, name: &str) -> Option<String> {
    let key = format!("{name}=\"");
    let start = tag.find(&key)? + key.len();
    let end = tag[start..].find('"')? + start;
    Some(tag[start..end].to_string())
}

// ---- view-model builders ----

fn build_sidebar(
    my_id: &str,
    my_name: &str,
    updates: UpdatesResponse,
) -> (Vec<FolderVm>, Vec<ChatVm>, Vec<TeamVm>) {
    let my_mri = format!("8:orgid:{my_id}");

    // Index every chat (including hidden ones, since foldered/favorited chats are
    // frequently marked hidden so they don't also appear under Recent).
    let mut chat_by_id: HashMap<String, ChatVm> = HashMap::new();
    for c in &updates.chats {
        chat_by_id.insert(c.id.clone(), build_chat_vm(&my_mri, c));
    }

    // Assign chats to their folders in the given order.
    let order = &updates.conversation_folders.conversation_folder_order;
    let folder_by_id: HashMap<&str, &crate::api::models::Folder> = updates
        .conversation_folders
        .conversation_folders
        .iter()
        .map(|f| (f.id.as_str(), f))
        .collect();

    let mut foldered: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut folders = Vec::new();
    // Only user-visible folder types with members.
    let visible = |ft: Option<&str>| {
        matches!(
            ft,
            Some("Favorites") | Some("UserCreated")
        )
    };
    for fid in order {
        let Some(folder) = folder_by_id.get(fid.as_str()) else {
            continue;
        };
        if !visible(folder.folder_type.as_deref()) {
            continue;
        }
        let mut chats = Vec::new();
        for item in &folder.conversation_folder_items {
            foldered.insert(item.conversation_id.clone());
            if let Some(vm) = chat_by_id.get(&item.conversation_id) {
                chats.push(vm.clone());
            } else {
                // Folder references a conversation not present in the chat list
                // (e.g. the self "notes" chat). Synthesize a minimal entry.
                chats.push(synthesize_chat(&item.conversation_id, my_name));
            }
        }
        if chats.is_empty() {
            continue;
        }
        folders.push(FolderVm {
            id: folder.id.clone(),
            name: folder.name.clone().unwrap_or_else(|| "Folder".into()),
            chats,
        });
    }

    // Everything not in a folder becomes "Recent", newest first.
    let mut recent: Vec<(String, ChatVm)> = updates
        .chats
        .iter()
        .filter(|c| !c.hidden && !foldered.contains(&c.id))
        .filter_map(|c| {
            let key = c
                .last_message
                .as_ref()
                .and_then(|m| m.compose_time.clone())
                .unwrap_or_default();
            chat_by_id.get(&c.id).map(|vm| (key, vm.clone()))
        })
        .collect();
    recent.sort_by(|a, b| b.0.cmp(&a.0));
    let recent = recent.into_iter().map(|(_, vm)| vm).collect();

    // Teams and their channels. In a delta payload the full channel set is the
    // union of hydrated `channels` and stub `availableChannels`; dedup by id and
    // sort with General first, then alphabetically.
    let teams = updates
        .teams
        .iter()
        .filter(|t| !t.is_deleted)
        .map(|t| {
            let mut seen = std::collections::HashSet::new();
            let mut channels: Vec<ChatVm> = t
                .channels
                .iter()
                .chain(t.available_channels.iter())
                .filter(|c| !c.is_deleted)
                .filter(|c| seen.insert(c.id.clone()))
                .map(|c| ChatVm {
                    id: c.id.clone(),
                    title: c.display_name.clone().unwrap_or_else(|| "Channel".into()),
                    preview: if c.is_general { "general".into() } else { String::new() },
                    unread: false,
                    other_mri: None,
                })
                .collect();
            channels.sort_by(|a, b| {
                let ga = a.preview == "general";
                let gb = b.preview == "general";
                gb.cmp(&ga).then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
            });
            TeamVm {
                id: t.id.clone(),
                name: t.display_name.clone().unwrap_or_else(|| "Team".into()),
                channels,
            }
        })
        .collect();

    (folders, recent, teams)
}

/// Build a placeholder chat for a folder item with no entry in the chat list.
fn synthesize_chat(conv_id: &str, my_name: &str) -> ChatVm {
    let title = if conv_id == "48:notes" || conv_id.starts_with("48:") {
        if my_name.is_empty() {
            "You".to_string()
        } else {
            format!("{my_name} (You)")
        }
    } else {
        "Chat".to_string()
    };
    ChatVm {
        id: conv_id.to_string(),
        title,
        preview: String::new(),
        unread: false,
        other_mri: None,
    }
}

fn build_chat_vm(my_mri: &str, c: &Chat) -> ChatVm {
    let last = c.last_message.as_ref();
    let other_mri = if c.is_one_on_one {
        c.members
            .iter()
            .find(|m| m.mri != my_mri && !m.mri.is_empty())
            .map(|m| m.mri.clone())
    } else {
        None
    };
    let title = c
        .title
        .clone()
        .filter(|t| !t.is_empty())
        .or_else(|| {
            last.and_then(|m| {
                if !c.is_last_message_from_me {
                    m.im_display_name.clone()
                } else {
                    None
                }
            })
        })
        .unwrap_or_else(|| {
            if c.is_one_on_one {
                "Direct chat".into()
            } else {
                "Group chat".into()
            }
        });
    let preview = last
        .and_then(|m| m.content.as_deref())
        .map(html_to_text)
        .map(|t| {
            let one_line = t.replace('\n', " ");
            let prefix = if c.is_last_message_from_me { "You: " } else { "" };
            let mut s = format!("{prefix}{one_line}");
            if s.chars().count() > 80 {
                s = s.chars().take(80).collect::<String>() + "…";
            }
            s
        })
        .unwrap_or_default();
    ChatVm {
        id: c.id.clone(),
        title,
        preview,
        unread: !c.is_read,
        other_mri,
    }
}

fn build_message_list(my_id: &str, msgs: Vec<Message>) -> Vec<MessageVm> {
    msgs.into_iter()
        .filter(|m| {
            matches!(m.kind.as_deref(), Some("Message"))
                && matches!(m.messagetype.as_deref(), Some("RichText/Html") | Some("Text"))
        })
        .filter_map(|m| {
            let content = m.content.clone().unwrap_or_default();
            // Skip messages whose visible text is empty (e.g. pure control markup).
            if html_to_text(&content).trim().is_empty() {
                return None;
            }
            let from_me = m.from_user_id().as_deref() == Some(my_id);
            Some(MessageVm {
                id: m.id.clone(),
                sender: m.imdisplayname.clone().unwrap_or_else(|| "Unknown".into()),
                html: sanitize_message_html(&content),
                time: m.composetime.as_deref().map(short_time).unwrap_or_default(),
                from_me,
            })
        })
        .collect()
}

fn build_event(e: CalendarEvent) -> EventVm {
    let fmt = |iso: &Option<String>| {
        iso.as_deref()
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
            .map(|dt| dt.with_timezone(&chrono::Local))
    };
    let time_range = match (fmt(&e.start_time), fmt(&e.end_time)) {
        (Some(s), Some(en)) => format!(
            "{} – {}",
            s.format("%a %b %-d, %-I:%M %p"),
            en.format("%-I:%M %p")
        ),
        (Some(s), None) => s.format("%a %b %-d, %-I:%M %p").to_string(),
        _ => e.start_time.clone().unwrap_or_default(),
    };
    EventVm {
        subject: e.subject.unwrap_or_else(|| "(no subject)".into()),
        time_range,
        location: e.location.unwrap_or_default(),
        organizer: e.organizer_name.unwrap_or_default(),
        online: e.is_online_meeting,
    }
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn initials(title: &str) -> String {
    let mut out = String::new();
    for word in title.split_whitespace().take(2) {
        if let Some(c) = word.chars().next() {
            out.push(c.to_ascii_uppercase());
        }
    }
    if out.is_empty() {
        out.push('#');
    }
    out
}

/// A stable (background, foreground) color pair derived from a name.
fn avatar_colors(seed: &str) -> (Hsla, Hsla) {
    let hash = seed.bytes().fold(0u32, |a, b| a.wrapping_mul(31).wrapping_add(b as u32));
    let hue = (hash % 360) as f32 / 360.0;
    (hsla(hue, 0.55, 0.45, 1.0), hsla(0.0, 0.0, 1.0, 1.0))
}
