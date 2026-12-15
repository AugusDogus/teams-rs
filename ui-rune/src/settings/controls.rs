//! Settings with a switch or a slider and their preference bindings.
use super::SettingsPage;
use crate::prefs::Prefs;

/// A preference that is on or off, with the switch Settings draws for it
/// (keyed as the GPUI app's).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Toggle {
    MeetingWindow,
    ReadReceipts,
    TeamsInSidebar,
    MessageBubbles,
    Clock24,
    ReduceMotion,
    AnimateMedia,
    Notifications,
    MeetingReminders,
    NotificationSound,
    AlwaysActive,
    RichText,
    Spellcheck,
    ConfirmDelete,
    AnonymiseFiles,
    StreamerMode,
    RecordCalls,
    McpServer,
}

impl Toggle {
    pub const ALL: [Toggle; 18] = [
        Toggle::MeetingWindow,
        Toggle::ReadReceipts,
        Toggle::TeamsInSidebar,
        Toggle::MessageBubbles,
        Toggle::Clock24,
        Toggle::ReduceMotion,
        Toggle::AnimateMedia,
        Toggle::Notifications,
        Toggle::MeetingReminders,
        Toggle::NotificationSound,
        Toggle::AlwaysActive,
        Toggle::RichText,
        Toggle::Spellcheck,
        Toggle::ConfirmDelete,
        Toggle::AnonymiseFiles,
        Toggle::StreamerMode,
        Toggle::RecordCalls,
        Toggle::McpServer,
    ];

    pub(super) fn title(self) -> &'static str {
        match self {
            Toggle::Notifications => "Desktop notifications",
            Toggle::NotificationSound => "Notification sound",
            Toggle::AlwaysActive => "Keep Teams active on this computer",
            Toggle::ReadReceipts => "Read receipts",
            Toggle::RichText => "Rich text composer",
            Toggle::Spellcheck => "Check spelling",
            Toggle::ConfirmDelete => "Confirm before deleting a message",
            Toggle::MeetingReminders => "Meeting reminders",
            Toggle::MeetingWindow => "Open meetings in a separate window",
            Toggle::AnonymiseFiles => "Anonymize file names",
            Toggle::StreamerMode => "Streamer mode",
            Toggle::RecordCalls => "Record calls on this computer",
            Toggle::MessageBubbles => "Message bubbles",
            Toggle::TeamsInSidebar => "Teams in the sidebar",
            Toggle::Clock24 => "Use a 24-hour clock",
            Toggle::ReduceMotion => "Reduce motion",
            Toggle::AnimateMedia => "Animated emoji and GIFs",
            Toggle::McpServer => "MCP server",
        }
    }

    /// The switch's key.
    pub fn key(self) -> &'static str {
        match self {
            Toggle::MeetingWindow => "meeting-window-toggle",
            Toggle::ReadReceipts => "read-receipts-toggle",
            Toggle::TeamsInSidebar => "teams-in-sidebar-toggle",
            Toggle::MessageBubbles => "own-bubbles-toggle",
            Toggle::Clock24 => "clock-24-toggle",
            Toggle::ReduceMotion => "reduce-motion-toggle",
            Toggle::AnimateMedia => "animate-media-toggle",
            Toggle::Notifications => "notifications-toggle",
            Toggle::MeetingReminders => "meeting-reminders-toggle",
            Toggle::NotificationSound => "notification-sound-toggle",
            Toggle::AlwaysActive => "always-active-toggle",
            Toggle::RichText => "composer-rich-text-toggle",
            Toggle::Spellcheck => "spellcheck-toggle",
            Toggle::ConfirmDelete => "confirm-delete-toggle",
            Toggle::AnonymiseFiles => "anonymise-files-toggle",
            Toggle::StreamerMode => "streamer-mode-toggle",
            Toggle::RecordCalls => "record-calls-toggle",
            Toggle::McpServer => "mcp-server-toggle",
        }
    }

    /// The page it is on.
    pub fn page(self) -> SettingsPage {
        match self {
            Toggle::RecordCalls => SettingsPage::Calls,
            Toggle::McpServer => SettingsPage::Agents,
            Toggle::TeamsInSidebar | Toggle::MessageBubbles | Toggle::Clock24 | Toggle::ReduceMotion | Toggle::AnimateMedia => SettingsPage::Appearance,
            _ => SettingsPage::General,
        }
    }

    pub fn get(self, p: &Prefs) -> bool {
        match self {
            Toggle::MeetingWindow => p.meeting_window,
            Toggle::ReadReceipts => p.read_receipts,
            Toggle::TeamsInSidebar => p.teams_in_sidebar.unwrap_or(false),
            Toggle::MessageBubbles => p.own_bubbles.unwrap_or(false),
            Toggle::Clock24 => p.use_24_hour,
            Toggle::ReduceMotion => p.reduce_motion,
            Toggle::AnimateMedia => p.animate_media,
            Toggle::Notifications => p.notifications,
            Toggle::MeetingReminders => p.meeting_reminders,
            Toggle::NotificationSound => p.notification_sound,
            Toggle::AlwaysActive => p.always_active,
            Toggle::RichText => p.composer_rich_text,
            Toggle::Spellcheck => p.spellcheck.unwrap_or(true),
            Toggle::ConfirmDelete => p.confirm_delete.unwrap_or(true),
            Toggle::AnonymiseFiles => p.anonymise_file_names,
            Toggle::StreamerMode => p.streamer_mode,
            Toggle::RecordCalls => p.record_calls,
            Toggle::McpServer => p.mcp_server,
        }
    }

    pub(super) fn slot(self, p: &mut Prefs) -> &mut bool {
        match self {
            Toggle::MeetingWindow => &mut p.meeting_window,
            Toggle::ReadReceipts => &mut p.read_receipts,
            Toggle::TeamsInSidebar => p.teams_in_sidebar.get_or_insert(false),
            Toggle::MessageBubbles => p.own_bubbles.get_or_insert(false),
            Toggle::Clock24 => &mut p.use_24_hour,
            Toggle::ReduceMotion => &mut p.reduce_motion,
            Toggle::AnimateMedia => &mut p.animate_media,
            Toggle::Notifications => &mut p.notifications,
            Toggle::MeetingReminders => &mut p.meeting_reminders,
            Toggle::NotificationSound => &mut p.notification_sound,
            Toggle::AlwaysActive => &mut p.always_active,
            Toggle::RichText => &mut p.composer_rich_text,
            Toggle::Spellcheck => p.spellcheck.get_or_insert(true),
            Toggle::ConfirmDelete => p.confirm_delete.get_or_insert(true),
            Toggle::AnonymiseFiles => &mut p.anonymise_file_names,
            Toggle::StreamerMode => &mut p.streamer_mode,
            Toggle::RecordCalls => &mut p.record_calls,
            Toggle::McpServer => &mut p.mcp_server,
        }
    }
}

