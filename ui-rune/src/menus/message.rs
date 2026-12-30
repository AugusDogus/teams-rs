//! A message's menu (the GPUI app's `render_msg_menu`), opened by a
//! secondary press on the message's bubble, its links' text included:
//! quick reactions and the emoji picker up top, as Discord's, then Copy
//! (when text is selected), Reply, Edit and Delete (ours), Forward, then
//! Copy message, Copy link (a link to the message itself, as the official
//! client's) and, where the press was on a link, Copy link address. And a
//! link's menu (the GPUI app's `link_menu.rs`): Open link
//! and Copy link, for a link in text with no menu of its own (the event
//! dialog's, M10).
//!
//! Reply, Edit and Delete are the composer's (`composer/send.rs`), the
//! quick reactions, their faces and the picker the reactions'
//! (`crate::reactions`); Forward opens the palette on the chats to forward
//! to.

use rune::{El, Tx, row};
use rune_kit::{IconButton, IconButtonVariant, MenuItem};
use teams_model::MessageVm;
use teams_model::vm::{ChannelPlace, message_link};

use crate::layers::{Layer, PickerFor};
use crate::look::Look;
use crate::menus::Place;
use crate::state::{Pane, Teams};

/// The menu while open: on whose message, where it sits (where the press
/// landed, or under the hover bar's "…"), what was selected then (its
/// copy, as the transcript copies it), and the link pressed on, if the
/// press was on one (the GPUI app's `menu_link`).
#[derive(Clone, Debug, PartialEq)]
pub struct MsgMenu {
    pub pane: Pane,
    pub msg_id: String,
    pub place: Place,
    pub selection: Option<String>,
    pub link: Option<String>,
}

/// A link's menu while open.
#[derive(Clone, Debug, PartialEq)]
pub struct LinkMenu {
    pub url: String,
    pub at: (f32, f32),
}

impl Teams {
    /// A secondary press on message `msg_id` in `pane` at `at`, with
    /// `selection` the selected text's copy then: its menu (the GPUI app's
    /// `open_msg_menu`, which puts the emoji picker away).
    pub fn open_msg_menu(&mut self, pane: Pane, msg_id: &str, at: (f32, f32), selection: Option<String>) {
        self.open_msg_menu_on(pane, msg_id, at, selection, None);
    }

    /// [`Teams::open_msg_menu`] from a press on `link` in the message's
    /// text, which its Copy link copies (a mention isn't a link).
    pub fn open_msg_menu_on(&mut self, pane: Pane, msg_id: &str, at: (f32, f32), selection: Option<String>, link: Option<&str>) {
        if self.ui.layers.reaction_picker.is_some() {
            self.close_layer(Layer::ReactionPicker);
        }
        let link = link.filter(|url| !url.starts_with("mention:")).map(str::to_owned);
        self.ui.layers.msg_menu = Some(MsgMenu { pane, msg_id: msg_id.to_owned(), place: Place::At(at.0, at.1), selection, link });
    }

    /// A secondary press at `p` on message `msg_id` of `pane`, on its link
    /// `link` if it landed on one: the message's menu, with the copy of
    /// what is selected then.
    pub fn press_msg_menu(&mut self, pane: Pane, msg_id: &str, p: rune::PointerPress, link: Option<&str>, tx: &mut Tx) {
        let selection = tx.text_selection().map(|sel| self.selection_text(pane, sel)).filter(|text| !text.trim().is_empty());
        self.open_msg_menu_on(pane, msg_id, (p.x, p.y), selection, link);
        tx.instant();
    }

    /// Message `msg_id`'s menu under the element keyed `anchor` (the hover
    /// bar's "…", which the GPUI app opens just below the bar so the menu
    /// doesn't cover it).
    pub fn open_msg_menu_under(&mut self, pane: Pane, msg_id: &str, anchor: String) {
        if self.ui.layers.reaction_picker.is_some() {
            self.close_layer(Layer::ReactionPicker);
        }
        let place = Place::By { key: anchor, placement: rune_kit::Placement::BottomStart, gap: 4.0 };
        self.ui.layers.msg_menu = Some(MsgMenu { pane, msg_id: msg_id.to_owned(), place, selection: None, link: None });
    }

    /// A secondary press on a link at `at`, in text with no menu of its
    /// own: the link's menu (a mention isn't a link).
    pub fn open_link_menu(&mut self, url: &str, at: (f32, f32)) {
        if url.starts_with("mention:") {
            return;
        }
        self.ui.layers.link_menu = Some(LinkMenu { url: url.to_owned(), at });
    }

