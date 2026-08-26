use std::sync::Arc;

use anyhow::Result;
use futures::channel::oneshot;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    div, px, uniform_list, AnyElement, App, AppContext as _, Context, Entity, FocusHandle,
    Focusable, FontWeight, InteractiveElement, IntoElement, ParentElement, Render, ScrollStrategy,
    StatefulInteractiveElement, Styled, UniformListScrollHandle, Window,
};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::{h_flex, v_flex, ActiveTheme as _};

use crate::api::models::{Chat, Message};
use crate::api::TeamsClient;
use crate::util::{html_to_text, short_time};

/// A chat row as shown in the sidebar.
struct ChatVm {
    id: String,
    title: String,
    preview: String,
    unread: bool,
    sort_key: String,
    /// For 1:1 chats, the other participant's MRI, used to resolve a real name.
    other_mri: Option<String>,
}

/// A rendered message in the transcript.
struct MessageVm {
    sender: String,
    text: String,
    time: String,
}

pub struct AppRoot {
    client: Arc<TeamsClient>,
    rt: tokio::runtime::Handle,
    my_id: String,
    focus_handle: FocusHandle,

    chats: Vec<ChatVm>,
    selected: Option<usize>,
    messages: Vec<MessageVm>,
    chat_scroll: UniformListScrollHandle,
    message_scroll: UniformListScrollHandle,
    input: Entity<InputState>,

    sending: bool,
    pending_clear: bool,
    status: Option<String>,
}

impl AppRoot {
    pub fn new(
        client: Arc<TeamsClient>,
        rt: tokio::runtime::Handle,
        my_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Type a message, press Enter"));

        cx.subscribe(&input, |this, _input, event: &InputEvent, cx| {
            if let InputEvent::PressEnter { .. } = event {
                this.send_current_message(cx);
            }
        })
        .detach();

        let mut this = Self {
            client,
            rt,
            my_id,
            focus_handle: cx.focus_handle(),
            chats: Vec::new(),
            selected: None,
            messages: Vec::new(),
            chat_scroll: UniformListScrollHandle::new(),
            message_scroll: UniformListScrollHandle::new(),
            input,
            sending: false,
            pending_clear: false,
            status: Some("Loading chats…".into()),
        };
        this.load_chats(cx);
        this
    }

    /// Run `fut` on the tokio runtime and deliver its result on the GPUI thread.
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

    fn load_chats(&mut self, cx: &mut Context<Self>) {
        self.status = Some("Loading chats…".into());
        cx.notify();
        let client = self.client.clone();
        self.spawn_api(
            cx,
            async move { client.list_updates().await },
            |this, result, cx| {
                match result {
                    Ok(updates) => {
                        this.chats = build_chat_list(&this.my_id, updates.chats);
                        this.status = Some(format!("{} chats", this.chats.len()));
                        this.resolve_profiles(cx);
                    }
                    Err(e) => this.status = Some(format!("Failed to load chats: {e}")),
                }
                cx.notify();
            },
        );
    }

    /// Resolve real display names for 1:1 chats by batch-fetching profiles.
    fn resolve_profiles(&mut self, cx: &mut Context<Self>) {
        let mris: Vec<String> = {
            let mut seen = std::collections::HashSet::new();
            self.chats
                .iter()
                .filter_map(|c| c.other_mri.clone())
                .filter(|m| seen.insert(m.clone()))
                .collect()
        };
        if mris.is_empty() {
            return;
        }
        let client = self.client.clone();
        self.spawn_api(
            cx,
            async move { client.fetch_profiles(&mris).await },
            |this, result, cx| {
                if let Ok(names) = result {
                    for chat in this.chats.iter_mut() {
                        if let Some(mri) = &chat.other_mri {
                            if let Some(name) = names.get(mri) {
                                chat.title = name.clone();
                            }
                        }
                    }
                    cx.notify();
                }
            },
        );
    }

    fn select_chat(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.selected == Some(index) {
            return;
        }
        self.selected = Some(index);
        self.messages.clear();
        self.load_messages(cx);
        cx.notify();
    }

    fn load_messages(&mut self, cx: &mut Context<Self>) {
        let Some(index) = self.selected else { return };
        let Some(chat) = self.chats.get(index) else {
            return;
        };
        let conv_id = chat.id.clone();
        let my_id = self.my_id.clone();
        let client = self.client.clone();
        self.status = Some("Loading messages…".into());
        cx.notify();
        self.spawn_api(
            cx,
            async move { client.get_messages(&conv_id, 50).await },
            move |this, result, cx| {
                match result {
                    Ok(msgs) => {
                        this.messages = build_message_list(&my_id, msgs);
                        this.status = Some(format!("{} messages", this.messages.len()));
                        let last = this.messages.len().saturating_sub(1);
                        this.message_scroll
                            .scroll_to_item(last, ScrollStrategy::Bottom);
                    }
                    Err(e) => this.status = Some(format!("Failed to load messages: {e}")),
                }
                cx.notify();
            },
        );
    }

