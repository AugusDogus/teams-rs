//! The sidebar's outlined search and compose controls, virtual list, and
//! profile and navigation footer, matching the GPUI shell.

use rune::{El, TextStyle, Tx, col, el, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Keybind, Loader, TextInput};
use teams_model::AppView;
use teams_model::keymap::Command;

use crate::avatar;
use crate::icons;
use crate::look::{self, Look};
use crate::sidebar_rows;
use crate::state::Teams;
use crate::view::PANE_PAD;

/// The kit's loader keyed `key`, `size` points; under reduced motion,
/// which stills it (gap G17), our spinner breathing in its place.
pub fn loader(s: &Teams, key: &str, size: f32, t: &Look) -> El {
    if s.m.read().media.reduced_motion() {
        return crate::motion::spinner(s, key, size, t.kit.c.icon_muted);
    }
    Loader::new().size(size).build(&t.kit).key(key)
}

/// The sidebar's full-height content, pinned into the split pane.
pub fn view(s: &Teams, t: &Look) -> El {
    let model = s.m.read();
    // A team's space is headed by its name; your own by Search. Beside
    // the Activity feed the list is what is unread of every space, so no
    // team heads it (the GPUI app's `sidebar_data`).
    let team = model.sidebar.shown_team(&model.prefs);
    let home = team.is_none();
    // The calendar's month and agenda are your own space's.
    let agenda = home.then(|| crate::calendar::agenda::view(s, t)).flatten();
    let unread_only = model.sidebar.unread_only;
    let body = if let Some(agenda) = agenda {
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
    } else if model.sidebar.is_empty() && model.sync.updates.cold_at.is_none() {
        first_load(s, model.sync.updates.fetch != crate::sync::Fetch::Idle, t)
    } else {
        sidebar_rows::list(s)
    };
    col()
        .key("sidebar-slot")
        .fill(t.sidebar)
        .children(team.map(|team| {
            col().key("sidebar-team").h(34.0).px(PANE_PAD + 8.0).justify_end()
                .child(t.name(&team.name).font(TextStyle::new(14.0, 600.0)).color(t.text).truncate())
        }))
        .child(filter_row(s, t))
        .children(team.map(|_| caption("sidebar-channels", "CHANNELS", t)))
        .children(home.then(|| crate::calendar::toolbar::mini_month(s, t)).flatten())
        // What is waiting on you, while something is, over your own list.
        .children(crate::activity::waiting(s, t))
        // Beside the Activity feed the list is what is unread, said so.
        .children(unread_only.then(|| caption("sidebar-unread", "UNREAD", t)))
        .children((unread_only && model.sidebar.rows.is_empty()).then(|| {
            col().key("sidebar-caught-up").px(PANE_PAD + 8.0).pt(6.0).gap(3.0)
                .child(text("You're all caught up.").font(look::LABEL).color(t.sidebar_text).wrap())
                .child(text("Chats and channels with something new are listed here.").font(look::SMALL).color(t.tertiary).wrap())
        }))
        .child(body)
        .children(crate::activity::stack(s, t))
        .child(footer(s, t))
}

/// A caption over the list (a team's "CHANNELS", "UNREAD" beside the
/// feed): a section heading's capitals at the rows' text edge.
fn caption(key: &'static str, label: &'static str, t: &Look) -> El {
    text(label).key(key).font(TextStyle::new(11.0, 600.0).tracking(0.7)).color(t.sidebar_muted).px(PANE_PAD + 8.0).pt(6.0).pb(4.0)
}