    /// The message `id` in `pane`'s conversation.
    pub fn message_in(&self, pane: Pane, id: &str) -> Option<MessageVm> {
        self.m.read().panes[pane.ix()].conv.as_ref()?.messages().iter().find(|m| m.id == id).cloned()
    }

    /// The link to `m` in `pane`'s conversation, as the GPUI app's
    /// `message_link_for`: a chat's, or a channel's with its team and
    /// channel and the post it is in (a thread pane's conversation is
    /// `<channel>;messageid=<post>`).
    pub fn message_link_for(&self, pane: Pane, m: &MessageVm) -> String {
        let model = self.m.read();
        let open = model.open_id(pane).unwrap_or_default();
        let (conversation, post) = match open.split_once(";messageid=") {
            Some((channel, post)) => (channel, Some(post)),
            None => (open, None),
        };
        let place = model.sidebar.teams.iter().find_map(|team| team.channels.iter().find(|c| c.id == conversation).map(|channel| (team, channel)));
        match place {
            Some((team, channel)) if channel.group_id.is_some() => {
                let parent = post.or(m.thread_root.as_deref()).unwrap_or(&m.id);
                let place = ChannelPlace {
                    tenant_id: &model.tenant,
                    group_id: channel.group_id.as_deref().unwrap_or_default(),
                    team_name: &team.name,
                    channel_name: &channel.title,
                    parent_id: parent,
                };
                message_link(conversation, &m.id, Some(&place))
            }
            _ => message_link(conversation, &m.id, None),
        }
    }

    /// What "Copy message" copies: the message whole, headed by its name
    /// and time, as a selection over it would copy it; every name in it
    /// scrambled in streamer mode, as on the screen.
    pub fn message_copy_text(&self, m: &MessageVm) -> String {
        let streamer = self.m.read().prefs.streamer_mode;
        if streamer {
            let known = self.known_names(self.ui.layers.msg_menu.as_ref().map_or(crate::state::Pane::Main, |menu| menu.pane));
            let m = crate::streamer::redacted_message(m, &known);
            let model = self.m.read();
            let names = model.sidebar.names.iter().map(|(id, n)| (id.clone(), teams_model::streamer::scramble(n))).collect();
            let me = if model.me.name.is_empty() { m.sender.clone() } else { teams_model::streamer::scramble(&model.me.name) };
            return teams_model::copy::message_copy_text(&m, &me, &names);
        }
        let model = self.m.read();
        let me = if model.me.name.is_empty() { m.sender.as_str() } else { model.me.name.as_str() };
        teams_model::copy::message_copy_text(m, me, &model.sidebar.names)
    }
}

