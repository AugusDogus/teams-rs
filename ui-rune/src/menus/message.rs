//! A message's menu (the GPUI app's `render_msg_menu`), opened by a
//! secondary press on the message: quick reactions and the emoji picker
//! up top, as Discord's, then Copy (when text is selected), Reply, Edit
//! and Delete (ours), Forward, then Copy message and the message's first
//! link to open or copy. And a link's menu (`link_menu.rs`): Open link and
//! Copy link, for a secondary press on a link in a message's text.
//!
//! Reply, Edit, Delete, the reactions and the picker are the composer's and
//! the reactions' work (`crate::seams`); Forward opens the palette on the
//! chats to forward to.

use rune::{Align, Cursor, El, Side, TextStyle, Tx, col, icon, row, text};
use teams_model::MessageVm;
use teams_model::reactions::reaction_fallback;

use crate::layers::{Layer, PickerFor};
use crate::look::Look;
use crate::menu::{self, Place};
use crate::state::{Pane, Teams};

/// A quick reaction's face.
const FACE: TextStyle = TextStyle::new(18.0, 400.0).lh(22.0);

/// The menu while open: on whose message, where it sits (where the press
/// landed, or under the hover bar's "…"), and what was selected then (its
/// copy, as the transcript copies it).
#[derive(Clone, Debug, PartialEq)]
pub struct MsgMenu {
    pub pane: Pane,
    pub msg_id: String,
    pub place: Place,
    pub selection: Option<String>,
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
        self.ui.layers.reaction_picker = None;
        self.ui.layers.msg_menu = Some(MsgMenu { pane, msg_id: msg_id.to_owned(), place: Place::At(at.0, at.1), selection });
    }

    /// Message `msg_id`'s menu under the element keyed `anchor` (the hover
    /// bar's "…", which the GPUI app opens just below the bar so the menu
    /// doesn't cover it).
    pub fn open_msg_menu_under(&mut self, pane: Pane, msg_id: &str, anchor: String) {
        self.ui.layers.reaction_picker = None;
        let place = Place::By { key: anchor, side: Side::Bottom, align: Align::Start, gap: 4.0 };
        self.ui.layers.msg_menu = Some(MsgMenu { pane, msg_id: msg_id.to_owned(), place, selection: None });
    }

    /// A secondary press on a link at `at`: its menu (a mention isn't a
    /// link).
    pub fn open_link_menu(&mut self, url: &str, at: (f32, f32)) {
        if url.starts_with("mention:") {
            return;
        }
        self.ui.layers.link_menu = Some(LinkMenu { url: url.to_owned(), at });
    }

    /// The message `id` in `pane`'s conversation.
    pub fn message_in(&self, pane: Pane, id: &str) -> Option<&MessageVm> {
        self.m.panes[pane.ix()].conv.as_ref()?.messages().iter().find(|m| m.id == id)
    }

    /// What "Copy message" copies: the message whole, headed by its name
    /// and time, as a selection over it would copy it.
    pub fn message_copy_text(&self, m: &MessageVm) -> String {
        let me = if self.m.me.name.is_empty() { m.sender.as_str() } else { self.m.me.name.as_str() };
        teams_model::copy::message_copy_text(m, me, &self.m.sidebar.names)
    }
}

