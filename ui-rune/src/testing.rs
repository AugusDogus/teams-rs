//! For tests: the window's state in a headless `rune::Runtime`, built as
//! the app builds its window (same view, fonts, hooks and sRGB blending),
//! offline, from fixtures.

use rune::{ElementInfo, Env, Runtime};
use teams_model::{ChatVm, FolderVm, SidebarSnapshot};

use crate::services::Cache;
use crate::state::{Me, Teams};

pub type Scene = (&'static str, fn(&mut Teams));

pub use crate::fixture_art as art;
pub use crate::panel_scenes::{
    ENGINEERING_GROUP, INCIDENT_POST, INCIDENTS, QUIET_POST, activity, channel, files, files_folder, fixture_drive, fixture_feed, fixture_feed_dated, fixture_followed, fixture_postmortems,
    thread, with_activity,
};
pub use crate::cal_scenes as calendar;
pub use crate::call::scenes as calls;
pub use crate::scenes::{
    DESIGN_REVIEW, EMOJI_CHAT, EMOJI_LINES_ALONE, EMOJI_LINES_QUOTE, FX_PARROT, NOTES, NOTES_GIF, QUOTED_LIST, SHOWCASE, composer, emoji_art, emoji_chat, emoji_lines, emoji_picker, emoji_shown,
    fixture_gifs, fixtures, lightbox, no_cache, notes, notes_shown, pictures, quotes_of, reacted, showcase,
};

/// `state` in a runtime of the window's size, at scale 1, after its first
/// frame, on a system whose appearance is dark.
pub fn runtime(state: Teams) -> Runtime<Teams> {
    runtime_with(state, true)
}

/// [`runtime`] on a system whose appearance is dark or not.
pub fn runtime_with(state: Teams, system_dark: bool) -> Runtime<Teams> {
    let spec = crate::spec();
    runtime_with_spec(state, spec.size, Env::new(system_dark, 1.0), spec)
}

/// [`runtime`] in a window `size` points big.
pub fn runtime_sized(state: Teams, size: (f32, f32)) -> Runtime<Teams> {
    runtime_with_spec(state, size, Env::new(true, 1.0), crate::spec())
}

/// `state`, the meeting window's, in a runtime of that window's size, as
/// the app builds it (its view, poll and keys), after its first frame.
pub fn meeting_runtime(state: Teams) -> Runtime<Teams> {
    let spec = crate::meeting_spec();
    runtime_with_spec(state, spec.size, Env::new(true, 1.0), spec)
}

/// `state` drawn by `view` instead of the window's (the shared chrome on
/// its own), in the window's size and fonts, sRGB blending and keys, on a
/// dark system, after its first frame.
pub fn runtime_of(state: Teams, view: fn(&Teams, &mut rune::Cx<Teams>) -> rune::El) -> Runtime<Teams> {
    let spec = rune::AppSpec { view, poll: None, ..crate::spec() };
    runtime_with_spec(state, spec.size, Env::new(true, 1.0), spec)
}

/// Every scene `--window meeting --snap --scene` draws, by name.
pub fn meeting_scenes() -> &'static [Scene] {
    crate::call::scenes::MEETING_SCENES
}

/// [`runtime`] at `scale` device pixels a point (2 on a HiDPI screen).
pub fn runtime_scaled(state: Teams, scale: f32) -> Runtime<Teams> {
    let spec = crate::spec();
    runtime_with_spec(state, spec.size, Env::new(true, scale), spec)
}

pub(crate) fn runtime_with_spec(state: Teams, size: (f32, f32), env: Env, mut spec: rune::AppSpec<Teams>) -> Runtime<Teams> {
    // Keep the window's events, fonts and field menu, without starting native services.
    spec.setup = None;
    let mut rt = crate::with_field_menu(rune::App::new(spec)).init(move || state).headless_runtime(size, env);
    rt.set_srgb_blend(true);
    rt.enable_key_warnings();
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
        unread: i.is_multiple_of(7),
        read_until: None,
        user_id: None,
        bot_mri: None,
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

/// The signed-in user the fixtures' messages and pushes are told from.
pub fn fixture_me() -> Me {
    Me { id: "fx-me".to_owned(), name: "Theo Hartley".to_owned() }
}

/// A click in the middle of the element keyed `key`, and the frame after
/// it.
pub fn tap(rt: &mut Runtime<Teams>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no element keyed {key}"));
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);
}

/// Drain motion, queued reports and wakes already due. A message jump
/// requests its placement frame with a zero delay even if nothing moved.
/// Leave future timers to `at_rest`.
pub fn settle(rt: &mut Runtime<Teams>) {
    for _ in 0..300 {
        if !rt.frame(1.0 / 60.0) && !rt.has_pending_input() && rt.next_wake().is_none_or(|delay| !delay.is_zero()) {
            return;
        }
    }
    panic!("never settled");
}

/// Frames for `secs` of the clock only as the window asks for them, as
/// the event loop runs a window at rest: while something moves or input
/// waits, and at the wakes it asked for; none at all once it asks for
/// nothing before then.
pub fn at_rest(rt: &mut Runtime<Teams>, secs: f64) {
    let end = rt.clock + secs;
    for _ in 0..10_000 {
        if rt.clock >= end {
            return;
        }
        if rt.animating || rt.has_pending_input() {
            rt.frame(1.0 / 60.0);
            continue;
        }
        match rt.wake_deadline() {
            Some(at) if at <= end => {
                rt.frame((at - rt.clock).max(0.0));
            }
            _ => return,
        }
    }
    panic!("never at rest");
}

