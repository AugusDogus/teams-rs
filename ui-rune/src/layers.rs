//! The floating layers over the window, as the GPUI app's layer stack
//! (`src/ui/app/overlay.rs`): each layer's state while it is open, the
//! open one nearest the user by teams-model's one order
//! ([`Layer::STACK`]), closing one, and drawing the open ones in that order
//! (the topmost last, so it paints over the rest and its modal is the
//! active one).
//!
//! Every layer the GPUI app has is declared, by the milestone that draws
//! it. One not drawn yet holds [`NotYet`], of which there is no value, so
//! its slot stays empty; its milestone puts its own state's type in the
//! field, its view in [`draw`] and anything that goes with it in
//! [`Teams::close_layer`]. Escape's order over these and the contexts that
//! aren't layers is in `escape.rs`.
//!
//! A layer that is per pane in the GPUI app (a message's menu, the reaction
//! picker, the members list: `chat!().msg_menu`) has one slot here, its
//! pane in its state: only one is ever open.

use rune::El;

pub use teams_model::overlay::Layer;

use crate::gifs::GifPicker;
use crate::media::lightbox::{ImageMenu, Lightbox};
use crate::state::{Pane, Teams};

/// The state of a layer this build doesn't draw yet: there is no value of
/// it, so a slot holding it is always empty.
#[derive(Debug)]
pub enum NotYet {}

/// Each layer's state while it is open (`None`: closed), as the GPUI app's
/// fields that `layer_open` reads.
#[derive(Debug, Default)]
pub struct Layers {
    // M7: menus, people, dialogs.
    /// A message's menu (`msg_menu`).
    pub msg_menu: Option<crate::menus::MsgMenu>,
    pub(crate) delete_confirm: Option<crate::delete_confirm::DeleteConfirm>,
    /// A conversation's menu in the sidebar (`sidebar_menu`).
    pub sidebar_menu: Option<crate::menus::SidebarMenu>,
    /// A link's menu (`link_menu`).
    pub link_menu: Option<crate::menus::LinkMenu>,
    /// My presence's menu from the footer (`presence_menu`).
    pub presence_menu: Option<crate::menus::PresenceMenu>,
    /// How long a presence lasts (`duration_dialog`).
    pub duration_dialog: Option<crate::menus::DurationDraft>,
    /// An open group's members (`members_menu`).
    pub members_menu: Option<crate::menus::MembersMenu>,
    /// A person's card (`profile_card`).
    pub profile_card: Option<crate::profile::ProfileCard>,
    /// A person's place in the organization (`org_modal`).
    pub org_modal: Option<crate::profile::OrgModal>,
    /// Renaming a group (`rename_dialog`).
    pub rename_dialog: Option<crate::menus::RenameDialog>,
    /// Adding someone to a group (`add_member_dialog`).
    pub add_member_dialog: Option<crate::menus::AddMemberDialog>,
    /// A new sidebar section (`new_section_dialog`).
    pub new_section_dialog: Option<crate::menus::NewSectionDialog>,

    // M8: pictures and reactions.
    /// A message's picture over the window (`lightbox`).
    pub lightbox: Option<Lightbox>,
    /// A picture's menu, in the lightbox or on a message (`image_menu`).
    pub image_menu: Option<ImageMenu>,
    /// The emoji grid (`reaction_picker`): a reaction to a message, or an
    /// emoji for the composer.
    pub reaction_picker: Option<ReactionPicker>,
    /// GIF search for the composer (`gif_picker`).
    pub gif_picker: Option<GifPicker>,

    // M9: files. Both open from a shared file's card in a message
    // (`viewers`).
    /// A text file's viewer (`text_viewer`).
    pub text_viewer: Option<crate::viewers::TextViewer>,
    /// A spreadsheet's viewer (`sheet_viewer`).
    pub sheet_viewer: Option<crate::viewers::SheetViewer>,

