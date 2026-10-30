//! For tests: the window's state in a headless `rune::Runtime`, built as
//! the app builds its window (same view, fonts, hooks and sRGB blending),
//! offline, from fixtures.

use rune::text::TextSystem;
use rune::{Env, Runtime};
use teams_model::{ChatVm, FolderVm, SidebarSnapshot};

use crate::services::Cache;
use crate::state::Teams;

pub use crate::scenes::{DESIGN_REVIEW, fixtures, no_cache};

/// `state` in a runtime of the window's size, at scale 1, after its first
/// frame.
pub fn runtime(state: Teams) -> Runtime<Teams> {
    let spec = crate::spec();
    let mut rt = Runtime::with_text(state, spec.view, spec.size, Env::new(true, 1.0), TextSystem::new(spec.fonts, spec.families));
    rt.poll = spec.poll;
    rt.on_key = spec.on_key;
    rt.set_srgb_blend(true);
    rt.frame(0.0);
    rt
}

/// A window whose sidebar lists `n` invented chats in one folder (and an
/// empty Recent): `n + 2` rows.
pub fn sidebar_of(n: usize) -> Teams {
    let chat = |i: usize| ChatVm {
        id: chat_id(i),
        title: format!("Fixture chat {i:04}"),
        preview: format!("Message {i}"),
        preview_icon: None,
        unread: i % 7 == 0,
        read_until: None,
        user_id: None,
        member_ids: Vec::new(),
        titled: true,
        members_label: String::new(),
        last_time: None,
        last_id: None,
        muted: false,
        private_channel: false,
        group_id: None,
        meeting_join_url: None,
        meeting_organizer_id: None,
        meeting_ical_uid: None,
    };
    let snapshot = SidebarSnapshot {
        folders: vec![FolderVm { id: "fx-many".into(), name: "Many".into(), chats: (0..n).map(chat).collect() }],
        ..SidebarSnapshot::default()
    };
    let json = serde_json::to_string(&snapshot).unwrap_or_default();
    Teams::from_cache(Cache::Fixtures([("sidebar.json".to_owned(), json)].into()), None)
}

/// The id of [`sidebar_of`]'s chat `i`.
pub fn chat_id(i: usize) -> String {
    format!("19:fx-many-{i:04}@thread.v2")
}
