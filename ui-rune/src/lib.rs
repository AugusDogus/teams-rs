//! The Teams desktop client on Rune (github.com/anomalyco/rune).
//! The first frame uses the saved sidebar and messages. A live copy holds
//! the exclusive lock and can sign in and persist changes. An observer
//! reads the service with the saved session. See [`mode`] for launch policy.
//! Headless runs and `TEAMS_OFFLINE=1` stay offline. Scenes use fixtures
//! without reading the account's cache.
//!
//! `teams` opens the window, with the chat `TEAMS_OPEN` names open if
//! set; `teams --snap out.png --scene chat` renders a scene headless
//! (`--list-scenes` names them).

pub mod activity;
pub mod autoscroll;
mod avatar;
#[cfg(not(target_arch = "wasm32"))]
mod first_frame;
pub mod cal_scenes;
pub mod calendar;
pub mod call;
pub mod chrome;
pub mod clipboard_image;
pub mod composer;
mod delete_confirm;
#[cfg(not(target_arch = "wasm32"))]
pub mod desktop;
#[cfg(target_arch = "wasm32")]
#[path = "../web/src/desktop.rs"]
pub mod desktop;
#[cfg(not(target_arch = "wasm32"))]
mod downloads;
mod escape;
pub mod files;
pub mod fixture_art;
mod fling;
mod folders;
mod fonts;
pub mod forward;
mod gate;
mod gifs;
mod keymap;
pub mod host;
pub mod html_view;
pub mod icons;
pub mod layers;
pub mod look;
pub mod media;
#[cfg(not(target_arch = "wasm32"))]
pub mod mcp;
#[cfg(target_arch = "wasm32")]
#[path = "../web/src/mcp.rs"]
pub mod mcp;
pub mod menus;
#[cfg(not(target_arch = "wasm32"))]
pub mod mode;
#[cfg(not(target_arch = "wasm32"))]
mod native_window;
pub mod new_event;
mod notice;
mod overlay_scenes;
pub mod palette;
mod panel_scenes;
pub mod people;
mod prefs;
pub mod profile;
pub mod quit;
#[cfg(all(feature = "desktop-launch", not(feature = "canary")))]
pub mod updates;
pub mod reactions;
pub mod rec_scenes;
pub mod recap;
#[cfg(feature = "calls")]
pub mod recordings;
#[cfg(not(feature = "calls"))]
#[path = "recordings/without.rs"]
pub mod recordings;
pub mod reminders;
#[cfg(not(target_arch = "wasm32"))]
mod resume;
pub mod scrollbar;
#[cfg(test)]
mod layout_tests;
#[cfg(test)]
#[path = "../tests/isolated.rs"]
mod isolated;
mod scenes;
#[cfg(test)]
mod scene_tests;
mod services;
pub mod settings;
mod shell;
mod spaces;
mod sidebar;
mod sidebar_drag;
mod sidebar_rows;
mod smooth;
mod state;
mod status;
pub mod streamer;
mod suggestions;
mod sync;
pub mod testing;
pub mod threads;
mod timers;
mod topbar;
mod transcript;
pub mod video;
mod view;
pub mod viewers;
mod window_frame;
pub mod windows;
pub mod zoom;
#[cfg(target_arch = "wasm32")]
#[path = "../web/src/lib.rs"]
mod web;

#[cfg(not(target_arch = "wasm32"))]
use std::sync::Arc;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(not(target_arch = "wasm32"))]
use teams_core::api::TeamsClient;
#[cfg(not(target_arch = "wasm32"))]
use teams_core::auth::{Session, TokenManager};

