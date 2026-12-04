//! The sidebar as the GPUI app draws it (`src/ui/sidebar.rs`), inside
//! rune-kit's `SplitView` pane: over the pane's title-bar row, "Teams" and
//! the loader while the chat list loads ([`header`], beside the kit's
//! toggle); under it ([`view`]) the kit's plain field, drawn as T3 Code's
//! search row, with New chat
//! beside it, the Calendar row with the Activity bell (its dot when
//! anything is unread or a meeting's reminder rings), the calendar's month
//! under it while the calendar shows, Recordings (kit `SidebarRow`s), the
//! list of chats and teams ([`crate::sidebar_rows`], ours), the stack of
//! meetings due and unread activity (`crate::activity::stack`), and the
//! footer (Settings and my avatar, which opens my presence's menu). New
//! chat opens the palette on people; Settings opens the settings page
//! (`crate::settings`). The buttons are the kit's, each with its tooltip
//! and shortcut (`shortcuts.rs`).

use rune::{El, Tx, col, el, row, text};
use rune_kit::shell::{SidebarRow, TOOLBAR_HEIGHT};
use rune_kit::{ControlSize, IconButton, IconButtonVariant, Keybind, Loader, TextInput};
use teams_model::AppView;
use teams_model::keymap::Command;

use crate::avatar;
use crate::icons;
use crate::look::{self, Look};
use crate::sidebar_rows;
use crate::state::Teams;

/// The kit toggle's side in the pane's title-bar row (`SidebarToggle`'s
/// Regular size), and the room left before it.
const TOGGLE_SIDE: f32 = 24.0;
const TOGGLE_ROOM: f32 = TOGGLE_SIDE + 8.0;
/// `SidebarToggle::new()`'s room past the traffic lights, its distance
/// from the window's edge where there are none, and its gap before what
/// follows it while the pane is folded.
const PAST_LIGHTS: f32 = 8.0;
const TOGGLE_EDGE: f32 = 12.0;
const TOGGLE_GAP: f32 = 8.0;

/// Where [`header`] starts in the pane's body, `inset` the traffic
/// lights' room (`Cx::chrome_insets().leading`): past what `SplitView`'s
/// title-bar row clears at its leading edge (its `sidebar-titlebar-clear`,
/// less the pane's padding), as the kit's header slot sat until rune
/// e332e48. Open, that is the traffic lights and 8 past them on macOS and
/// nothing elsewhere; folding, the toggle too, which moves there.
fn header_left(inset: f32, open: bool) -> f32 {
    let lights = if inset > 0.0 { inset + PAST_LIGHTS } else { TOGGLE_EDGE };
    let clear = if !open {
        lights + TOGGLE_SIDE + TOGGLE_GAP
    } else if inset > 0.0 {
        inset + PAST_LIGHTS
    } else {
        0.0
    };
    (clear - crate::view::PANE_PAD).max(0.0)
}

/// What sits in the pane's title-bar row, beside the kit's toggle: "Teams",
/// and the GPUI app's 13 pt spinner (the kit's loader) while the chat
/// list loads. `SplitView` has no slot there, so it is laid over that row
/// from the pane's body, which starts under it (it costs the list no row
/// of chats, critique 5), clear of the traffic lights ([`header_left`]),
/// fading and clipped with the pane as it folds; inert, so a press on it
/// drags the window as the row does.
fn header(s: &Teams, inset: f32, t: &Look) -> El {
    row()
        .key("sidebar-header")
        .pin(Some(header_left(inset, s.ui.shell.pane.is_open())), Some(-TOOLBAR_HEIGHT), Some(TOGGLE_ROOM), None)
        .h(TOOLBAR_HEIGHT)
        .pl(8.0)
        .gap(8.0)
        .items_center()
        .inert()
        .child(text("Teams").font(look::TITLE).color(t.text))
        .children(s.updates_loading().then(|| loader(s, "sidebar-loading", 13.0, t)))
}

/// The kit's loader keyed `key`, `size` points; under reduced motion,
/// which stills it (gap G17), our spinner breathing in its place.
pub fn loader(s: &Teams, key: &str, size: f32, t: &Look) -> El {
    if s.m.read().media.reduced_motion() {
        return crate::motion::spinner(s, key, size, t.kit.c.icon_muted);
    }
    Loader::new().size(size).build(&t.kit).key(key)
}

