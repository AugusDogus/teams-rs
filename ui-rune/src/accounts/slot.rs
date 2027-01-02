//! Parked per-account state swapped in and out instantaneously on account switch.

use std::collections::HashMap;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::Arc;
#[cfg(not(target_arch = "wasm32"))]
use std::time::Instant;

#[cfg(not(target_arch = "wasm32"))]
use teams_core::api::models::ChannelNotifySettings;
#[cfg(not(target_arch = "wasm32"))]
use teams_core::api::TeamsClient;
#[cfg(not(target_arch = "wasm32"))]
use teams_core::realtime::PushMessage;

#[cfg(not(target_arch = "wasm32"))]
use crate::services::Backend;
use crate::services::Cache;
use crate::state::{Me, Pane, PaneModel, Sidebar, Teams, RECENT_PAGE};
use crate::status::Status;
use crate::sync::SyncState;

/// Complete parked state for one signed-in account.
pub struct AccountSlot {
    pub id: String,
    pub is_primary: bool,
    pub model: ModelSlot,
    pub ui: UiSlot,
    pub svc: ServiceSlot,
}

/// Per-account slice of `Model`. Shared fields (`prefs`, `prefs_file`, `call`,
/// `windows`, `accounts`) are never stored here or swapped.
pub struct ModelSlot {
    pub me: Me,
    pub tenant: String,
    pub sidebar: Sidebar,
    pub panes: [PaneModel; Pane::COUNT],
    pub sync: SyncState,
    pub status: Status,
    pub typing: crate::transcript::Typing,
    pub media: crate::media::Media,
    pub people: crate::people::People,
    pub read_horizons: HashMap<String, i64>,
    pub cards: crate::profile::Cards,
    pub compose: crate::composer::ComposeModel,
    pub emoji: crate::reactions::EmojiBook,
    pub activity: crate::activity::ActivityModel,
    pub follows: HashMap<String, teams_model::vm::ThreadFollow>,
    pub folders: Option<teams_core::api::models::FoldersResponse>,
    pub calendar: crate::calendar::CalModel,
    pub reminders: crate::reminders::RemindersModel,
    pub previews: crate::viewers::Previews,
}

/// Per-account slice of `WinUi`.
pub struct UiSlot {
    pub recent_shown: usize,
    pub at_bottom: [bool; Pane::COUNT],
    pub composer: [crate::composer::Composer; Pane::COUNT],
    pub files: Option<crate::files::FilesPanel>,
    pub activity: crate::activity::ActivityUi,
    pub cal: crate::calendar::CalUi,
    pub recaps: crate::recap::Recaps,
    pub recordings: crate::recordings::RecordingsUi,
}

/// Per-account slice of `Services` / `Online` / `Desktop`.
pub struct ServiceSlot {
    pub cache: Cache,
    pub read_marks_refused: bool,
    #[cfg(not(target_arch = "wasm32"))]
    pub client: Option<Arc<TeamsClient>>,
    #[cfg(not(target_arch = "wasm32"))]
    pub push_commands: Option<tokio::sync::mpsc::UnboundedSender<teams_core::realtime::Command>>,
    #[cfg(not(target_arch = "wasm32"))]
    pub push_endpoint: Option<String>,
    #[cfg(not(target_arch = "wasm32"))]
    pub activity_reported: Option<bool>,
    #[cfg(not(target_arch = "wasm32"))]
    pub channel_settings: HashMap<String, (Instant, ChannelNotifySettings)>,
    #[cfg(not(target_arch = "wasm32"))]
    pub settings_pending: HashMap<String, Vec<PushMessage>>,
    pub started: bool,
}

/// Parameters for opening a parked desktop account slot from its cache.
#[cfg(not(target_arch = "wasm32"))]
pub struct SlotInit<'a> {
    pub id: String,
    pub is_primary: bool,
    pub tenant: String,
    pub me: Me,
    pub cache: Cache,
    pub client: Arc<TeamsClient>,
    pub status: Status,
    pub wake: Option<rune::Waker>,
    pub prefs: &'a crate::prefs::Prefs,
}