    fn send_current_message(&mut self, cx: &mut Context<Self>) {
        if self.sending {
            return;
        }
        let Some(index) = self.selected else { return };
        let Some(chat) = self.chats.get(index) else {
            return;
        };
        let text = self.input.read(cx).value().trim().to_string();
        if text.is_empty() {
            return;
        }
        let conv_id = chat.id.clone();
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
                    Ok(()) => this.load_messages(cx),
                    Err(e) => this.status = Some(format!("Send failed: {e}")),
                }
                cx.notify();
            },
        );
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        let count = self.chats.len();
        v_flex()
            .w(px(280.))
            .h_full()
            .flex_shrink_0()
            .border_r_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .px_4()
                    .py_3()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .font_weight(FontWeight::BOLD)
                    .child("Chats"),
            )
            .child(
                uniform_list("chats", count, move |range, _window, cx| {
                    let this = view.read(cx);
                    let mut rows = Vec::with_capacity(range.len());
                    for i in range {
                        let Some(chat) = this.chats.get(i) else {
                            continue;
                        };
                        let selected = this.selected == Some(i);
                        let title = chat.title.clone();
                        let preview = chat.preview.clone();
                        let unread = chat.unread;
                        let view = view.clone();
                        rows.push(
                            div()
                                .id(i)
                                .px_4()
                                .py_2()
                                .border_b_1()
                                .border_color(cx.theme().border)
                                .cursor_pointer()
                                .when(selected, |d| d.bg(cx.theme().accent))
                                .when(!selected, |d| d.hover(|d| d.bg(cx.theme().accent)))
                                .on_click(move |_, _window, cx| {
                                    view.update(cx, |this, cx| this.select_chat(i, cx));
                                })
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .items_center()
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .overflow_hidden()
                                                .when(unread, |d| d.font_weight(FontWeight::BOLD))
                                                .child(title),
                                        )
                                        .when(unread, |d| {
                                            d.child(
                                                div()
                                                    .size_2()
                                                    .rounded_full()
                                                    .bg(cx.theme().primary),
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .overflow_hidden()
                                        .child(preview),
                                )
                                .into_any_element(),
                        );
                    }
                    rows
                })
                .flex_1()
                .track_scroll(&self.chat_scroll),
            )
    }

    fn render_transcript(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        let count = self.messages.len();
        let title = self
            .selected
            .and_then(|i| self.chats.get(i))
            .map(|c| c.title.clone())
            .unwrap_or_else(|| "Select a chat".into());
        let has_selection = self.selected.is_some();
        let sending = self.sending;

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
                    .child(title),
            )
            .child(
                uniform_list("messages", count, move |range, _window, cx| {
                    let this = view.read(cx);
                    let mut rows = Vec::with_capacity(range.len());
                    for i in range {
                        if let Some(msg) = this.messages.get(i) {
                            rows.push(render_message(msg, cx));
                        }
                    }
                    rows
                })
                .flex_1()
                .track_scroll(&self.message_scroll),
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

        v_flex()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .child(self.render_sidebar(cx))
                    .child(self.render_transcript(cx)),
            )
            .child(
                div()
                    .px_4()
                    .py_1()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(self.status.clone().unwrap_or_default()),
            )
    }
}

fn render_message(msg: &MessageVm, cx: &App) -> AnyElement {
    v_flex()
        .px_5()
        .py_2()
        .gap_1()
        .child(
            h_flex()
                .gap_2()
                .items_center()
                .child(div().font_weight(FontWeight::BOLD).text_sm().child(msg.sender.clone()))
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(msg.time.clone()),
                ),
        )
        .child(div().text_sm().child(msg.text.clone()))
        .into_any_element()
}

fn build_chat_list(my_id: &str, chats: Vec<Chat>) -> Vec<ChatVm> {
    let my_mri = format!("8:orgid:{my_id}");
    let mut vms: Vec<ChatVm> = chats
        .into_iter()
        .filter(|c| !c.hidden)
        .map(|c| {
            let last = c.last_message.as_ref();
            let other_mri = if c.is_one_on_one {
                c.members
                    .iter()
                    .find(|m| m.mri != my_mri && !m.mri.is_empty())
                    .map(|m| m.mri.clone())
            } else {
                None
            };
            let sort_key = last
                .and_then(|m| m.compose_time.clone())
                .unwrap_or_default();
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
                    if s.chars().count() > 60 {
                        s = s.chars().take(60).collect::<String>() + "…";
                    }
                    s
                })
                .unwrap_or_default();
            ChatVm {
                id: c.id,
                title,
                preview,
                unread: !c.is_read,
                sort_key,
                other_mri,
            }
        })
        .collect();
    vms.sort_by(|a, b| b.sort_key.cmp(&a.sort_key));
    vms
}

fn build_message_list(my_id: &str, msgs: Vec<Message>) -> Vec<MessageVm> {
    let _ = my_id;
    msgs.into_iter()
        .filter(|m| {
            matches!(m.kind.as_deref(), Some("Message"))
                && matches!(m.messagetype.as_deref(), Some("RichText/Html") | Some("Text"))
        })
        .filter_map(|m| {
            let text = html_to_text(m.content.as_deref().unwrap_or(""))
                .trim()
                .to_string();
            if text.is_empty() {
                return None;
            }
            Some(MessageVm {
                sender: m.imdisplayname.clone().unwrap_or_else(|| "Unknown".into()),
                text,
                time: m.composetime.as_deref().map(short_time).unwrap_or_default(),
            })
        })
        .collect()
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