/// A preference set on a slider, with its range and step (the GPUI app's
/// `SliderState`s) and the default its reset arrow puts back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dial {
    Contrast,
    GlassOpacity,
    PanelAnimation,
    MessageTextSize,
}

impl Dial {
    pub fn key(self) -> &'static str {
        match self {
            Dial::Contrast => "contrast",
            Dial::GlassOpacity => "glass-opacity",
            Dial::PanelAnimation => "panel-animation",
            Dial::MessageTextSize => "message-text-size",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Dial::Contrast => "Contrast",
            Dial::GlassOpacity => "Glass opacity",
            Dial::PanelAnimation => "Panel animation",
            Dial::MessageTextSize => "Message text size",
        }
    }

    /// Its least and greatest values, its step and its default.
    pub fn range(self) -> (u16, u16, u16, u16) {
        match self {
            Dial::Contrast => (50, 200, 1, 100),
            Dial::GlassOpacity => (40, 100, 1, 80),
            Dial::PanelAnimation => (0, 500, 10, teams_model::motion::PANEL_MS),
            Dial::MessageTextSize => (12, 22, 1, crate::prefs::DEFAULT_MESSAGE_TEXT_SIZE),
        }
    }

    pub fn get(self, p: &Prefs) -> u16 {
        match self {
            Dial::Contrast => p.contrast,
            Dial::GlassOpacity => p.glass_opacity,
            Dial::PanelAnimation => p.panel_animation_ms.min(self.range().1),
            Dial::MessageTextSize => p.message_text_size.clamp(self.range().0, self.range().1),
        }
    }

    /// Its value as the slider's label shows it.
    pub fn label(self, value: u16) -> String {
        match self {
            Dial::PanelAnimation if value == 0 => "Off".into(),
            Dial::PanelAnimation => format!("{value} ms"),
            Dial::MessageTextSize => format!("{value} pt"),
            _ => format!("{value}%"),
        }
    }
}