impl AccountSlot {
    /// Build a parked slot from an account's isolated `Cache` (used on desktop
    /// startup and when adding a new account live).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn from_cache(init: SlotInit<'_>) -> Self {
        let SlotInit { id, is_primary, tenant, me, cache, client, status, wake, prefs } = init;
        let (mut sidebar, _selected, saved) = Sidebar::from_cache(&cache);
        sidebar.refresh(RECENT_PAGE, "", prefs);
        let media = match wake.clone() {
            Some(wake) => crate::media::Media::new(wake, cache.images_dir(), crate::media::Limits::DEFAULT)
                .with_emoji_dir(cache.emoji_dir())
                .with_bundled(crate::reactions::bundled_art()),
            None => crate::media::Media::quiet(cache.images_dir(), crate::media::Limits::DEFAULT)
                .with_emoji_dir(cache.emoji_dir())
                .with_bundled(crate::reactions::bundled_art()),
        };
        let read_horizons = cache.load(crate::sync::READ_HORIZONS).unwrap_or_default();
        let compose = crate::composer::ComposeModel::from_cache(&cache);
        let emoji = crate::reactions::EmojiBook::from_cache(&cache);
        let mut sync = SyncState::default();
        sync.updates.saved = saved;
        let mut recordings = crate::recordings::RecordingsUi::of(&cache);
        if let Some(wake) = wake {
            recordings.wake_with(wake);
        }
        Self {
            id,
            is_primary,
            model: ModelSlot {
                me,
                tenant,
                sidebar,
                panes: Default::default(),
                sync,
                status,
                typing: Default::default(),
                media,
                people: Default::default(),
                read_horizons,
                cards: Default::default(),
                compose,
                emoji,
                activity: Default::default(),
                follows: HashMap::new(),
                folders: None,
                calendar: Default::default(),
                reminders: Default::default(),
                previews: Default::default(),
            },
            ui: UiSlot {
                recent_shown: RECENT_PAGE,
                at_bottom: [true; Pane::COUNT],
                composer: Default::default(),
                files: None,
                activity: Default::default(),
                cal: crate::calendar::CalUi::system(),
                recaps: Default::default(),
                recordings,
            },
            svc: ServiceSlot {
                cache,
                read_marks_refused: false,
                client: Some(client),
                push_commands: None,
                push_endpoint: None,
                activity_reported: None,
                channel_settings: HashMap::new(),
                settings_pending: HashMap::new(),
                started: false,
            },
        }
    }

    /// Lightweight offline/fixture slot for tests and synthetic scenes.
    pub fn synthetic(id: String, tenant: String, me: Me, prefs: &crate::prefs::Prefs) -> Self {
        let cache = Cache::Fixtures(HashMap::new());
        let (mut sidebar, _, _) = Sidebar::from_cache(&cache);
        sidebar.refresh(RECENT_PAGE, "", prefs);
        let media = crate::media::Media::quiet(None, crate::media::Limits::DEFAULT)
            .with_emoji_dir(cache.emoji_dir())
            .with_bundled(crate::reactions::bundled_art());
        Self {
            id,
            is_primary: false,
            model: ModelSlot {
                me,
                tenant,
                sidebar,
                panes: Default::default(),
                sync: SyncState::default(),
                status: Status::Offline,
                typing: Default::default(),
                media,
                people: Default::default(),
                read_horizons: HashMap::new(),
                cards: Default::default(),
                compose: Default::default(),
                emoji: crate::reactions::EmojiBook::from_cache(&cache),
                activity: Default::default(),
                follows: HashMap::new(),
                folders: None,
                calendar: Default::default(),
                reminders: Default::default(),
                previews: Default::default(),
            },
            ui: UiSlot {
                recent_shown: RECENT_PAGE,
                at_bottom: [true; Pane::COUNT],
                composer: Default::default(),
                files: None,
                activity: Default::default(),
                cal: Default::default(),
                recaps: Default::default(),
                recordings: crate::recordings::RecordingsUi::of(&cache),
            },
            svc: ServiceSlot {
                cache,
                read_marks_refused: false,
                #[cfg(not(target_arch = "wasm32"))]
                client: None,
                #[cfg(not(target_arch = "wasm32"))]
                push_commands: None,
                #[cfg(not(target_arch = "wasm32"))]
                push_endpoint: None,
                #[cfg(not(target_arch = "wasm32"))]
                activity_reported: None,
                #[cfg(not(target_arch = "wasm32"))]
                channel_settings: HashMap::new(),
                #[cfg(not(target_arch = "wasm32"))]
                settings_pending: HashMap::new(),
                started: false,
            },
        }
    }
}

