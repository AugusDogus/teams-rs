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

use rune::{El, Tx, col, icon, row, text};
use rune_kit::MenuItem;
use teams_model::MessageVm;
use teams_model::vm::{ChannelPlace, message_link};

use crate::chrome;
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
        self.ui.layers.reaction_picker = None;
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
        self.ui.layers.reaction_picker = None;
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

/// The message's menu, at the press that opened it: ours on the Kit's
/// tokens (`chrome::menu`), as rune-kit's Menu has no row of reactions
/// (gap G5), taking the keyboard as the kit's does.
pub fn view(s: &Teams, m: &MsgMenu) -> El {
    let t = Look::current();
    let k = &t.kit;
    let found = s.message_in(m.pane, &m.msg_id);
    let msg = found.as_ref();
    let from_me = msg.is_some_and(|x| x.from_me);
    let pane = m.pane;
    let mut panel = chrome::menu(&t).min_w(170.0);

    let mut quick = row().key("msg-menu-reactions").gap(2.0).px(2.0).py(2.0);
    for key in s.m.read().emoji.top() {
        let mine = msg.is_some_and(|x| x.reactions.iter().any(|(k, _, mine)| *k == key && *mine));
        let face = crate::reactions::chips::face(&key, 18.0, &s.m.read().emoji, &s.m.read().media);
        let cell = cell(&t, format!("msg-menu-react-{key}"), &key, face);
        let cell = if mine { cell.fill(k.c.pressed) } else { cell };
        let id = m.msg_id.clone();
        quick = quick.child(cell.on_press(move |s: &mut Teams| {
            s.close_layer(Layer::MsgMenu);
            s.toggle_reaction(pane, &id, &key, !mine);
        }));
    }
    let (id, place) = (m.msg_id.clone(), m.place.clone());
    let picker = cell(&t, "msg-menu-picker".to_owned(), "More reactions", icon(&crate::icons::SMILE_PLUS, 15.0).color(k.c.icon_muted)).on_press(move |s: &mut Teams| {
        s.close_layer(Layer::MsgMenu);
        // Where the menu was, the menu being gone (the GPUI app's `ppos`).
        s.open_reaction_picker_at(pane, PickerFor::Message(id.clone()), &place);
    });
    panel = panel.child(quick.child(picker)).child(chrome::menu_separator(&t));

    if let Some(selection) = m.selection.clone() {
        panel = panel.child(chrome::menu_item(&t, "msg-menu-copy", None, "Copy").on_press_tx(move |s: &mut Teams, tx: &mut Tx| {
            s.close_layer(Layer::MsgMenu);
            s.note_copied_from_message(&selection);
            tx.copy(selection.clone());
        }));
    }
    let id = m.msg_id.clone();
    panel = panel.child(chrome::menu_item(&t, "msg-menu-reply", None, "Reply").on_press_tx(move |s: &mut Teams, tx: &mut Tx| {
        s.close_layer(Layer::MsgMenu);
        // A channel post's thread opens, sliding open.
        let was_open = s.thread_open();
        s.start_reply(pane, &id);
        s.thread_slides_open(was_open, tx);
    }));
    if from_me {
        let id = m.msg_id.clone();
        panel = panel.child(chrome::menu_item(&t, "msg-menu-edit", None, "Edit message").on_press(move |s: &mut Teams| {
            s.close_layer(Layer::MsgMenu);
            s.start_edit(pane, &id);
        }));
        let id = m.msg_id.clone();
        // In the danger ink, as the GPUI app's and a kit danger item's.
        let delete = chrome::menu_row(&t, "msg-menu-delete").label("Delete message").child(text("Delete message").font(k.ty.ui_compact).color(k.c.danger.fg).truncate().grow(1.0).shrink());
        panel = panel.child(delete.on_press_tx(move |s: &mut Teams, tx: &mut Tx| {
            s.close_layer(Layer::MsgMenu);
            s.request_message_delete(pane, &id, tx.mods().shift);
        }));
    }
    let id = m.msg_id.clone();
    panel = panel.child(chrome::menu_item(&t, "msg-menu-forward", None, "Forward").on_press(move |s: &mut Teams| {
        s.close_layer(Layer::MsgMenu);
        s.start_forward(pane, &id);
    }));
    panel = panel.child(chrome::menu_separator(&t));
    if let Some(msg) = msg {
        let copy = s.message_copy_text(msg);
        panel = panel.child(chrome::menu_item(&t, "msg-menu-copy-message", None, "Copy message").on_press_tx(move |s: &mut Teams, tx: &mut Tx| {
            s.close_layer(Layer::MsgMenu);
            s.note_copied_from_message(&copy);
            tx.copy(copy.clone());
        }));
        // A link to the message itself, as the official client's Copy
        // link gives; the link pressed on, if it was one, has its own row
        // (a link anywhere else in the message is no answer to either).
        let url = s.message_link_for(pane, msg);
        panel = panel.child(chrome::menu_item(&t, "msg-menu-copy-link", None, "Copy link").on_press_tx(move |s: &mut Teams, tx: &mut Tx| {
            s.close_layer(Layer::MsgMenu);
            tx.copy(url.clone());
        }));
        if let Some(url) = m.link.clone() {
            panel = panel.child(chrome::menu_item(&t, "msg-menu-copy-link-address", None, "Copy link address").on_press_tx(move |s: &mut Teams, tx: &mut Tx| {
                s.close_layer(Layer::MsgMenu);
                tx.copy(url.clone());
            }));
        }
    }
    super::popover("msg-menu", m.place.clone(), panel, None, Teams::dismiss_top_layer)
}

/// A 28 pt cell of the reactions row, labelled `label`, lit and reached
/// as the menu's rows are: an item of the menu's focus group, so Down
/// from the menu's top walks the faces and then the rows.
fn cell(t: &Look, key: String, label: &str, face: El) -> El {
    col().key(key).role("menuitem").label(label.to_owned()).size(28.0, 28.0).radius(4.0).center().focusable(true).focus_highlight(t.kit.c.hover).child(face)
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
