//! The Teams client on rune (github.com/anomalyco/rune), beside the GPUI
//! one until it takes over. For now it is offline: it reads what the GPUI
//! app cached and never reaches Teams.
//!
//! `teams-rune` opens the window; `teams-rune --snap out.png --scene demo`
//! renders a scene headless (`--list-scenes` names them).

mod sidebar;
mod view;

pub use sidebar::SidebarCount;

/// The window's title.
pub const TITLE: &str = "Microsoft Teams (rune)";

/// Everything the window shows.
pub struct State {
    /// What the cached sidebar holds, when there is one to read.
    pub sidebar: Option<SidebarCount>,
}

impl State {
    /// The first frame's state, from the cache the GPUI app keeps.
    fn cached() -> State {
        State { sidebar: SidebarCount::cached() }
    }
}

/// Named states for `--snap --scene`, the same wherever they're drawn:
/// none reads the cache.
const SCENES: &[(&str, fn(&mut State))] = &[
    ("demo", |s| s.sidebar = Some(SidebarCount { chats: 12, channels: 5, teams: 2 })),
    ("no-cache", |s| s.sidebar = None),
];

/// Opens the window and returns when it closes, or renders headless for
/// rune's tooling arguments (`--snap`, `--tree`, ...). An error is why it
/// couldn't start, such as no display to open the window on.
pub fn run() -> Result<(), String> {
    rune::set_app_id("teams-rune");
    let spec = rune::AppSpec { scenes: SCENES, ..rune::AppSpec::new(TITLE, (1100.0, 760.0), State::cached, view::root) };
    rune::App::new(spec).try_run()
}