/// The element keyed `key`, which must be built.
pub fn element(rt: &Runtime<Teams>, key: &str) -> ElementInfo {
    rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).unwrap_or_else(|| panic!("no element keyed {key}"))
}

/// The element whose role is `role` and whose accessible label is
/// `label`, if one is built: how a test reaches a kit component's part,
/// whose keys are the kit's own and positional (a Select's options, a
/// SegmentedControl's segments: gap G1), or a control by what it says.
pub fn find_label(rt: &Runtime<Teams>, role: &str, label: &str) -> Option<ElementInfo> {
    rt.elements().into_iter().find(|e| e.role == role && e.label.as_deref() == Some(label))
}

/// A click in the middle of the element [`find_label`] finds, and the
/// frame after it.
pub fn tap_label(rt: &mut Runtime<Teams>, role: &str, label: &str) {
    let e = find_label(rt, role, label).unwrap_or_else(|| panic!("no {role} labelled {label:?}"));
    let [x, y, w, h] = e.rect;
    let (x, y) = (x + w / 2.0, y + h / 2.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);
}

/// `top` drawn over the opaque `ground` (rune's colours are linear, and
/// the window blends in sRGB: mixed there, as it is drawn).
pub fn over(top: rune::Color, ground: rune::Color) -> rune::Color {
    let srgb = |v: f32| if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
    let linear = |v: f32| if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
    let mix = |t: f32, g: f32| linear(srgb(t) * top.a + srgb(g) * (1.0 - top.a));
    rune::Color { r: mix(top.r, ground.r), g: mix(top.g, ground.g), b: mix(top.b, ground.b), a: 1.0 }
}

/// WCAG's contrast ratio of two colours (rune's are linear, so their
/// luminances are the relative ones), alpha ignored.
pub fn contrast(a: rune::Color, b: rune::Color) -> f32 {
    let (hi, lo) = if a.luminance() > b.luminance() { (a.luminance(), b.luminance()) } else { (b.luminance(), a.luminance()) };
    (hi + 0.05) / (lo + 0.05)
}

/// The keys of the elements built whose keys start with `prefix`, in
/// order.
pub fn keys(rt: &Runtime<Teams>, prefix: &str) -> Vec<String> {
    rt.elements().into_iter().filter_map(|e| e.key.filter(|k| k.starts_with(prefix))).collect()
}

/// Every scene `--snap --scene` draws, by name.
pub fn scenes() -> &'static [Scene] {
    crate::scenes::SCENES
}

/// The window's smallest size, as the app asks for it.
pub fn min_size() -> Option<(f32, f32)> {
    crate::spec().min_size
}

/// `state` online as an observer beside teams-client, as `run` makes one,
/// with a session of invented ids: nothing here starts the network (the
/// runtime returned is the client's, kept alive with it).
#[cfg(not(target_arch = "wasm32"))]
pub fn as_observer(state: Teams) -> (Teams, tokio::runtime::Runtime) {
    online_as(state, crate::services::Role::Observer { live_refused: None })
}

/// [`as_observer`] as `role` (the live copy's window too), its client an
/// observer's all the same, so nothing it asks for could write; and the
/// runtime returned is never driven, so nothing goes at all.
#[cfg(not(target_arch = "wasm32"))]
pub fn online_as(state: Teams, role: crate::services::Role) -> (Teams, tokio::runtime::Runtime) {
    let runtime = tokio::runtime::Builder::new_current_thread().build().unwrap_or_else(|e| panic!("a runtime for the observer: {e}"));
    let session = teams_core::auth::Session { refresh_token: "fx-not-a-token".into(), tenant_id: "fx-tenant".into(), user_id: "fx-me".into(), display_name: Some("Theo Hartley".into()) };
    let client = teams_core::api::TeamsClient::new_observer(std::sync::Arc::new(teams_core::auth::TokenManager::ephemeral(session)));
    let app = rune::App::new(crate::spec()).handle();
    let online = crate::services::Online::new(app, runtime.handle().clone(), std::sync::Arc::new(client), role);
    (state.online(fixture_me(), online), runtime)
}

/// `state` online as `role` through `client` on `rt` (a runtime the test
/// drives), signed in as the fixtures' user: for tests whose client
/// reaches only a stub on this machine (`TeamsClient::with_notes_stub`).
#[cfg(not(target_arch = "wasm32"))]
pub fn online_with(state: Teams, client: teams_core::api::TeamsClient, role: crate::services::Role, rt: tokio::runtime::Handle) -> Teams {
    let app = rune::App::new(crate::spec()).handle();
    state.online(fixture_me(), crate::services::Online::new(app, rt, std::sync::Arc::new(client), role))
}

/// `state` online as `role` through `client` on the current tokio runtime,
/// drawn by the app's full window spec, after its first frame.
#[cfg(not(target_arch = "wasm32"))]
pub fn online_runtime(state: Teams, client: teams_core::api::TeamsClient, role: crate::services::Role) -> Runtime<Teams> {
    let spec = crate::spec();
    let size = spec.size;
    let app = rune::App::new(spec);
    let online = crate::services::Online::new(app.handle(), tokio::runtime::Handle::current(), std::sync::Arc::new(client), role);
    let state = state.online(fixture_me(), online);
    let mut rt = app.init(move || state).headless_runtime(size, Env::new(true, 1.0));
    rt.frame(0.0);
    rt
}

/// Press `key` with `mods` held, and the frame after it.
pub fn press(rt: &mut Runtime<Teams>, key: rune::Key, mods: rune::Mods) {
    let event = rune::KeyEvent { key, mods };
    rt.key(event.clone());
    rt.key_up(event);
    rt.frame(1.0 / 60.0);
}