pub use activity::{ActivityModel, ActivityUi, Asked};
pub use calendar::{CalModel, CalUi, CalendarsMenu, EventMenu, EventModal, Press, Wall};
pub use composer::{ComposeModel, Composer, EmojiTable, Note, Picker, PickerItem, Sending, Staged, Toast};
pub use escape::Escape;
pub use files::{FilesPanel, Folder, Listing};
pub use gate::MessageWrite;
pub use gifs::{GifPicker, GifUi};
pub use layers::{Layer, Layers, NotYet, PickerFor, ReactionPicker, VideoPlayer};
pub use media::lightbox::{ImageMenu, Lightbox, Viewed};
pub use media::{Limits, Media, Pic, Picture, Region};
pub use menus::{Place, Reach};
pub use menus::{
    AddMemberDialog, DurationDraft, HistoryShare, LinkMenu, MembersMenu, MenuTarget, MsgMenu, NewSectionDialog, PresenceDuration, PresenceMenu, PresenceSub,
    RenameDialog, SidebarMenu, SubMenu,
};
#[cfg(not(target_arch = "wasm32"))]
pub use mode::Mode;
pub use new_event::{NewEventForm, NewEventUi, Suggestions};
pub use notice::{Held, Notice};
pub use palette::{Palette, SearchMode};
pub use profile::{Cards, OrgModal, OrgTab, ProfileCard};
pub use people::{People, Subscription};
pub use prefs::{PreferredDevice, RecordTo, Prefs, PrefsFile, WriteError, write as write_prefs};
pub use reminders::{RemindersModel, SnoozeMenu};
pub use settings::{AddThemeDialog, Agent, Agents, Dial, Keep, SettingsPage, SettingsUi, ThemeSearch, Toggle, Unsaved};
pub use shell::Shell;
pub use sidebar_drag::{Dragged, DropMark, SideDrag, SideDrop};
pub use services::{Backend, Cache, Online, Role, Services, Write, Writes};
pub use state::{History, Me, Model, OpenConv, Pane, PaneModel, RECENT_PAGE, Sidebar, Teams, WinUi};
pub use status::{Link, Status};
pub use sync::{ConvNet, Fetch, Older, SyncState};
pub use timers::{Clock, Timer, Timers};
pub use transcript::{CopyBook, FLASH, Flash, JUMP_CONTEXT, Jump, Reads, Receipt, TranscriptUi, Typing, TypingLine, receipt};

/// The window's title.
pub const TITLE: &str = "Teams";

/// The crates whose lines go to `teams-rune.log` (at info, unless
/// `RUST_LOG` says otherwise).
pub const LOG_TARGETS: &[&str] = &["teams", "teams_rune", "teams_core", "teams_call", "teams_model", "teams_desktop", "teams_mcp"];

/// The window's first state offline uses the cache, read only, with
/// the chat `TEAMS_OPEN` names open (else the one it had open). A scene
/// replaces it with fixtures, so for one the cache isn't read at all.
#[cfg(not(target_arch = "wasm32"))]
fn boot_with(cache: Cache) -> Teams {
    if rune::tooling::Args::parse().scene.is_some() {
        return scenes::no_cache();
    }
    let mut s = Teams::from_cache(cache, open_at_start());
    // Who is signed in, from the saved session (read, its
    // tokens unused), for the footer's avatar.
    if let Ok(Some(session)) = Session::load() {
        s.m.write().tenant = session.tenant_id.clone();
        s.m.write().me = Me { id: session.user_id, name: session.display_name.unwrap_or_default() };
    }
    s.apply_start(start_hooks());
    s
}

/// The chat `TEAMS_OPEN` names.
#[cfg(not(target_arch = "wasm32"))]
fn open_at_start() -> Option<String> {
    std::env::var("TEAMS_OPEN").ok().filter(|id| !id.is_empty())
}

/// What the environment asks of the window at start. `TEAMS_VIEW=calendar`
/// or `activity` starts on that view, and `TEAMS_REDUCED_MOTION` reduces
/// motion whatever the desktop says.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct StartHooks {
    pub view: teams_model::AppView,
    pub reduced_motion: bool,
}

impl StartHooks {
    /// The hooks the environment, as `var` reads it, sets.
    pub fn read(var: impl Fn(&str) -> Option<String>) -> StartHooks {
        let view = match var("TEAMS_VIEW").as_deref() {
            Some("calendar") => teams_model::AppView::Calendar,
            Some("activity") => teams_model::AppView::Activity,
            _ => teams_model::AppView::Chat,
        };
        StartHooks { view, reduced_motion: var("TEAMS_REDUCED_MOTION").is_some() }
    }
}