/// Swap the currently mounted account state on `s` with `slot`.
/// Active calls (`model.call`, `ui.call_here`, and `Pane::Meeting` while a call
/// is live) and shared preferences/windows/MCP/desktop handles stay untouched.
pub(crate) fn swap_active_with_slot(s: &mut Teams, slot: &mut AccountSlot) {
    use std::mem::swap;

    swap(&mut s.svc.accounts.active_id, &mut slot.id);
    swap(&mut s.svc.accounts.active_is_primary, &mut slot.is_primary);

    let keep_meeting_pane = s.m.read().call.call.is_some();
    {
        let mut m = s.m.write();
        swap(&mut m.me, &mut slot.model.me);
        swap(&mut m.tenant, &mut slot.model.tenant);
        swap(&mut m.sidebar, &mut slot.model.sidebar);
        for pane in Pane::ALL {
            if pane == Pane::Meeting && keep_meeting_pane {
                continue;
            }
            swap(&mut m.panes[pane.ix()], &mut slot.model.panes[pane.ix()]);
        }
        swap(&mut m.sync, &mut slot.model.sync);
        swap(&mut m.status, &mut slot.model.status);
        swap(&mut m.typing, &mut slot.model.typing);
        swap(&mut m.media, &mut slot.model.media);
        swap(&mut m.people, &mut slot.model.people);
        swap(&mut m.read_horizons, &mut slot.model.read_horizons);
        swap(&mut m.cards, &mut slot.model.cards);
        swap(&mut m.compose, &mut slot.model.compose);
        swap(&mut m.emoji, &mut slot.model.emoji);
        swap(&mut m.activity, &mut slot.model.activity);
        swap(&mut m.follows, &mut slot.model.follows);
        swap(&mut m.folders, &mut slot.model.folders);
        swap(&mut m.calendar, &mut slot.model.calendar);
        swap(&mut m.reminders, &mut slot.model.reminders);
        swap(&mut m.previews, &mut slot.model.previews);
    }

    swap(&mut s.ui.recent_shown, &mut slot.ui.recent_shown);
    for pane in Pane::ALL {
        if pane == Pane::Meeting && keep_meeting_pane {
            continue;
        }
        swap(&mut s.ui.at_bottom[pane.ix()], &mut slot.ui.at_bottom[pane.ix()]);
        swap(&mut s.ui.composer[pane.ix()], &mut slot.ui.composer[pane.ix()]);
    }
    swap(&mut s.ui.files, &mut slot.ui.files);
    swap(&mut s.ui.activity, &mut slot.ui.activity);
    swap(&mut s.ui.cal, &mut slot.ui.cal);
    swap(&mut s.ui.recaps, &mut slot.ui.recaps);
    swap(&mut s.ui.recordings, &mut slot.ui.recordings);

    swap(&mut s.svc.cache, &mut slot.svc.cache);
    swap(&mut s.svc.read_marks_refused, &mut slot.svc.read_marks_refused);
    #[cfg(not(target_arch = "wasm32"))]
    {
        swap(&mut s.svc.desktop.channel_settings, &mut slot.svc.channel_settings);
        swap(&mut s.svc.desktop.settings_pending, &mut slot.svc.settings_pending);
        if let Backend::Online(online) = &mut s.svc.backend {
            if let Some(slot_client) = &mut slot.svc.client {
                swap(&mut online.client, slot_client);
            }
            swap(&mut online.push_commands, &mut slot.svc.push_commands);
            swap(&mut online.push_endpoint, &mut slot.svc.push_endpoint);
            swap(&mut online.activity_reported, &mut slot.svc.activity_reported);
            swap(&mut online.started, &mut slot.svc.started);
        }
    }
}