/// Rune-kit menu with the reaction strip as its first custom row.
pub fn view(s: &Teams, m: &MsgMenu) -> El {
    let t = Look::current();
    let found = s.message_in(m.pane, &m.msg_id);
    let msg = found.as_ref();
    let from_me = msg.is_some_and(|x| x.from_me);
    let pane = m.pane;
    let mut quick = row().key("msg-menu-reactions").gap(2.0).px(2.0).py(2.0);
    for key in s.quick_reactions() {
        let mine = msg.is_some_and(|x| x.reactions.iter().any(|(k, _, mine)| *k == key && *mine));
        let face = crate::reactions::chips::face_or_glyph(&key, 18.0, &s.m.read().emoji, &s.m.read().media, t.text);
        let cell = cell(&t, format!("msg-menu-react-{key}"), crate::reactions::emoji_name(&key), IconButton::from_el(face).pressed(mine));
        let id = m.msg_id.clone();
        quick = quick.child(cell.on_press(move |s: &mut Teams| {
            s.close_layer(Layer::MsgMenu);
            s.toggle_reaction(pane, &id, &key, !mine);
        }));
    }
    let (id, place) = (m.msg_id.clone(), m.place.clone());
    let picker = cell(&t, "msg-menu-picker".to_owned(), "More reactions", IconButton::new(&crate::icons::SMILE_PLUS)).on_press(move |s: &mut Teams| {
        s.close_layer(Layer::MsgMenu);
        // Where the menu was, the menu being gone (the GPUI app's `ppos`).
        s.open_reaction_picker_at(pane, PickerFor::Message(id.clone()), &place);
    });
    super::kit_menu("msg", m.place.clone(), Teams::dismiss_top_layer, |menu| {
        let mut panel = menu.min_width(170.0).custom(quick.child(picker)).separator();

        if let Some(selection) = m.selection.clone() {
            panel = panel.item(MenuItem::new("Copy").key("msg-menu-copy").on_select_tx(move |s: &mut Teams, tx: &mut Tx| {
                s.close_layer(Layer::MsgMenu);
                s.note_copied_from_message(&selection);
                tx.copy(selection.clone());
            }));
        }
        if !s.notification_only(pane) {
            let id = m.msg_id.clone();
            panel = panel.item(MenuItem::new("Reply").key("msg-menu-reply").on_select_tx(move |s: &mut Teams, tx: &mut Tx| {
                s.close_layer(Layer::MsgMenu);
                // A channel post's thread opens, sliding open.
                let was_open = s.thread_open();
                s.start_reply(pane, &id);
                s.thread_slides_open(was_open, tx);
            }));
        }
        if from_me {
            let id = m.msg_id.clone();
            panel = panel.item(MenuItem::new("Edit message").key("msg-menu-edit").on_select(move |s: &mut Teams| {
                s.close_layer(Layer::MsgMenu);
                s.start_edit(pane, &id);
            }));
            let id = m.msg_id.clone();
            let delete = MenuItem::new("Delete message").key("msg-menu-delete").danger(true);
            panel = panel.item(delete.on_select_tx(move |s: &mut Teams, tx: &mut Tx| {
                s.close_layer(Layer::MsgMenu);
                s.request_message_delete(pane, &id, tx.mods().shift);
            }));
        }
        let id = m.msg_id.clone();
        panel = panel.item(MenuItem::new("Forward").key("msg-menu-forward").on_select(move |s: &mut Teams| {
            s.close_layer(Layer::MsgMenu);
            s.start_forward(pane, &id);
        }));
        if !cfg!(target_arch = "wasm32") {
            let (id, place) = (m.msg_id.clone(), m.place.clone());
            panel = panel.item(MenuItem::new("Preview local emoji").key("msg-menu-preview").on_select_tx(move |s: &mut Teams, tx: &mut Tx| {
                s.close_layer(Layer::MsgMenu);
                s.open_reaction_picker_at(pane, PickerFor::Message(id.clone()), &place);
                s.switch_emoji_tab(true, tx);
            }));
        }
        panel = panel.separator();
        if let Some(msg) = msg {
            let copy = s.message_copy_text(msg);
            panel = panel.item(MenuItem::new("Copy message").key("msg-menu-copy-message").on_select_tx(move |s: &mut Teams, tx: &mut Tx| {
                s.close_layer(Layer::MsgMenu);
                s.note_copied_from_message(&copy);
                tx.copy(copy.clone());
            }));
            // A link to the message itself, as the official client's Copy
            // link gives; the link pressed on, if it was one, has its own row
            // (a link anywhere else in the message is no answer to either).
            let url = s.message_link_for(pane, msg);
            panel = panel.item(MenuItem::new("Copy link").key("msg-menu-copy-link").on_select_tx(move |s: &mut Teams, tx: &mut Tx| {
                s.close_layer(Layer::MsgMenu);
                tx.copy(url.clone());
            }));
            if let Some(url) = m.link.clone() {
                panel = panel.item(MenuItem::new("Copy link address").key("msg-menu-copy-link-address").on_select_tx(move |s: &mut Teams, tx: &mut Tx| {
                    s.close_layer(Layer::MsgMenu);
                    tx.copy(url.clone());
                }));
            }
        }
        panel
    })
}

/// A 28 pt cell of the reactions row, labelled `label`, lit and reached
/// as the menu's rows are: an item of the menu's focus group, so Down
/// from the menu's top walks the faces and then the rows.
fn cell(t: &Look, key: String, label: &str, button: IconButton) -> El {
    button.variant(IconButtonVariant::Ghost).side(28.0).label(label).build(&t.kit)
        .key(key).role("menuitem").focus_highlight(t.kit.c.hover)
}

/// A link's menu, at the press that opened it: rune_kit's Menu
/// (`menus::kit_menu`), keyed `link` (its surface `link-menu`).
pub fn link_view(m: &LinkMenu) -> El {
    let t = Look::current();
    let open = m.url.clone();
    let copy = m.url.clone();
    // To the browser, whatever the link is, as the GPUI app's menu hands
    // it over (`cx.open_url`).
    let open = MenuItem::new("Open link").icon(&crate::icons::GLOBE).on_select_tx(move |s: &mut Teams, tx: &mut Tx| {
        s.close_layer(Layer::LinkMenu);
        if let Err(e) = tx.open_url(&open) {
            log::info!("a link from its menu wasn't opened: {e}");
        }
    });
    let copy = MenuItem::new("Copy link").icon(t.kit.glyph.copy).on_select_tx(move |s: &mut Teams, tx: &mut Tx| {
        s.close_layer(Layer::LinkMenu);
        tx.copy(copy.clone());
    });
    super::kit_menu("link", Place::At(m.at.0, m.at.1), Teams::dismiss_top_layer, |menu| menu.min_width(150.0).item(open).item(copy))
}
