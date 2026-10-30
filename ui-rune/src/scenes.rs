//! Named states for `--snap --scene`, drawn from the synthetic fixtures in
//! `tests/fixtures` (invented people and chats), so a scene draws the same
//! wherever it runs and never reads the cache.

use std::collections::HashMap;

use crate::services::Cache;
use crate::state::{Pane, Teams};

/// The fixtures' cache files, by name.
const FIXTURES: &[(&str, &str)] = &[
    ("sidebar.json", include_str!("../tests/fixtures/sidebar.json")),
    ("msg-19_fx_design_review_thread_v2.json", include_str!("../tests/fixtures/msg-19_fx_design_review_thread_v2.json")),
    ("msg-19_fx_me_fx_mira_unq_gbl_spaces.json", include_str!("../tests/fixtures/msg-19_fx_me_fx_mira_unq_gbl_spaces.json")),
    ("msg-19_fx_release_train_thread_v2.json", include_str!("../tests/fixtures/msg-19_fx_release_train_thread_v2.json")),
];

/// The fixtures' group chat with the longest transcript, which the `chat`
/// scene opens.
pub const DESIGN_REVIEW: &str = "19:fx-design-review@thread.v2";

/// The fixture files as a cache.
fn fixture_cache() -> Cache {
    Cache::Fixtures(FIXTURES.iter().map(|(name, json)| (name.to_string(), json.to_string())).collect())
}

/// The fixtures' window with nothing open.
pub fn fixtures() -> Teams {
    Teams::from_cache(fixture_cache(), None)
}

/// [`fixtures`] signed in as the fixtures' own user, as a scene shows it.
fn signed_in() -> Teams {
    let mut s = fixtures();
    s.m.me = crate::testing::fixture_me();
    s
}

/// A window with no cache at all.
pub fn no_cache() -> Teams {
    Teams::from_cache(Cache::Fixtures(HashMap::new()), None)
}

/// The fixtures in T3 Code's Ember palette when dark and Ocean when light,
/// with the design review open.
pub fn palette() -> Teams {
    let mut s = signed_in();
    s.m.prefs.dark_theme = Some("builtin:ember:dark".to_owned());
    s.m.prefs.light_theme = Some("builtin:ocean:light".to_owned());
    s.open(Pane::Main, DESIGN_REVIEW, None);
    s
}

pub const SCENES: &[(&str, fn(&mut Teams))] = &[
    ("default", |s| *s = signed_in()),
    ("chat", |s| {
        *s = signed_in();
        s.open(Pane::Main, DESIGN_REVIEW, None);
    }),
    ("no-cache", |s| *s = no_cache()),
    ("palette", |s| *s = palette()),
    // The sidebar filtered by "re", the keyboard on the second match.
    ("filter", |s| {
        *s = signed_in();
        s.ui.shell.filter = rune::TextEdit::new("re");
        s.ui.shell.filter.focused = true;
        s.filter_changed();
        s.ui.shell.filter_ix = 1;
    }),
    // An observer's status bar, as a live window shows it.
    ("observer", |s| {
        *s = signed_in();
        s.open(Pane::Main, DESIGN_REVIEW, None);
        s.m.status = crate::status::Status::Observer(crate::status::Link {
            refreshed: Some("12:00:00".to_owned()),
            partial: None,
            failed: None,
            pushes: true,
        });
    }),
    ("collapsed", |s| {
        *s = signed_in();
        s.open(Pane::Main, DESIGN_REVIEW, None);
        s.ui.shell.collapsed = true;
    }),
];
