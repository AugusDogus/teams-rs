//! One place that lays out overlays, so each dialog, viewer, menu and
//! picker stops hand-rolling its own scrim, occlusion, deferred priority
//! and outside-click dismissal.
//!
//! An overlay is one of two shapes:
//! - a [`OverlayKind::Modal`], centred over a dimmed backdrop (a dialog, a
//!   file viewer, the video player);
//! - a [`OverlayKind::Popover`], anchored at a point over a transparent
//!   backdrop (a menu, a flyout, the emoji picker), or with no backdrop
//!   at all for a card that lives by hover ([`Overlay::hover_card`]).
//!
//! The caller builds only its own panel (which should occlude and stop its
//! own mouse-downs) and says what dismissing it does; [`Overlay::render`]
//! wraps it uniformly. Popovers defer above the ordinary content by their
//! `priority`; modals rise and fade through [`crate::ui::motion::modal_in`].
//!
//! On this primitive: the text/recap/video and duration/new-section/event
//! and forward dialogs (modals), and the reaction, message, members, calendars, image,
//! presence and sidebar menus (popovers). Deliberately not: the lightbox
//! (its backdrop pans and zooms), the event flyout (its backdrop opens the
//! full dialog on a double click), and search, the call and the pre-join
//! screen, which replace the content rather than float over it.

use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{div, px, AnyElement, Context, InteractiveElement, IntoElement, ParentElement, Pixels, Point, SharedString, StatefulInteractiveElement, Styled};

use super::AppRoot;

/// Where an overlay sits over the app.
pub(super) enum OverlayKind {
    /// Centred over a dimmed backdrop.
    Modal,
    /// Anchored at a point over a transparent backdrop.
    Popover(Point<Pixels>),
}

pub(in crate::ui) struct Overlay {
    id: SharedString,
    kind: OverlayKind,
    /// Deferred priority for a popover (a submenu sits above its parent).
    /// Unused by a modal, which is an ordinary child painted in stack order.
    priority: usize,
    /// A click on the backdrop dismisses the overlay (the default). Off for
    /// an overlay that must be dismissed deliberately.
    dismiss_on_click: bool,
    /// The dim of a modal's backdrop.
    dim: Option<f32>,
    /// Which corner of the popover meets its anchor point.
    anchor: Option<gpui::Anchor>,
    /// The popover's entrance travel (dx, dy).
    pop: (f32, f32),
    /// An extra child of the scrim, beside the panel (a menu's open submenu,
    /// itself a deferred layer above the panel).
    sibling: Option<AnyElement>,
    /// Whether a popover has a backdrop at all. A hover card has none: it
    /// closes by hover intent, not by a click, and its anchor must stay
    /// hovered beneath it (a backdrop occludes the anchor, which reads as
    /// the pointer leaving, which closes the card, which unhides the
    /// anchor, which reopens it: a flicker).
    backdrop: bool,
}

impl Overlay {
    /// A centred modal over a dimmed backdrop.
    pub(in crate::ui) fn modal(id: impl Into<SharedString>) -> Self {
        Self { id: id.into(), kind: OverlayKind::Modal, priority: 0, dismiss_on_click: true, dim: None, anchor: None, pop: (0., -4.), sibling: None, backdrop: true }
    }

    /// A popover anchored at `at`, over a transparent backdrop. `priority`
    /// orders it against other popovers (a submenu above its parent).
    pub(super) fn popover(id: impl Into<SharedString>, at: Point<Pixels>, priority: usize) -> Self {
        Self { id: id.into(), kind: OverlayKind::Popover(at), priority, dismiss_on_click: true, dim: None, anchor: None, pop: (0., -4.), sibling: None, backdrop: true }
    }

    /// A popover that floats without a backdrop, for a card that opens and
    /// closes by hover: what is under the pointer beside it stays live.
    pub(super) fn hover_card(id: impl Into<SharedString>, at: Point<Pixels>, priority: usize) -> Self {
        Self { backdrop: false, dismiss_on_click: false, ..Self::popover(id, at, priority) }
    }

    /// The backdrop ignores clicks: the overlay closes only by its own
    /// controls (a form with a draft in it).
    pub(super) fn keep_on_backdrop_click(mut self) -> Self {
        self.dismiss_on_click = false;
        self
    }