/// The pane's body, under its title-bar row, with [`header`] over that
/// row: keyed `sidebar-slot`, on the sidebar's ground; `inset` the
/// traffic lights' room, as `SplitView::titlebar_inset` is given it.
pub fn view(s: &Teams, inset: f32, t: &Look) -> El {
    // Offline with nothing cached there is nothing to wait for, so the
    // note says why the list is empty; online the list stays empty under
    // the header's loader until `/updates` fills it, as the GPUI app's.
    let body = if let Some(agenda) = crate::calendar::agenda::view(s, t) {
        agenda
    } else if s.m.read().sidebar.is_empty() && !s.svc.online() {
        col().key("sidebar-note").w_full().grow(1.0).px(8.0).py(12.0).child(
            text(
                "No cached chats to show: ~/.cache/teams-client/sidebar.json is missing or doesn't parse. \
                 This build only reads what teams-client has cached, so open teams-client once, then this again.",
            )
            .font(look::NOTE)
            .color(t.secondary)
            .wrap()
            .w_full(),
        )
    } else {
        sidebar_rows::list(s)
    };
    // The calendar's month is laid out for the pane's whole width (its
    // own 12 points either side), so it reaches into the pane's padding.
    let month = crate::calendar::toolbar::mini_month(s, t).map(|m| m.mx(-crate::view::PANE_PAD));
    col()
        .key("sidebar-slot")
        .w_full()
        .h_full()
        .fill(t.sidebar)
        .child(filter_row(s, t))
        .child(nav_row(s, t))
        .children(month)
        .child(recordings_row(s, t))
        .child(body)
        .children(crate::activity::stack(s, t))
        .child(footer(s, t))
        .child(header(s, inset, t))
}

/// A kit icon button: ghost and muted, 24 points, labelled, its tooltip
/// its label (and its shortcut when it has one), lit while `on`.
pub fn icon_button(glyph: &'static rune::Icon, label: &str, shortcut: Option<String>, on: bool) -> IconButton {
    let button = IconButton::new(glyph).variant(IconButtonVariant::GhostMuted).control_size(ControlSize::Regular).label(label).help(label).expanded(on);
    match shortcut {
        Some(shortcut) => button.shortcut(shortcut),
        None => button,
    }
}

/// The filter, drawn as T3 Code draws its sidebar's search
/// (`SidebarThreadHeader`): a row, not a box. No ground at rest; under the
/// pointer the wash the sidebar's rows take, and that wash while it has
/// the keyboard, with the kit's focus colour at 70% as a one-point ring
/// inside its edge. Its glyph and words line up with the nav rows under
/// it; Ctrl+E sits at its end while it is empty and unfocused, the kit's
/// clear while it filters; New chat beside it. The field keeps its keys:
/// Up and Down walk the matches, Enter opens one, Escape clears then
/// leaves, Alt+Up and Alt+Down walk the chats (`Teams::filter_key`); a
/// secondary press opens the text field's menu.
fn filter_row(s: &Teams, t: &Look) -> El {
    let shell = &s.ui.shell;
    let k = &t.kit;
    let field_menu = |s: &mut Teams, p: rune::PointerPress, tx: &mut Tx| s.open_field_menu(crate::menus::field::Field::Filter, (p.x, p.y), tx);
    let mut field = TextInput::new(&shell.filter).plain().width(None)
        .placeholder("Search")
        .height(32.0)
        .leading_icon(k.glyph.search)
        .on_edit(|s: &mut Teams| &mut s.ui.shell.filter)
        .on_change(|s: &mut Teams, _| s.filter_changed())
        .on_key(|s: &mut Teams, ev, tx| s.filter_key(ev, tx))
        .on_submit(|s: &mut Teams, tx| s.open_filter_match(tx))
        .on_secondary_press(field_menu);
    if s.filter_highlight().is_some() || !shell.filter.text.is_empty() {
        field = field.clear_button().on_action(|s: &mut Teams, _| s.clear_filter());
    } else if !shell.filter.focused {
        field = field.trailing(Keybind::new(&s.shortcut_caps(Command::SidebarSearch)).build(k));
    }
    let field = field.label("Search chats").build(&field_kit(t)).key("sidebar-filter").label("Search chats").on_secondary_press(field_menu);
    let search = el().key("act-search").grow(1.0).min_w(0.0).radius(k.radius.md).child(field);
    // The ground is one colour whether hovered, focused or both.
    let search = if shell.filter.focused { search.fill(k.c.hover).outline(1.0, -1.0, k.alpha(k.c.border_focus, 0.7)) } else { search.hover(k.c.hover) };
    let new_chat = icon_button(&icons::SQUARE_PEN, "New chat", s.shortcut_label(Command::ChatNew), false).on_press(|s: &mut Teams| s.open_new_chat()).build(k).key("act-new");
    row().w_full().pb(6.0).gap(4.0).items_center().child(search).child(new_chat)
}