impl Teams {
    /// The window as the start hooks ask.
    pub fn apply_start(&mut self, hooks: StartHooks) {
        if hooks.view != teams_model::AppView::Chat {
            self.show_view(hooks.view);
        }
        self.ui.shell.reduced_motion = hooks.reduced_motion;
    }
}

/// The start hooks this process's environment sets.
#[cfg(not(target_arch = "wasm32"))]
fn start_hooks() -> StartHooks {
    StartHooks::read(|name| std::env::var(name).ok())
}

#[cfg(target_arch = "wasm32")]
use web::boot;
#[cfg(not(target_arch = "wasm32"))]
use scenes::no_cache as boot;

/// The window's spec in the default fonts (tests, which read no prefs).
fn spec() -> rune::AppSpec<Teams> {
    spec_with(&fonts::Chosen::default())
}

/// Read the chosen fonts from prefs.json. A fixture scene uses the defaults.
#[cfg(not(target_arch = "wasm32"))]
fn chosen_fonts(cache: &Cache) -> fonts::Chosen {
    if rune::tooling::Args::parse().scene.is_some() {
        fonts::Chosen::default()
    } else {
        cache.load::<Prefs>("prefs.json").map(|p| fonts::Chosen::of(&p)).unwrap_or_default()
    }
}

fn spec_with(chosen: &fonts::Chosen) -> rune::AppSpec<Teams> {
    rune::AppSpec {
        #[cfg(not(target_arch = "wasm32"))]
        scenes: scenes::SCENES,
        fonts: rune_theme_opencode::FONTS,
        families: fonts::launch_families(chosen),
        min_size: Some(shell::MIN_SIZE),
        on_key: Some(shell::on_key),
        poll: Some(poll),
        // The window's wake, for the call's video pumps; and the windows
        // `run` made.
        setup: Some(|s: &mut Teams, wake| s.window_setup(wake)),
        ..rune::AppSpec::new(TITLE, (1100.0, 760.0), boot, view::root)
    }
}

/// The meeting window's spec ("Teams meeting", 1000 by
/// 680, no smaller than 640 by 440), in the default fonts (tests); the app
/// gives it the main window's.
pub fn meeting_spec() -> rune::AppSpec<Teams> {
    meeting_spec_with(&fonts::Chosen::default())
}

fn meeting_spec_with(chosen: &fonts::Chosen) -> rune::AppSpec<Teams> {
    rune::AppSpec {
        scenes: call::scenes::MEETING_SCENES,
        fonts: rune_theme_opencode::FONTS,
        families: fonts::launch_families(chosen),
        min_size: Some((640.0, 440.0)),
        on_key: Some(call::window::on_key),
        poll: Some(poll),
        setup: Some(|s: &mut Teams, wake| s.window_setup(wake)),
        ..rune::AppSpec::new(MEETING_TITLE, (1000.0, 680.0), windows::first_meeting_state, call::window::root)
    }
}

/// The meeting window's title.
pub const MEETING_TITLE: &str = "Teams meeting";