/// The message's menu, at the press that opened it.
pub fn view(s: &Teams, m: &MsgMenu) -> El {
    let t = Look::current();
    let msg = s.message_in(m.pane, &m.msg_id);
    let from_me = msg.is_some_and(|x| x.from_me);
    let pane = m.pane;
    let mut panel = menu::panel(&t).min_w(170.0);

    let mut quick = row().key("msg-menu-reactions").gap(2.0).px(4.0).py(2.0);
    for key in s.quick_reactions() {
        let mine = msg.is_some_and(|x| x.reactions.iter().any(|(k, _, mine)| *k == key && *mine));
        let cell = cell(&t, format!("msg-menu-react-{key}"), text(reaction_fallback(&key)).font(FACE));
        let cell = if mine { cell.fill(t.overlay) } else { cell };
        let id = m.msg_id.clone();
        quick = quick.child(cell.on_press(move |s: &mut Teams| {
            s.close_layer(Layer::MsgMenu);
            s.toggle_reaction(pane, &id, &key, !mine);
        }));
    }
    let id = m.msg_id.clone();
    let picker = cell(&t, "msg-menu-picker".to_owned(), icon(&crate::icons::SMILE_PLUS, 15.0).color(t.secondary)).on_press(move |s: &mut Teams| {
        s.close_layer(Layer::MsgMenu);
        // Anchored to the message's row, the menu being gone.
        s.open_reaction_picker(pane, PickerFor::Message(id.clone()), format!("m-{id}"));
    });
    panel = panel.child(quick.child(picker)).child(menu::separator(&t));

    if let Some(selection) = m.selection.clone() {
        panel = panel.child(menu::row_of(&t, "msg-menu-copy", "Copy").on_press_tx(move |s: &mut Teams, tx: &mut Tx| {
            s.close_layer(Layer::MsgMenu);
            tx.copy(selection.clone());
        }));
    }
    let id = m.msg_id.clone();
    panel = panel.child(menu::row_of(&t, "msg-menu-reply", "Reply").on_press(move |s: &mut Teams| {
        s.close_layer(Layer::MsgMenu);
        s.begin_reply(pane, &id);
    }));
    if from_me {
        let id = m.msg_id.clone();
        panel = panel.child(menu::row_of(&t, "msg-menu-edit", "Edit message").on_press(move |s: &mut Teams| {
            s.close_layer(Layer::MsgMenu);
            s.begin_edit(pane, &id);
        }));
        let id = m.msg_id.clone();
        panel = panel.child(menu::danger_row(&t, "msg-menu-delete", None, "Delete message").on_press(move |s: &mut Teams| {
            s.close_layer(Layer::MsgMenu);
            s.ask_delete(pane, &id);
        }));
    }
    let id = m.msg_id.clone();
    panel = panel.child(menu::row_of(&t, "msg-menu-forward", "Forward").on_press(move |s: &mut Teams| {
        s.close_layer(Layer::MsgMenu);
        s.start_forward(pane, &id);
    }));
    panel = panel.child(menu::separator(&t));
    if let Some(msg) = msg {
        let copy = s.message_copy_text(msg);
        panel = panel.child(menu::row_of(&t, "msg-menu-copy-message", "Copy message").on_press_tx(move |s: &mut Teams, tx: &mut Tx| {
            s.close_layer(Layer::MsgMenu);
            tx.copy(copy.clone());
        }));
        // Its first link, to open (a channel's here, else in the browser,
        // as a press on it does) or copy.
        if let Some(url) = teams_core::util::hrefs(&msg.html).into_iter().next() {
            let open = url.clone();
            panel = panel
                .child(menu::row_of(&t, "msg-menu-open-link", "Open link").on_press_tx(move |s: &mut Teams, tx: &mut Tx| {
                    s.close_layer(Layer::MsgMenu);
                    s.open_link(&open, tx);
                }))
                .child(menu::row_of(&t, "msg-menu-copy-link", "Copy link").on_press_tx(move |s: &mut Teams, tx: &mut Tx| {
                    s.close_layer(Layer::MsgMenu);
                    tx.copy(url.clone());
                }));
        }
    }
    menu::popover("msg-menu", m.place.clone(), panel, None)
}

/// A 30 pt cell of the reactions row.
fn cell(t: &Look, key: String, face: El) -> El {
    col().key(key).size(30.0, 30.0).radius(6.0).center().hover(t.overlay).cursor(Cursor::Pointer).child(face)
}

/// A link's menu, at the press that opened it.
pub fn link_view(m: &LinkMenu) -> El {
    let t = Look::current();
    let open = m.url.clone();
    let copy = m.url.clone();
    let panel = menu::panel(&t)
        .min_w(150.0)
        .child(menu::icon_row(&t, "link-menu-open", &crate::icons::GLOBE, "Open link").on_press_tx(move |s: &mut Teams, tx: &mut Tx| {
            s.close_layer(Layer::LinkMenu);
            s.open_link(&open, tx);
        }))
        .child(menu::icon_row(&t, "link-menu-copy", &crate::icons::COPY, "Copy link").on_press_tx(move |s: &mut Teams, tx: &mut Tx| {
            s.close_layer(Layer::LinkMenu);
            tx.copy(copy.clone());
        }));
    menu::popover("link-menu", Place::At(m.at.0, m.at.1), panel, None)
}