    // M10: the calendar and reminders.
    /// Which calendars show (`calendars_menu`).
    pub calendars_menu: Option<crate::calendar::CalendarsMenu>,
    /// An event's flyout on the grid (`event_flyout`): never open, since
    /// the GPUI app's one sheet took its place (`event_modal`).
    pub event_flyout: Option<NotYet>,
    /// An event in full (`event_modal`).
    pub event_modal: Option<crate::calendar::EventModal>,
    /// An event's menu (`event_menu`).
    pub event_menu: Option<crate::calendar::EventMenu>,
    /// A new event's form (`new_event`), its open picker in its draft.
    pub new_event_form: Option<crate::new_event::NewEventForm>,
    /// The people suggested for the form's attendee field
    /// (`attendee_results`); the form's picker
    /// (`new_event_form.draft.picker`) is this layer too.
    pub event_picker: Option<crate::new_event::Suggestions>,
    /// A reminder's snooze menu (`snooze_menu`).
    pub snooze_menu: Option<crate::reminders::SnoozeMenu>,

    // M11: settings.
    /// Version the user opened for review, never silently replaced by another.
    pub(crate) update_review: Option<String>,
    /// Adding a theme (`add_theme_open`).
    pub add_theme_dialog: Option<crate::settings::AddThemeDialog>,

    // M12: calls.
    /// The camera's background setup (`matting_setup`).
    pub matting_setup: Option<crate::call::backgrounds::MattingSetup>,

    // M14: recordings and video.
    /// A video playing (`video_player`): over the window, or inline in
    /// the transcript (or the Recordings view), where it isn't a layer and
    /// Escape reaches it after the layers.
    pub video_player: Option<VideoPlayer>,
    /// A recording's recap (`recap`).
    pub recap: Option<crate::recap::Recap>,
}

/// The emoji grid while open: the GPUI app's `reaction_picker`, whose
/// message id is `COMPOSER_PICKER` when it is the composer's emoji button.
/// Its search is `WinUi.reacts.picker` (`reactions::picker`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReactionPicker {
    pub pane: Pane,
    pub target: PickerFor,
    /// The key of the element it was opened from, which it is anchored to
    /// (`El::anchored`).
    pub anchor: String,
}

/// What a picked emoji goes to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PickerFor {
    /// A reaction to the message with this id.
    Message(String),
    /// The composer, at its caret.
    Composer,
}

pub use crate::video::VideoPlayer;

impl Layers {
    /// Whether `layer` is open (the GPUI app's `layer_open`).
    pub fn is_open(&self, layer: Layer) -> bool {
        match layer {
            Layer::MsgMenu => self.msg_menu.is_some(),
            Layer::DeleteConfirm => self.delete_confirm.is_some(),
            Layer::UpdateReview => self.update_review.is_some(),
            Layer::SidebarMenu => self.sidebar_menu.is_some(),
            Layer::LinkMenu => self.link_menu.is_some(),
            Layer::PresenceMenu => self.presence_menu.is_some(),
            Layer::DurationDialog => self.duration_dialog.is_some(),
            Layer::MembersMenu => self.members_menu.is_some(),
            Layer::ProfileCard => self.profile_card.is_some(),
            Layer::OrgModal => self.org_modal.is_some(),
            Layer::RenameDialog => self.rename_dialog.is_some(),
            Layer::AddMemberDialog => self.add_member_dialog.is_some(),
            Layer::NewSectionDialog => self.new_section_dialog.is_some(),
            Layer::Lightbox => self.lightbox.is_some(),
            Layer::ImageMenu => self.image_menu.is_some(),
            Layer::ReactionPicker => self.reaction_picker.is_some(),
            Layer::GifPicker => self.gif_picker.is_some(),
            Layer::TextViewer => self.text_viewer.is_some(),
            Layer::SheetViewer => self.sheet_viewer.is_some(),
            Layer::CalendarsMenu => self.calendars_menu.is_some(),
            Layer::EventFlyout => self.event_flyout.is_some(),
            Layer::EventModal => self.event_modal.is_some(),
            Layer::EventMenu => self.event_menu.is_some(),
            Layer::NewEventForm => self.new_event_form.is_some(),
            Layer::EventPicker => self.event_picker.is_some() || self.new_event_form.as_ref().is_some_and(|f| f.draft.picker.is_some()),
            Layer::SnoozeMenu => self.snooze_menu.is_some(),
            Layer::AddThemeDialog => self.add_theme_dialog.is_some(),
            Layer::MattingSetup => self.matting_setup.is_some(),
            Layer::VideoPlayer => self.video_player.as_ref().is_some_and(|v| !v.inline()),
            Layer::Recap => self.recap.is_some(),
        }
    }