/// The start of every frame of either window, with rune's clock `t`: what
/// the other window changed is drawn here, and what this one changed
/// since its last frame outside a handler (a network result, a push, a
/// closure the other window sent) goes to it; the timers due fire, the
/// pictures decoded since are taken, copied pictures go on the clipboard
/// and the animations in view play (a transcript's only while it is
/// drawn), jumps to a message take their next step, a call drawn here is
/// taken up, and a wake is asked for the next timer. The calendar, the
/// badge, a running meeting's peek and the recordings are the main
/// window's.
fn poll(s: &mut Teams, t: f64, tx: &mut rune::Tx) -> bool {
    s.ui.clock.polled(t);
    let now = s.ui.clock.now();
    let heard = s.heard_sibling();
    // Before the poll's own steps, which `after_poll` keeps to this window
    // when they change nothing drawn.
    s.tell_sibling();
    // A notice whose time runs out leaves the way it came, as by its close.
    let mut changed = s.fire_timers(now, tx);
    changed |= s.poll_video_tick(now, tx);
    changed |= s.poll_copy_buttons(tx.clock());
    #[cfg(not(target_arch = "wasm32"))]
    { changed |= s.poll_approval(tx); }
    #[cfg(target_arch = "wasm32")]
    {
        changed |= s.poll_sample_presence(tx);
    }
    changed |= s.take_decoded_pictures();
    changed |= s.sync_transcript_animations();
    s.play_media(tx);
    changed |= s.advance_jumps(tx);
    changed |= s.poll_draft_feed(tx);
    changed |= s.meeting_window_failed();
    changed |= s.sync_call_home();
    changed |= s.sync_call_pane();
    changed |= s.call_notes_poll();
    let main = s.m.win() == host::Win::Main;
    if main {
        if let Some(menu) = &mut s.ui.layers.event_menu {
            changed |= menu.confirm.tick(tx.clock());
        }
        changed |= s.ui.settings.tick(tx.clock());
        changed |= s.ui.settings.toasts.tick(tx.clock(), tx);
        changed |= s.calendar_poll(tx);
        // The launcher badge follows the unread counts (the live copy's).
        s.update_badge();
        changed |= s.sync_live_meeting();
        s.sidebar_poll(tx);
        #[cfg(not(target_arch = "wasm32"))]
        s.remember_window(tx, false);
        changed |= s.settings_camera_poll();
        changed |= s.settings_audio_poll(tx);
    }
    changed |= s.video_poll(tx);
    if main {
        changed |= s.recordings_poll(tx);
    }
    changed |= s.matting_setup_poll(tx);
    #[cfg(feature = "calls")]
    {
        changed |= s.camera_keep_poll(tx);
    }
    changed |= s.uploads_poll(tx);
    s.autoscroll_poll(now, tx);
    s.scrollbars_poll(now, tx);
    changed |= s.follow_fonts(tx);
    s.after_poll(changed, tx);
    s.ui.timers.wake(now, tx);
    changed || heard
}

fn with_field_menu(app: rune::App<Teams>) -> rune::App<Teams> {
    #[cfg(all(feature = "desktop-launch", not(feature = "canary")))]
    let app = app.on_quit_request_with_reason(updates::consent);
    app.modifier_keys().in_window_popup_menus(true).on_field_menu(Teams::open_native_field_menu)
}

/// The app: the main window, which keeps the app running while a call is
/// up after it is closed (`windows::main_closed`), and the meeting's,
/// made when a call first opens in it.
#[cfg(not(target_arch = "wasm32"))]
fn app(cache: &Cache) -> rune::App<Teams> {
    let fonts = chosen_fonts(cache);
    let mut app = window_frame::configure(with_field_menu(rune::App::new(spec_with(&fonts))))
        .keep_running()
        .on_close(windows::main_closed)
        .on_rest(|s, _| {
            s.m.write_here().media.trim_at_rest();
            false
        })
        .on_focus(|s, focused, _| s.on_focus(focused))
        .on_window(|handle| native_window::made(host::Win::Main, handle))
        .on_quit(quit::on_quit);
    let meeting = window_frame::configure(with_field_menu(rune::App::new(meeting_spec_with(&fonts))))
        .windowless()
        .on_close(windows::meeting_closed)
        .on_focus(|s, focused, _| s.on_focus(focused))
        .on_window(|handle| native_window::made(host::Win::Meeting, handle))
        .on_quit(quit::on_quit);
    #[cfg(target_os = "linux")]
    let meeting = if window_frame::xwayland() {
        // Opening both windows on Auto lets Rune reuse the chat GPU.
        // A later CPU-to-GPU handover for video creates a second device.
        // Only chat needs unqueued presentation for wheel input.
        app = app.cpu_first(rune::CpuFirst::Auto).vsync(false);
        // Reuse the controls around the changing video tile. The Linux
        // patch also honors this opt-in on discrete GPUs.
        meeting.cpu_first(rune::CpuFirst::Auto).retain_large_damage(true)
    } else {
        meeting
    };
    let (meeting, _) = app.window(rune::WindowSpec::from_app("meeting", meeting));
    windows::made(app.handle(), meeting);
    app
}

