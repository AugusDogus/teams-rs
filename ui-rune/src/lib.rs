//! The Teams client on rune (github.com/anomalyco/rune), beside the GPUI
//! one until it takes over. For now it is offline: it reads what the GPUI
//! app cached (the sidebar, and the open chat's messages) and never reaches
//! Teams or writes anything.
//!
//! `teams-rune` opens the window, with the chat `TEAMS_OPEN` names open if
//! set; `teams-rune --snap out.png --scene chat` renders a scene headless
//! (`--list-scenes` names them).

mod look;
mod scenes;
mod services;
mod sidebar;
mod state;
pub mod testing;
mod transcript;
mod view;

pub use services::{Backend, Cache, Services};
pub use state::{History, Model, OpenConv, Pane, PaneModel, RECENT_PAGE, Sidebar, Teams, WinUi};

/// The window's title.
pub const TITLE: &str = "Microsoft Teams (rune)";

/// The UI font and the monospace one, each with Noto Color Emoji named
/// next: rune's own fallback list puts DejaVu Sans ahead of the colour
/// font, which would draw bare emoji such as 😂 or ☕ in monochrome.
const FAMILIES: (&str, &str) = ("Inter, Noto Color Emoji", "Inter, Noto Color Emoji");

/// The window's first state: the GPUI app's cache, read only, with the chat
/// `TEAMS_OPEN` names open (else the one it had open). A scene replaces it
/// with fixtures, so for one the cache isn't read at all.
fn boot() -> Teams {
    if rune::tooling::Args::parse().scene.is_some() {
        return scenes::no_cache();
    }
    let open = std::env::var("TEAMS_OPEN").ok().filter(|id| !id.is_empty());
    Teams::from_cache(Cache::Disk(teams_core::store::cache_root()), open)
}

fn spec() -> rune::AppSpec<Teams> {
    rune::AppSpec { scenes: scenes::SCENES, families: FAMILIES, ..rune::AppSpec::new(TITLE, (1100.0, 760.0), boot, view::root) }
}

/// Opens the window and returns when it closes, or renders headless for
/// rune's tooling arguments (`--snap`, `--tree`, ...). An error is why it
/// couldn't start, such as no display to open the window on.
pub fn run() -> Result<(), String> {
    rune::set_app_id("teams-rune");
    rune::App::new(spec()).try_run()
}