    /// The open layer nearest the user, if any.
    pub fn top(&self) -> Option<Layer> {
        Layer::top(|l| self.is_open(l))
    }

    /// Whether an open layer is drawn as a rune modal (`El::modal`), which
    /// holds the keyboard and makes the window under it inert.
    pub fn modal_open(&self) -> bool {
        Layer::STACK.into_iter().any(|l| self.is_open(l) && is_modal(l) && !(l == Layer::RenameDialog && self.rename_dialog.as_ref().is_some_and(|d| d.inline)))
    }

    /// Empty `layer`'s slot. What goes with it outside the slot goes in
    /// [`Teams::close_layer`], which every dismissal ends in.
    fn close(&mut self, layer: Layer) {
        match layer {
            Layer::MsgMenu => self.msg_menu = None,
            Layer::DeleteConfirm => self.delete_confirm = None,
            Layer::UpdateReview => self.update_review = None,
            Layer::SidebarMenu => self.sidebar_menu = None,
            Layer::LinkMenu => self.link_menu = None,
            Layer::PresenceMenu => self.presence_menu = None,
            Layer::DurationDialog => self.duration_dialog = None,
            Layer::MembersMenu => self.members_menu = None,
            Layer::ProfileCard => self.profile_card = None,
            Layer::OrgModal => self.org_modal = None,
            Layer::RenameDialog => self.rename_dialog = None,
            Layer::AddMemberDialog => self.add_member_dialog = None,
            Layer::NewSectionDialog => self.new_section_dialog = None,
            Layer::Lightbox => self.lightbox = None,
            Layer::ImageMenu => self.image_menu = None,
            Layer::ReactionPicker => self.reaction_picker = None,
            Layer::GifPicker => self.gif_picker = None,
            Layer::TextViewer => self.text_viewer = None,
            Layer::SheetViewer => self.sheet_viewer = None,
            Layer::CalendarsMenu => self.calendars_menu = None,
            Layer::EventFlyout => self.event_flyout = None,
            Layer::EventModal => self.event_modal = None,
            Layer::EventMenu => self.event_menu = None,
            Layer::NewEventForm => self.new_event_form = None,
            Layer::EventPicker => {
                self.event_picker = None;
                if let Some(f) = self.new_event_form.as_mut() {
                    f.draft.picker = None;
                }
            }
            Layer::SnoozeMenu => self.snooze_menu = None,
            Layer::AddThemeDialog => self.add_theme_dialog = None,
            Layer::MattingSetup => self.matting_setup = None,
            Layer::VideoPlayer => self.video_player = None,
            Layer::Recap => self.recap = None,
        }
    }
}

/// Whether `layer` is drawn as a rune modal: a menu over its backdrop
/// (`menus::popover`, `menus::kit_menu`), a dialog (`chrome::Dialog`), the
/// lightbox, the event's flyout, the recap. A person's card
/// (`chrome::raised_in`) and the emoji and GIF pickers
/// (`reactions::popup::picker_backdrop`) aren't: the window under them
/// keeps its keyboard and its caret.
fn is_modal(layer: Layer) -> bool {
    match layer {
        Layer::ProfileCard | Layer::ReactionPicker | Layer::GifPicker => false,
        Layer::MsgMenu
        | Layer::DeleteConfirm
        | Layer::UpdateReview
        | Layer::SidebarMenu
        | Layer::LinkMenu
        | Layer::PresenceMenu
        | Layer::DurationDialog
        | Layer::MembersMenu
        | Layer::OrgModal
        | Layer::RenameDialog
        | Layer::AddMemberDialog
        | Layer::NewSectionDialog
        | Layer::Lightbox
        | Layer::ImageMenu
        | Layer::TextViewer
        | Layer::SheetViewer
        | Layer::CalendarsMenu
        | Layer::EventFlyout
        | Layer::EventModal
        | Layer::EventMenu
        | Layer::NewEventForm
        // Open only over the new event's form, a dialog.
        | Layer::EventPicker
        | Layer::SnoozeMenu
        | Layer::AddThemeDialog
        | Layer::MattingSetup
        // Over the window only (`is_open`); inline it isn't a layer.
        | Layer::VideoPlayer
        | Layer::Recap => true,
    }
}