    /// Which corner of the popover meets its anchor point (default top-left).
    pub(super) fn anchor(mut self, corner: gpui::Anchor) -> Self {
        self.anchor = Some(corner);
        self
    }

    /// The popover's entrance travel.
    pub(super) fn pop(mut self, dx: f32, dy: f32) -> Self {
        self.pop = (dx, dy);
        self
    }

    /// An extra child of the scrim (an open submenu, which is its own
    /// deferred layer above the panel).
    pub(super) fn sibling(mut self, sibling: Option<AnyElement>) -> Self {
        self.sibling = sibling;
        self
    }

    /// A plain dark scrim at `dim` instead of the frosted backdrop (the
    /// lightbox, which wants the window dark behind a picture).
    pub(in crate::ui) fn dim(mut self, dim: f32) -> Self {
        self.dim = Some(dim);
        self
    }

    /// Wrap `panel` in the scrim and anchoring; `dismiss` runs on a click on
    /// the backdrop. The panel is expected to occlude and stop its own
    /// mouse-downs so a click inside it doesn't dismiss.
    pub(in crate::ui) fn render(self, panel: AnyElement, layer: Layer, cx: &mut Context<AppRoot>) -> AnyElement {
        let dismiss = Rc::new(move |this: &mut AppRoot, cx: &mut Context<AppRoot>| this.close_layer(layer, cx));
        let scrim_id = SharedString::from(format!("{}-scrim", self.id));
        match self.kind {
            OverlayKind::Modal => {
                // A click that both starts and ends on the backdrop (never a
                // drag out of the panel) dismisses the modal.
                let on_backdrop = {
                    let dismiss = dismiss.clone();
                    cx.listener(move |this, _: &gpui::ClickEvent, _, cx| {
                        dismiss(this, cx);
                        cx.notify();
                    })
                };
                let scrim = div()
                    .id(scrim_id)
                    .absolute()
                    .inset_0()
                    .p(px(24.))
                    .flex()
                    .items_center()
                    .justify_center()
                    // T3 Code's dialog backdrop: the canvas dimmed over a
                    // light blur; the lightbox asks for plain darkness.
                    .map(|d| match self.dim {
                        Some(dim) => d.bg(gpui::hsla(0., 0., 0., dim)),
                        None => crate::theme::Theme::current(cx).glass_backdrop(d),
                    })
                    .occlude()
                    .when(self.dismiss_on_click, |d| d.on_click(on_backdrop))
                    .child(panel);
                crate::ui::motion::modal_in(SharedString::from(format!("{}-in", self.id)), scrim)
            }
            OverlayKind::Popover(at) => {
                // A menu dismisses on the press, for snappiness.
                let on_left = {
                    let dismiss = dismiss.clone();
                    cx.listener(move |this, _: &gpui::MouseDownEvent, _, cx| {
                        dismiss(this, cx);
                        cx.notify();
                    })
                };
                let on_right = {
                    let dismiss = dismiss.clone();
                    cx.listener(move |this, _: &gpui::MouseDownEvent, _, cx| {
                        dismiss(this, cx);
                        cx.notify();
                    })
                };
                let (dx, dy) = self.pop;
                let anchored = gpui::anchored()
                    .position(at)
                    .when_some(self.anchor, |a, corner| a.anchor(corner))
                    .snap_to_window_with_margin(gpui::Edges::all(px(8.)))
                    .child(crate::ui::motion::pop_in(SharedString::from(format!("{}-in", self.id)), div().child(panel), dx, dy));
                if !self.backdrop {
                    return div().absolute().child(gpui::deferred(anchored).with_priority(self.priority)).into_any_element();
                }
                div()
                    .id(scrim_id)
                    .absolute()
                    .inset_0()
                    .occlude()
                    // (A sheet that asks for it has what is behind it
                    // stand back a little.)
                    .when_some(self.dim, |d, dim| d.bg(gpui::hsla(0., 0., 0., dim)))
                    // A press anywhere off the menu, either button, closes it.
                    .when(self.dismiss_on_click, |d| {
                        d.on_mouse_down(gpui::MouseButton::Left, on_left)
                            .on_mouse_down(gpui::MouseButton::Right, on_right)
                    })
                    .child(gpui::deferred(anchored).with_priority(self.priority))
                    .children(self.sibling)
                    .into_any_element()
            }
        }
    }
}