/// Opens the window and returns when it closes, or renders headless for
/// rune's tooling arguments (`--snap`, `--tree`, ...). An error is why it
/// couldn't start, such as no display to open the window on.
#[cfg(not(target_arch = "wasm32"))]
pub fn run(mode: Mode) -> Result<(), String> {
    // Rune's default fast exit skips everything after try_run, including
    // draining the storage writer, installing updates and sign-in relaunch.
    rune::orderly_exit();
    #[cfg(target_os = "linux")]
    rune::set_app_id(desktop::desktop_id());
    #[cfg(any(windows, target_os = "macos"))]
    rune::set_app_id(desktop::APP_ID);
    let cache = Cache::desktop(&mode)?;
    let app = app(&cache);
    let handle = app.handle();
    let wake: rune::Waker = Arc::new(move || handle.wake());
    match mode {
        Mode::Offline => {
            let app = app.init(move || boot_with(cache).windowed(wake));
            let result = if std::env::var_os("TEAMS_VERIFY_FRAME").is_some() {
                first_frame::run(app)
            } else {
                app.try_run()
            };
            quit::settle();
            result
        }
        Mode::Observer { session, live_refused } => {
            let (me, tenant) = (me_of(&session), session.tenant_id.clone());
            // Its tokens kept in memory: session.json is never written.
            let client = TeamsClient::new_observer(Arc::new(TokenManager::ephemeral(session)));
            log::info!("observer: writes are refused by the client ({:?}), tokens kept in memory", client.mode());
            run_online(app, cache, wake, (me, tenant), client, Role::Observer { live_refused: live_refused.map(|why| why.to_string()) }, None)
        }
        Mode::Live { session, lock, canary } => {
            let (me, tenant) = (me_of(&session), session.tenant_id.clone());
            // A rotated refresh token is saved to session.json.
            let app = if canary.is_none() { desktop::native_app(app) } else { app };
            #[cfg(all(feature = "desktop-launch", not(feature = "canary")))]
            let updater = if canary.is_none() { updates::Updates::start(app.handle()) } else { None };
            let policy = canary.map_or(teams_core::api::Mode::Live, teams_core::api::Mode::Canary);
            let client = TeamsClient::with_mode(Arc::new(TokenManager::new(session)), policy);
            log::info!("live: write policy {:?}, rotated tokens saved", client.mode());
            let signed_out = Arc::new(AtomicBool::new(false));
            let result = run_online(app, cache, wake, (me, tenant), client, Role::Live, Some(signed_out.clone()));
            #[cfg(all(feature = "desktop-launch", not(feature = "canary")))]
            if let Some(updater) = updater {
                updater.finish(result.is_ok() && !signed_out.load(Ordering::SeqCst));
            }
            // Held until the window has closed; signed out, this copy
            // starts again for sign-in once it is let go.
            after_window(&signed_out, move || drop(lock), relaunch_for_sign_in);
            result
        }
    }
}

/// Who `session` signed in.
#[cfg(not(target_arch = "wasm32"))]
fn me_of(session: &Session) -> Me {
    Me { id: session.user_id.clone(), name: session.display_name.clone().unwrap_or_default() }
}

/// The live copy's window has closed: its live lock is let go
/// (`release`), and then, when it signed out (`signed_out`), it starts
/// again (`relaunch`), the new copy finding the lock free and no session,
/// so signing in.
#[cfg(not(target_arch = "wasm32"))]
pub fn after_window(signed_out: &AtomicBool, release: impl FnOnce(), relaunch: impl FnOnce()) {
    release();
    if signed_out.load(Ordering::SeqCst) {
        relaunch();
    }
}

/// The arguments a relaunch passes on: all but the Teams link this copy was
/// opened by, which it has already followed.
#[cfg(not(target_arch = "wasm32"))]
fn without_links(args: impl IntoIterator<Item = std::ffi::OsString>) -> Vec<std::ffi::OsString> {
    args.into_iter().filter(|arg| arg.to_str().and_then(teams_model::link::TeamsLink::parse).is_none()).collect()
}