impl Teams {
    /// Close `layer` and whatever lives only while it is open (the GPUI
    /// app's `close_layer`). Every dismissal path ends here: Escape, a
    /// press on a backdrop, a layer's own Close.
    pub fn close_layer(&mut self, layer: Layer) {
        if layer == Layer::NewEventForm && self.ui.layers.new_event_form.as_ref().is_some_and(|f| f.sending) {
            return;
        }
        #[cfg(target_arch = "wasm32")]
        if layer == Layer::VideoPlayer && self.return_to_recording() {
            return;
        }
        self.ui.layers.close(layer);
        match layer {
            Layer::Lightbox => self.lightbox_closed(),
            // A dialog's field, or the status message's, lets the
            // keyboard go with it.
            Layer::PresenceMenu => self.ui.menus.status_note.focused = false,
            Layer::RenameDialog => self.ui.menus.rename.focused = false,
            Layer::NewSectionDialog => self.ui.menus.section.focused = false,
            // The hover bar they were opened from may go now.
            Layer::ReactionPicker => self.reaction_picker_closed(),
            Layer::MsgMenu => {
                for pane in Pane::ALL {
                    self.drop_hover_if_gone(pane);
                }
            }
            Layer::GifPicker => self.gif_picker_closed(),
            // The view was over the window: the keyboard goes back.
            Layer::OrgModal => self.return_keyboard(),
            Layer::ProfileCard => self.ui.menus.profile_hover.forget(),
            Layer::NewEventForm => self.new_event_closed(),
            Layer::AddThemeDialog => self.ui.settings.theme_search.focused = false,
            Layer::Recap => self.ui.recaps.search.focused = false,
            _ => {}
        }
    }

    /// Whether a rune modal is open over this window: a modal layer, or
    /// the palette, a text field's menu or the new custom emoji's dialog,
    /// which aren't layers. rune draws no caret in a field behind one
    /// (`runtime/paint/build.rs`: `can_focus`, `runtime/input/focus.rs`).
    pub fn modal_open(&self) -> bool {
        self.ui.layers.modal_open() || self.search_open() || self.ui.menus.field_menu.is_some() || self.ui.reacts.new_emoji.is_some()
    }

    /// Close the topmost layer, if one is open: what a layer drawn as a
    /// rune modal hands its dismissal to (rune gives Escape to the active
    /// modal before the window's keys), so a layer over it (a picture's
    /// menu over the lightbox) closes before it, as in the GPUI app.
    pub fn dismiss_top_layer(&mut self) {
        if let Some(layer) = self.ui.layers.top() {
            self.close_layer(layer);
        }
    }
}

/// The open layers over a window `size` points large, bottom first, to go
/// after everything else at the window's root.
pub fn view(s: &Teams, size: [f32; 2], mut camera_overlays: Vec<El>, cx: &rune::Cx<Teams>) -> Vec<El> {
    let layers = Layer::STACK.into_iter().rev().filter(|&l| s.ui.layers.is_open(l)).filter_map(|l| {
        if l == Layer::MattingSetup {
            return s.ui.layers.matting_setup.as_ref().map(|setup| crate::call::backgrounds::view(setup, std::mem::take(&mut camera_overlays)));
        }
        draw(s, l, size, cx)
    });
    // Not a layer in the GPUI app either: over them all while open.
    layers.chain(crate::reactions::new_emoji::view(s)).collect()
}