/// Every floating layer, topmost first. This is the one order the app
/// consults to find what Escape or an outside click closes; keep it in
/// step with the paint order in `AppRoot::render`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::ui) enum Layer {
    VideoPlayer,
    TextViewer,
    SheetViewer,
    Recap,
    ImageMenu,
    Lightbox,
    MembersMenu,
    CalendarsMenu,
    NewSectionDialog,
    DurationDialog,
    PresenceMenu,
    SidebarMenu,
    MsgMenu,
    /// A pane's "Delete message?" dialog.
    DeleteConfirm,
    ReactionPicker,
    CalHelp,
    CalFind,
    EventModal,
    ProfileCard,
    GifPicker,
    RenameDialog,
    AddMemberDialog,
    ForwardDialog,
    EventPicker,
    NewEventForm,
    EventMenu,
    LinkMenu,
    SnoozeMenu,
    AddThemeDialog,
    OrgModal,
    MattingSetup,
    /// The settings panel, under every dialog it can open.
    Settings,
}

impl Layer {
    /// Topmost first.
    const STACK: [Layer; 32] = [
        Layer::MattingSetup,
        Layer::DeleteConfirm,
        Layer::AddMemberDialog,
        Layer::LinkMenu,
        Layer::SnoozeMenu,
        Layer::VideoPlayer,
        Layer::TextViewer,
        Layer::SheetViewer,
        Layer::Recap,
        Layer::ImageMenu,
        Layer::Lightbox,
        Layer::OrgModal,
        Layer::MembersMenu,
        Layer::CalendarsMenu,
        Layer::NewSectionDialog,
        Layer::AddThemeDialog,
        Layer::RenameDialog,
        Layer::EventPicker,
        Layer::NewEventForm,
        Layer::DurationDialog,
        Layer::PresenceMenu,
        Layer::SidebarMenu,
        Layer::MsgMenu,
        Layer::ReactionPicker,
        Layer::GifPicker,
        // (Under the emoji picker its message box opens.)
        Layer::ForwardDialog,
        Layer::ProfileCard,
        Layer::EventMenu,
        Layer::CalHelp,
        Layer::CalFind,
        Layer::EventModal,
        Layer::Settings,
    ];
}

impl AppRoot {
    fn layer_open(&self, layer: Layer) -> bool {
        match layer {
            Layer::VideoPlayer => self.video_player.as_ref().is_some_and(|v| !v.inline),
            Layer::TextViewer => self.text_viewer.is_some(),
            Layer::SheetViewer => self.sheet_viewer.is_some(),
            Layer::Recap => self.recap.is_some(),
            Layer::ImageMenu => self.image_menu.is_some(),
            Layer::Lightbox => self.lightbox.is_some(),
            Layer::MembersMenu => chat!(self).members_menu.is_some(),
            Layer::CalendarsMenu => self.calendars_menu.is_some(),
            Layer::NewSectionDialog => self.new_section_dialog.is_some(),
            Layer::DurationDialog => self.duration_dialog.is_some(),
            Layer::PresenceMenu => self.presence_menu.is_some(),
            Layer::SidebarMenu => self.sidebar_menu.is_some(),
            Layer::MsgMenu => chat!(self).msg_menu.is_some(),
            Layer::DeleteConfirm => chat!(self).delete_confirm.is_some(),
            Layer::ReactionPicker => self.picker_pane().is_some(),
            Layer::CalHelp => self.cal_help,
            Layer::CalFind => self.cal_find,
            Layer::EventMenu => self.event_menu.is_some(),
            Layer::LinkMenu => self.link_menu.is_some(),
            Layer::SnoozeMenu => self.snooze_menu.is_some(),
            Layer::AddThemeDialog => self.add_theme_open,
            Layer::EventModal => self.event_modal.is_some(),
            Layer::ProfileCard => self.profile_card.is_some(),
            Layer::GifPicker => self.gif_picker.is_some(),
            Layer::RenameDialog => self.rename_dialog.is_some(),
            Layer::AddMemberDialog => self.add_member_dialog.is_some(),
            Layer::ForwardDialog => self.forward.is_some(),
            Layer::EventPicker => self.new_event.as_ref().is_some_and(|d| d.picker.is_some()) || !self.attendee_results.is_empty(),
            Layer::NewEventForm => self.new_event.is_some(),
            Layer::OrgModal => self.org_modal.is_some(),
            Layer::MattingSetup => self.matting_setup.is_some(),
            Layer::Settings => self.settings_page.is_some(),
        }
    }