/// The list's place in a window that is online and has no list yet (a
/// first start, or a cache that didn't parse): that the chats are on
/// their way, or that they didn't come and are asked for again (the notice
/// has the reason). Left empty, it was a black column over the foot's
/// avatar for the five seconds the first list took (Augie, 2026-12-09).
fn first_load(s: &Teams, on_its_way: bool, t: &Look) -> El {
    let note = if on_its_way { "Loading your chats…" } else { "Your chats didn't load. Trying again shortly." };
    col()
        .key("sidebar-first-load")
        .w_full()
        .grow(1.0)
        .px(16.0)
        .gap(10.0)
        .items_center()
        .justify_center()
        .children(on_its_way.then(|| loader(s, "sidebar-first-loader", 16.0, t)))
        .child(text(note).key("sidebar-first-load-note").font(look::NOTE).color(t.tertiary).wrap())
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

/// The outlined Search field, with the current shortcut or Clear button.
fn filter_row(s: &Teams, t: &Look) -> El {
    let shell = &s.ui.shell;
    let k = &t.kit;
    let field_menu = |s: &mut Teams, p: rune::PointerPress, tx: &mut Tx| s.open_field_menu(crate::menus::field::Field::Filter, (p.x, p.y), tx);
    let mut field = TextInput::new(&shell.filter).plain().width(None)
        .placeholder("Search")
        .height(30.0)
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
    let outline = if shell.filter.focused { k.c.border_focus } else { t.border };
    let search = el().key("act-search").grow(1.0).min_w(0.0).h(32.0).radius(k.radius.md)
        .border(1.0, outline).hover(t.sidebar_item).child(field);
    let new_chat = icon_button(&icons::SQUARE_PEN, "New chat", s.shortcut_label(Command::ChatNew), false)
        .on_press(|s: &mut Teams| s.open_new_chat())
        .build(k).key("act-new").size(32.0, 32.0).radius(k.radius.md).outline(1.0, -1.0, t.border);
    row().key("sidebar-search-row").w_full().h(43.0).shrink_by(0.0).px(PANE_PAD).gap(6.0).items_center()
        .child(search)
        // (The first list has its own loader, in the list's place.)
        .children((s.updates_loading() && !(s.m.read().sidebar.is_empty() && s.m.read().sync.updates.cold_at.is_none())).then(|| loader(s, "sidebar-loading", 13.0, t)))
        .child(new_chat)
}

fn field_kit(t: &Look) -> rune_kit::Kit {
    let mut k = t.kit.clone();
    (k.c.text_base, k.c.text_faint) = (t.sidebar_text, t.sidebar_muted);
    k.c.icon_muted = t.sidebar_muted.alpha(t.sidebar_muted.a * 0.85);
    k
}

fn nav_button(s: &Teams, t: &Look, key: &str, glyph: &'static rune::Icon, name: &str, command: Command, view: AppView) -> El {
    icon_button(glyph, name, s.shortcut_label(command), s.ui.shell.view == view)
        .on_press(move |s: &mut Teams, tx: &mut Tx| {
            tx.instant();
            s.view_button(view);
        })
        .build(&t.kit)
        .key(key)
        .size(26.0, 26.0)
}

fn footer(s: &Teams, t: &Look) -> El {
    let model = s.m.read();
    let me = &model.me;
    let picture = model.media.picture(&crate::media::Pic::Avatar(me.id.clone()));
    let availability = model.people.mine.as_deref();
    let status = crate::people::label(availability);
    let face = el().size(32.0, 32.0)
        .child(avatar::person(&me.name, &me.id, picture.as_ref(), 32.0))
        .child(if availability == Some("OutOfOffice") {
            crate::people::badge(availability, 11.0, t.sidebar, t)
        } else {
            el().size(11.0, 11.0).radius(5.5).fill(crate::people::color(availability, t)).border(2.0, t.sidebar)
        }.key("me-presence").pin(None, None, Some(-2.0), Some(-2.0)));
    let name = t.name(&me.name);
    let availability = (status != "Unknown").then(|| text(status).font(look::AGE).color(t.tertiary).truncate());
    let profile = Button::new(format!("{}, {status}", t.shown(&me.name)))
        .variant(ButtonVariant::Ghost)
        .help("Your status")
        .leading(face.shrink_by(0.0))
        .label_with(move |font, ink| col().grow(1.0).min_w(0.0).child(name.font(font).color(ink).truncate()).children(availability))
        .on_press(|s: &mut Teams| s.open_presence_menu())
        .build(&t.kit)
        .key("me-avatar").grow(1.0).min_w(0.0).h(40.0).focusable(false);
    let bell = nav_button(s, t, "open-activity", &icons::component::BELL, "Activity", Command::ViewActivity, AppView::Activity)
        .children((s.unread_badge_count() > 0 || s.ringing_alert_count() > 0).then(|| {
            el().key("activity-dot").size(8.0, 8.0).radius(4.0).fill(t.accent).border(2.0, t.sidebar)
                .pin(None, Some(3.0), Some(3.0), None)
        }));
    let calendar = nav_button(s, t, "act-calendar", &icons::component::CALENDAR, "Calendar", Command::ViewCalendar, AppView::Calendar);
    let recordings = icon_button(&icons::VIDEO, "Recordings", None, s.ui.shell.view == AppView::Recordings)
        .on_press(|s: &mut Teams, tx: &mut Tx| {
            tx.instant();
            s.view_button(AppView::Recordings);
        })
        .build(&t.kit).key("act-recordings").size(26.0, 26.0);
    let settings = icon_button(&icons::component::SETTINGS, "Settings", s.shortcut_label(Command::SettingsOpen), false)
        .on_press(|s: &mut Teams, tx: &mut Tx| {
            tx.instant();
            s.open_settings();
        })
        .build(&t.kit).key("open-settings").size(26.0, 26.0);
    row().key("sidebar-footer").w_full().h(52.0).shrink_by(0.0).pl(PANE_PAD).pr(6.0).gap(1.0).items_center()
        .border_sides([1.0, 0.0, 0.0, 0.0], t.kit.c.border_muted)
        .child(profile).child(bell).child(calendar).child(recordings).child(settings)
}