/// The kit the filter's field is drawn with, in the sidebar's inks as
/// T3 Code's `SidebarInput` and search row take them: its words the
/// sidebar's text, its placeholder the sidebar's muted text, and its
/// glyphs (the search glass, the clear) T3 Code's `--sidebar-icon-color`,
/// that muted text 85% over the sidebar's ground (the window blends in
/// sRGB, as CSS's `color-mix(in srgb, ..)` does).
fn field_kit(t: &Look) -> rune_kit::Kit {
    let mut k = t.kit.clone();
    (k.c.text_base, k.c.text_faint) = (t.sidebar_text, t.sidebar_muted);
    k.c.icon_muted = t.sidebar_muted.alpha(t.sidebar_muted.a * 0.85);
    k
}

/// A nav row (the kit's `SidebarRow`): an icon and a label, selected while
/// its view shows; out of the Tab order, a press leaving a focused field
/// focused, as the list's rows are. The view it shows is there at once,
/// as what the hand does at speed is.
fn nav_item(key: &str, glyph: &'static rune::Icon, label: &str, on: bool, view: AppView, t: &Look) -> El {
    SidebarRow::new(label)
        .icon(glyph)
        .selected(on)
        .select_only()
        .on_select(move |s: &mut Teams, tx: &mut Tx| {
            tx.instant();
            s.view_button(view);
        })
        .build(&t.kit)
        .key(key)
}

/// Calendar, with the Activity bell at the row's end.
fn nav_row(s: &Teams, t: &Look) -> El {
    let view = s.ui.shell.view;
    let calendar = nav_item("act-calendar", &icons::component::CALENDAR, "Calendar", view == AppView::Calendar, AppView::Calendar, t);
    let mut bell = icon_button(&icons::component::BELL, "Activity", s.shortcut_label(Command::ViewActivity), view == AppView::Activity)
        .on_press_tx(|s: &mut Teams, tx: &mut Tx| {
            tx.instant();
            s.view_button(AppView::Activity);
        })
        .build(&t.kit)
        .key("open-activity");
    // The dot the launcher's icon carries, on the bell: something a tab
    // lists, or a meeting card in the stack (a snoozed one is out of
    // sight, so out of the dot).
    if s.unread_badge_count() > 0 || s.ringing_alert_count() > 0 {
        bell = bell.child(el().key("activity-dot").size(7.0, 7.0).radius(3.5).fill(t.accent).pin(None, Some(3.0), Some(3.0), None));
    }
    row().w_full().pb(2.0).gap(4.0).items_center().child(col().grow(1.0).min_w(0.0).child(calendar)).child(bell)
}

/// Recordings, under the calendar: the calls kept on this computer.
fn recordings_row(s: &Teams, t: &Look) -> El {
    let on = s.ui.shell.view == AppView::Recordings;
    row().w_full().pb(6.0).child(nav_item("act-recordings", &icons::VIDEO, "Recordings", on, AppView::Recordings, t))
}

/// Settings, and my avatar with its presence dot (the ghost colour until
/// presence is read), which opens my presence's menu.
fn footer(s: &Teams, t: &Look) -> El {
    let me = &s.m.read().me;
    let picture = s.m.read().media.picture(&crate::media::Pic::Avatar(me.id.clone()));
    let dot = crate::people::color(s.m.read().people.mine.as_deref(), t);
    let face = el()
        .key("me-avatar")
        .role("button")
        .label("Your status")
        .help("Your status")
        .size(24.0, 24.0)
        .on_press(|s: &mut Teams| s.open_presence_menu())
        .child(avatar::person(&me.name, &me.id, picture.as_ref(), 24.0))
        .child(el().key("me-presence").size(10.0, 10.0).radius(5.0).fill(dot).border(2.0, t.sidebar).pin(None, None, Some(-2.0), Some(-2.0)));
    let settings = icon_button(&icons::component::SETTINGS, "Settings", s.shortcut_label(Command::SettingsOpen), false)
        .on_press_tx(|s: &mut Teams, tx: &mut Tx| {
            // The page takes the window at once, as the GPUI app's does.
            tx.instant();
            s.open_settings();
        })
        .build(&t.kit)
        .key("open-settings");
    // 40 points with the hairline above.
    let bar = row().w_full().h(39.0).pl(2.0).pr(4.0).gap(4.0).items_center().child(settings).child(el().grow(1.0)).child(face);
    col().key("sidebar-footer").w_full().child(el().w_full().h(1.0).fill(t.kit.c.border_muted)).child(bar)
}