    /// The open layer nearest the user, if any.
    pub(super) fn top_layer(&self) -> Option<Layer> {
        Layer::STACK.into_iter().find(|&l| self.layer_open(l))
    }

    /// Closes one layer and whatever only lives while it is open (a list's
    /// autoscroll, a menu's submenu). Every dismissal path ends here.
    pub(in crate::ui) fn close_layer(&mut self, layer: Layer, cx: &mut Context<Self>) {
        match layer {
            Layer::VideoPlayer => self.video_player = None,
            Layer::TextViewer => {
                self.text_viewer = None;
                chat!(self).autoscroll = None;
            }
            Layer::SheetViewer => {
                self.sheet_viewer = None;
                chat!(self).autoscroll = None;
            }
            Layer::Recap => self.recap = None,
            Layer::ImageMenu => self.image_menu = None,
            Layer::Lightbox => {
                self.lightbox = None;
                self.lightbox_view.end_drag();
            }
            Layer::MembersMenu => {
                chat!(self).members_menu = None;
                chat!(self).leave_armed = false;
                chat!(self).member_hovered = None;
            }
            Layer::CalendarsMenu => self.calendars_menu = None,
            Layer::NewSectionDialog => self.new_section_dialog = None,
            Layer::DurationDialog => self.duration_dialog = None,
            Layer::PresenceMenu => {
                self.presence_menu = None;
                self.presence_submenu = None;
                self.status_editing = false;
            }
            Layer::SidebarMenu => self.sidebar_menu = None,
            Layer::MsgMenu => chat!(self).msg_menu = None,
            Layer::DeleteConfirm => {
                chat!(self).delete_confirm = None;
                chat!(self).composer_focus_pending = true;
            }
            Layer::GifPicker => self.gif_picker = None,
            Layer::RenameDialog => self.rename_dialog = None,
            Layer::AddMemberDialog => self.add_member_dialog = None,
            Layer::ForwardDialog => {
                self.close_forward();
            }
            Layer::EventPicker => {
                if let Some(d) = self.new_event.as_mut() {
                    d.picker = None;
                }
                self.attendee_results.clear();
            }
            Layer::NewEventForm => {
                self.new_event = None;
                self.attendee_results.clear();
                // (The keyboard back to the window: it was in the form's
                // title, and the calendar's keys would else go nowhere.)
                chat!(self).composer_focus_pending = true;
            }
            Layer::OrgModal => {
                self.org_modal = None;
                chat!(self).composer_focus_pending = true;
            }
            Layer::ProfileCard => {
                self.profile_card = None;
                self.profile_pending = None;
                self.profile_hover.reset();
            }
            Layer::ReactionPicker => {
                // (Whichever pane's it is: the one current may be another.)
                for pane in &mut self.panes {
                    pane.reaction_picker = None;
                }
                chat!(self).autoscroll = None;
            }
            Layer::CalHelp => self.cal_help = false,
            Layer::CalFind => {
                // (The keyboard back to the window, for the calendar's keys.)
                self.cal_find = false;
                chat!(self).composer_focus_pending = true;
            }
            Layer::EventMenu => self.event_menu = None,
            Layer::LinkMenu => self.link_menu = None,
            Layer::SnoozeMenu => self.snooze_menu = None,
            Layer::AddThemeDialog => self.add_theme_open = false,
            Layer::EventModal => self.event_modal = None,
            Layer::MattingSetup => self.close_matting_setup(),
            Layer::Settings => {
                self.settings_page = None;
                self.key_edit = None;
                self.transcript_returned(cx);
            }
        }
        cx.notify();
    }
}