/// Restart with the same arguments to sign in after signing out.
#[cfg(not(target_arch = "wasm32"))]
fn relaunch_for_sign_in() {
    rune::release_instance();
    match std::env::current_exe().and_then(|exe| std::process::Command::new(exe).args(without_links(std::env::args_os().skip(1))).spawn()) {
        Ok(_) => log::info!("signed out; started again for sign-in"),
        Err(e) => log::warn!("signed out, but couldn't start again for sign-in ({e}); start Teams again to sign in"),
    }
}

/// The window online as `role`, signed in as `me` in its tenant: the cache
/// on its first frame, then the service through `client`, from the first
/// frame drawn on. The live copy's sign-out sets `signed_out`.
#[cfg(not(target_arch = "wasm32"))]
fn run_online(
    app: rune::App<Teams>,
    cache: Cache,
    wake: rune::Waker,
    (me, tenant): (Me, String),
    client: TeamsClient,
    role: Role,
    signed_out: Option<Arc<AtomicBool>>,
) -> Result<(), String> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("couldn't start the network's runtime: {e}; nothing was changed"))?;
    let handle = app.handle();
    let resume = (role == Role::Live && matches!(client.mode(), teams_core::api::Mode::Live)
        && teams_core::store::persists() && matches!(cache, Cache::Disk(_)))
        .then(|| resume::Resume::load(&cache, &tenant, &me.id));
    let app = if let Some(r) = &resume { r.window(app) } else { app };
    let mut online = Online::new(handle.clone(), rt.handle().clone(), Arc::new(client), role);
    let storage = if online.role == Role::Live {
        let (writer, thread) = services::Writer::start().map_err(|e| format!("Couldn't start the storage thread ({e}). Restart Teams to try again."))?;
        online.writer = Some(writer.clone());
        Some((writer, thread))
    } else {
        None
    };
    let result = app
        .init(move || {
            let explicit = open_at_start();
            let hooks = start_hooks();
            let restore = explicit.is_none() && hooks.view == teams_model::AppView::Chat
                && !std::env::args_os().skip(1).any(|arg| arg.to_str().and_then(teams_model::link::TeamsLink::parse).is_some());
            let chat = if restore { resume.as_ref().and_then(|r| r.chat()) } else { explicit };
            let mut s = Teams::from_cache(cache, chat).online(me, online).windowed(wake);
            if let Some(r) = resume {
                r.attach(&mut s, restore);
            }
            s.m.write().tenant = tenant;
            s.apply_start(hooks);
            if let Some(flag) = signed_out {
                s.svc.sign_out.relaunch = flag;
            }
            // The live copy joins calls through teams-call; an observer never.
            #[cfg(feature = "calls")]
            call::live::install(&mut s);
            s
        })
        .on_ready(move |_| {
            sync::start(&handle);
            #[cfg(unix)]
            open_desktop_links(&handle);
            #[cfg(feature = "calls")]
            call::live::start(&handle);
        })
        .try_run();
    // The video let go at quit done on the GPU before anything else ends.
    quit::settle();
    // A call up when the window closed was left with it: the service is
    // told before the runtime goes. The camera background's model must
    // not be mid-inference as the process exits (it tears the GPU driver
    // down under it).
    #[cfg(feature = "calls")]
    call::live::wait_for_leaves(&rt);
    #[cfg(feature = "calls")]
    call::live::stop_matting();
    rt.shutdown_background();
    if let Some((writer, thread)) = storage {
        writer.finish(thread)?;
    }
    result
}

#[cfg(unix)]
fn open_desktop_links(handle: &rune::AppHandle<Teams>) {
    use teams_core::link_handoff;

    // Only an explicitly configured harness socket uses the old transport.
    if std::env::var_os("TEAMS_OPEN_SOCKET").is_none() || teams_core::store::profile_config().is_some() {
        return;
    }
    let handle = handle.clone();
    if let Err(error) = link_handoff::listen(move |link| {
        if teams_model::link::TeamsLink::parse(&link).is_some() {
            handle.update(move |s, tx| {
                s.reopen_main();
                s.open_link(&link, tx);
            });
        }
    }) {
        log::warn!("could not listen for Teams links ({error})");
    }
}
