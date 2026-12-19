//! The floating layers over the app (dialogs, viewers, menus, pickers) and
//! the one order they stack in, topmost first: what Escape or an outside
//! click closes is the open layer nearest the user. Which layers are open,
//! and what closing one clears, is each app's own state; the order is
//! shared, so both apps peel them alike.

/// Every floating layer, topmost first in [`Layer::STACK`]. This is the
/// one order an app consults to find what Escape or an outside click
/// closes; keep it in step with the order the app paints them in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Layer {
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
    ReactionPicker,
    EventFlyout,
    EventModal,
    ProfileCard,
    GifPicker,
    RenameDialog,
    AddMemberDialog,
    EventPicker,
    NewEventForm,
    EventMenu,
    LinkMenu,
    SnoozeMenu,
    AddThemeDialog,
    OrgModal,
    MattingSetup,
    DeleteConfirm,
    UpdateReview,
}

impl Layer {
    /// Topmost first.
    pub const STACK: [Layer; 30] = [
        Layer::MattingSetup,
        Layer::DeleteConfirm,
        Layer::UpdateReview,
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
        Layer::ProfileCard,
        Layer::EventMenu,
        Layer::EventFlyout,
        Layer::EventModal,
    ];

    /// The open layer nearest the user, if any, by the app's own `open`.
    pub fn top(open: impl Fn(Layer) -> bool) -> Option<Layer> {
        Layer::STACK.into_iter().find(|&l| open(l))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stack_names_each_layer_once() {
        for layer in Layer::STACK {
            assert_eq!(Layer::STACK.iter().filter(|&&l| l == layer).count(), 1, "{layer:?}");
        }
    }

    #[test]
    fn the_top_layer_is_the_open_one_nearest_the_user() {
        assert_eq!(Layer::top(|_| false), None);
        assert_eq!(Layer::top(|l| l == Layer::MsgMenu), Some(Layer::MsgMenu));
        // A picture's menu sits over the lightbox it was opened on, and the
        // lightbox over a message's menu.
        let open = [Layer::MsgMenu, Layer::Lightbox, Layer::ImageMenu];
        assert_eq!(Layer::top(|l| open.contains(&l)), Some(Layer::ImageMenu));
        assert_eq!(Layer::top(|l| open[..2].contains(&l)), Some(Layer::Lightbox));
    }
}