/// `layer`'s view, while open; a layer not drawn yet has none. Each is
/// one El over the whole window (a popover's backdrop, a dialog's scrim,
/// `chrome::Dialog::build`), mounted at the window's root after
/// everything else: kit overlays a layer builds (a Select's list) go in as
/// that El's last children, so they draw over it unclipped.
fn draw(s: &Teams, layer: Layer, size: [f32; 2], cx: &rune::Cx<Teams>) -> Option<El> {
    match layer {
        // M7.
        Layer::MsgMenu => s.ui.layers.msg_menu.as_ref().map(|m| crate::menus::message::view(s, m)),
        Layer::DeleteConfirm => crate::delete_confirm::view(s),
        #[cfg(all(feature = "desktop-launch", not(feature = "canary")))]
        Layer::UpdateReview => crate::updates::review(s),
        #[cfg(not(all(feature = "desktop-launch", not(feature = "canary"))))]
        Layer::UpdateReview => None,
        Layer::SidebarMenu => s.ui.layers.sidebar_menu.as_ref().map(|m| crate::menus::sidebar::view(s, m)),
        Layer::LinkMenu => s.ui.layers.link_menu.as_ref().map(crate::menus::message::link_view),
        Layer::PresenceMenu => s.ui.layers.presence_menu.as_ref().map(|m| crate::menus::presence::view(s, m)),
        Layer::DurationDialog => s.ui.layers.duration_dialog.as_ref().map(crate::menus::presence::duration_view),
        Layer::MembersMenu => s.ui.layers.members_menu.as_ref().map(|m| crate::menus::members::view(s, m)),
        Layer::ProfileCard => s.ui.layers.profile_card.as_ref().map(|p| crate::profile::view(s, p)),
        Layer::OrgModal => s.ui.layers.org_modal.as_ref().map(|m| crate::profile::org::view(s, m, size[1])),
        Layer::RenameDialog => s.ui.layers.rename_dialog.as_ref().filter(|d| !d.inline).map(|_| crate::menus::dialogs::rename_view(s)),
        Layer::AddMemberDialog => s.ui.layers.add_member_dialog.as_ref().map(|d| crate::menus::dialogs::add_member_view(d, &s.ui.menus.history_days)),
        Layer::NewSectionDialog => s.ui.layers.new_section_dialog.as_ref().map(|d| crate::menus::dialogs::new_section_view(s, d)),

        // M8.
        Layer::Lightbox => crate::media::lightbox::view(s, size),
        Layer::ImageMenu if s.ui.layers.lightbox.is_none() => crate::media::lightbox::menu_view(s, size),
        Layer::ImageMenu => None,
        Layer::ReactionPicker => crate::reactions::picker::view(s, size),
        Layer::GifPicker => crate::gifs::view(s, size),

        // M9.
        Layer::TextViewer => s.ui.layers.text_viewer.as_ref().map(|v| crate::viewers::text::view(s, v, size)),
        Layer::SheetViewer => s.ui.layers.sheet_viewer.as_ref().map(|v| crate::viewers::sheet::view(s, v, size)),

        // M10.
        Layer::CalendarsMenu => s.ui.layers.calendars_menu.map(|_| crate::calendar::event::calendars_view(s)),
        Layer::EventFlyout => None,
        Layer::EventModal => s.ui.layers.event_modal.as_ref().map(|m| crate::calendar::event::modal_view(s, m, size)),
        Layer::EventMenu => s.ui.layers.event_menu.as_ref().map(|m| crate::calendar::event::menu_view(s, m)),
        Layer::NewEventForm => s.ui.layers.new_event_form.as_ref().map(|f| crate::new_event::view(s, f, size, cx)),
        Layer::EventPicker => {
            let picker = s.ui.layers.new_event_form.as_ref().and_then(|f| f.draft.picker.as_ref().map(|(which, at)| crate::new_event::picker_view(s, &f.draft, *which, at)));
            let suggestions = s.ui.layers.event_picker.as_ref().map(|sug| crate::new_event::suggestions_view(s, sug));
            match (picker, suggestions) {
                (Some(p), Some(sug)) => Some(rune::col().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).child(p).child(sug)),
                (p, sug) => p.or(sug),
            }
        }
        Layer::SnoozeMenu => s.ui.layers.snooze_menu.as_ref().map(|m| crate::reminders::snooze_view(s, m)),

        // M11.
        Layer::AddThemeDialog => s.ui.layers.add_theme_dialog.as_ref().map(|d| crate::settings::add_theme_view(s, d)),

        // M12.
        Layer::MattingSetup => None,

        // M14.
        Layer::VideoPlayer => crate::video::layer_view(s, size, cx.is_full_screen()),
        Layer::Recap => crate::recap::view(s, size),
    }
}
