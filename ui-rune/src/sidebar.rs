//! The sidebar's outlined search and compose controls, virtual list, and
//! profile and navigation footer.

use rune::{El, TextStyle, Tx, col, el, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Loader, TextInput};
use teams_model::AppView;
use teams_model::keymap::Command;

use crate::avatar;
use crate::icons;
use crate::look::{self, Look};
use crate::sidebar_rows;
use crate::state::{Model, Teams};
use crate::view::PANE_PAD;

/// Under reduced motion only the opacity cycle runs. Keep the arc still.
pub fn loader(s: &Teams, key: &str, size: f32, t: &Look) -> El {
    loader_colored(s, key, size, None, t)
}

/// [`loader`] in a specific ink (white over video, or a filled button's ink).
pub fn loader_colored(s: &Teams, key: &str, size: f32, color: Option<rune::Color>, t: &Look) -> El {
    loader_with(s.m.read().media.reduced_motion(), key, size, color, t)
}

/// [`loader_colored`] when the caller already holds the reduced-motion flag.
pub fn loader_with(reduced: bool, key: &str, size: f32, color: Option<rune::Color>, t: &Look) -> El {
    let mut loader = Loader::new().size(size).paused(reduced);
    if let Some(color) = color {
        loader = loader.color(color);
    }
    let loader = loader.build(&t.kit).key(key);
    if !reduced {
        return loader;
    }
    let pulse = rune::Cycle {
        period: 1.4,
        phase: 0.0,
        stops: &[(0.0, 0.35), (0.5, 1.0), (1.0, 0.35)],
        still: 1.0,
        fps: 30.0,
    };
    loader.looping(rune::LoopSpec::cycle(pulse).essential(true))
}

const FOOTER_PAD: f32 = 6.0;
const BAR_HEIGHT: f32 = 52.0;
pub(crate) const FOOTER_HEIGHT: f32 = BAR_HEIGHT + 2.0 * FOOTER_PAD;
// Outer margin, highlight inset and avatar padding keep the face on the rail axis.
const PROFILE_PAD: f32 = 4.0;
const PROFILE_FACE: f32 = 32.0;
const _: () = assert!(3.0 * PROFILE_PAD + PROFILE_FACE / 2.0 == crate::spaces::WIDTH / 2.0);

/// The sidebar's list and header. The shell places the footer under
/// both lists when the separate team rail is visible.
pub fn view(s: &Teams, t: &Look) -> El {
    let model = s.m.read();
    // A team's space is headed by its name; your own by Search.
    // Activity only replaces that list when there are unread conversations.
    let team = model.sidebar.shown_team(&model.prefs);
    let home = team.is_none();
    // The calendar's month and agenda are your own space's.
    let agenda = home.then(|| crate::calendar::agenda::view(s, t)).flatten();
    let empty = model.sidebar.is_empty();
    let first_loading = empty && model.sync.updates.cold_due.is_none();
    let body = if let Some(agenda) = agenda {
        agenda
    } else if empty && !s.svc.online() {
        col().key("sidebar-note").w_full().grow(1.0).px(8.0).py(12.0).child(
            anomaly_rune_ui::Callout::warning("sidebar-cache", "No cached chats to show")
                .description("The sidebar.json file is missing or unreadable. Open the live app to refresh it.")
                .build(t.paint()),
        )
    } else if first_loading {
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
        .child(filter_row(s, t, first_loading))
        .children(team.filter(|_| !matches!(model.sidebar.rows.first(), Some(teams_model::SideRow::Section { key, .. }) if key == "__drafts"))
            .map(|_| caption("sidebar-channels", "CHANNELS", t)))
        .children(home.then(|| crate::calendar::toolbar::mini_month(s, t)).flatten())
        // What is waiting on you, while something is, over your own list.
        .children(crate::activity::waiting(s, t))
        .child(body)
        .children(crate::activity::stack(s, t))
}

/// A section heading in capitals at the rows' text edge.
pub(crate) fn caption(key: &'static str, label: &'static str, t: &Look) -> El {
    text(label).key(key).font(TextStyle::new(11.0, 600.0).tracking(0.7)).color(t.sidebar_muted).px(PANE_PAD + 8.0).pt(6.0).pb(4.0)
}

/// The list's place in a window that is online and has no list yet (a
/// first start, or a cache that didn't parse): that the chats are on
/// their way, or that they didn't come and are asked for again (the notice
/// has the reason). Left empty, it was a black column over the foot's
/// avatar for the five seconds the first list took (Augie, 2026-12-09).
fn first_load(s: &Teams, on_its_way: bool, t: &Look) -> El {
    let mut area = col()
        .key("sidebar-first-load")
        .w_full()
        .grow(1.0)
        .px(16.0)
        .gap(10.0)
        .items_center()
        .justify_center();
    if on_its_way {
        area = area.child(loader(s, "sidebar-first-loader", 16.0, t).label("Loading your chats"));
    } else {
        area = area.child(text("Your chats didn't load. Trying again shortly.").key("sidebar-first-load-note").font(look::NOTE).color(t.tertiary).wrap());
    }
    area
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
fn filter_row(s: &Teams, t: &Look, first_loading: bool) -> El {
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
    if !shell.filter.text.is_empty() {
        field = field.clear_button().on_action(|s: &mut Teams, _| s.clear_filter());
    } else if !shell.filter.focused {
        field = field.trailing(t.hint("search-hint", &s.shortcut_caps(Command::SidebarSearch)));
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
        .children((s.updates_loading() && !first_loading).then(|| loader(s, "sidebar-loading", 13.0, t)))
        .child(new_chat)
}

fn field_kit(t: &Look) -> rune_kit::Kit {
    let mut k = t.kit.clone();
    (k.c.text_base, k.c.text_faint) = (t.sidebar_text, t.sidebar_muted);
    k.c.icon_muted = t.sidebar_muted.alpha(t.sidebar_muted.a * 0.85);
    k
}

/// Whether the footer's Activity bell carries its unread/alert dot.
/// Short-circuits without collecting or sorting `unread_chats` on every frame.
fn has_activity_dot(model: &Model, recent_shown: usize) -> bool {
    if model.reminders.alerts.ringing_count() > 0
        || model.activity.rows.iter().any(|a| !a.read)
        || model.activity.followed.iter().any(|f| f.unread)
    {
        return true;
    }
    let sidebar = &model.sidebar;
    let prefs = &model.prefs;
    let has_mutes = !prefs.mutes.is_empty();
    let now = if has_mutes { chrono::Utc::now().timestamp() } else { 0 };
    let any_team_muted = has_mutes && prefs.mutes.keys().any(|k| k.starts_with("team:"));
    let team_muted = |team: &str| any_team_muted && prefs.muted_at(&crate::prefs::Prefs::team_key(team), now);
    let chat_muted = |id: &str| {
        has_mutes
            && (prefs.muted_at(id, now)
                || (any_team_muted && sidebar.team_of(id).is_some_and(team_muted)))
    };
    let channel_muted = |id: &str| has_mutes && prefs.muted_at(id, now);
    let tree = teams_model::sidebar::SidebarTree {
        folders: &sidebar.folders,
        recent: &sidebar.recent,
        teams: &sidebar.teams,
        expanded: &sidebar.expanded,
        recent_shown,
        filter: "",
    };
    tree.has_unread_chat(&chat_muted, &channel_muted, &team_muted)
}

pub(crate) fn footer(s: &Teams, t: &Look, width: f32) -> El {
    let model = s.m.read();
    let me = &model.me;
    let picture = model.media.picture(&crate::media::Pic::Avatar(me.id.clone()));
    let availability = model.people.mine.as_deref();
    let status = crate::people::label(availability);
    let multi = model.accounts.has_multiple();
    let other_unread = model.accounts.other_unread();
    let active_org = multi.then(|| model.accounts.active().map(|a| t.shown(&a.org))).flatten();
    let other_badge = (other_unread > 0).then(|| {
        let count = if other_unread > 99 { "99+".to_owned() } else { other_unread.to_string() };
        let fill = t.accent.alpha(1.0);
        let badge = rune_kit::Badge::new(count)
            .colors(fill, crate::chrome::ink_on(&t.kit, fill), None)
            .build(&t.kit)
            .key("me-other-unread")
            .a11y_hidden()
            .h(15.0)
            .radius(7.5)
            .border(1.5, t.raised);
        let badge = if other_unread < 10 { badge.w(15.0).px(0.0) } else { badge.px(3.5) };
        badge.pin(None, Some(-4.0), Some(-4.0), None)
    });
    let face = el().key("me-face").size(PROFILE_FACE, PROFILE_FACE)
        .child(avatar::person(&me.name, &me.id, picture.as_ref(), PROFILE_FACE))
        .children(other_badge)
        .child(if availability == Some("OutOfOffice") {
            crate::people::badge(availability, 11.0, t.raised, t)
        } else {
            el().size(11.0, 11.0).radius(5.5).fill(crate::people::color(availability, t)).border(2.0, t.raised)
        }.key("me-presence").pin(None, None, Some(0.0), Some(-2.0)));
    let name = t.name(&me.name);
    let subtitle = match (active_org.as_deref(), status != "Unknown") {
        (Some(org), _) => Some(org.to_owned()),
        (None, true) => Some(status.to_owned()),
        (None, false) => None,
    };
    let availability = subtitle.map(|line| text(line).font(look::AGE).color(t.tertiary).truncate());
    let mut a11y_label = format!("{}, {status}", t.shown(&me.name));
    if let Some(org) = &active_org {
        a11y_label.push_str(&format!(", {org}"));
    }
    if other_unread > 0 {
        a11y_label.push_str(&format!(", {other_unread} unread in other accounts"));
    }
    let profile = Button::new(a11y_label)
        .variant(ButtonVariant::Ghost)
        .expanded(s.ui.layers.presence_menu.is_some())
        .help(if multi { "Status and accounts" } else { "Your status" })
        .leading(face.shrink_by(0.0))
        .label_with(move |font, ink| col().grow(1.0).min_w(0.0).child(name.font(font).color(ink).truncate()).children(availability))
        .on_press(|s: &mut Teams| s.open_presence_menu())
        .build(&t.kit)
        .key("me-avatar").grow(1.0).min_w(0.0).h_full().px(PROFILE_PAD).gap(10.0).focusable(false);
    // Size for five actions even when there are four. A staged update takes
    // space from the profile label, leaving every navigation target in place.
    let side = if width >= 316.0 { 32.0 } else if width >= 268.0 { 28.0 } else { 24.0 };
    let button = |glyph, name: &str, command: Option<Command>, on| {
        icon_button(glyph, name, command.and_then(|cmd| s.shortcut_label(cmd)), on).side(side)
    };
    let nav = |key: &'static str, glyph, name: &str, command, view| {
        button(glyph, name, command, s.ui.shell.view == view)
            .on_press(move |s: &mut Teams, tx: &mut Tx| {
                tx.instant();
                s.view_button(view);
            })
            .build(&t.kit).key(key)
    };
    let dot_inset = side / 2.0 - 10.0;
    let bell = nav("open-activity", &icons::component::BELL, "Activity", Some(Command::ViewActivity), AppView::Activity)
        .children(has_activity_dot(&model, s.ui.recent_shown).then(|| {
            el().key("activity-dot").size(8.0, 8.0).radius(4.0).fill(t.accent).border(2.0, t.raised)
                .pin(None, Some(dot_inset), Some(dot_inset), None)
        }));
    let calendar = nav("act-calendar", &icons::component::CALENDAR, "Calendar", Some(Command::ViewCalendar), AppView::Calendar);
    let recordings = nav("act-recordings", &icons::RECORDINGS, "Recordings", None, AppView::Recordings);
    let settings = button(&icons::component::SETTINGS, "Settings", Some(Command::SettingsOpen), false)
        .on_press(|s: &mut Teams, tx: &mut Tx| {
            tx.instant();
            s.open_settings();
        })
        .build(&t.kit).key("open-settings");
    let bar = row().key("account-bar").w_full().h(BAR_HEIGHT).shrink_by(0.0).padding(PROFILE_PAD).gap(2.0).items_center()
        .fill(t.raised).radius(t.kit.radius.lg).outline(1.0, -1.0, t.kit.c.border_muted)
        .child(profile);
    #[cfg(all(feature = "desktop-launch", not(feature = "canary")))]
    let bar = bar.children(crate::updates::sidebar(s, t, side));
    let bar = bar.child(bell).child(calendar).child(recordings).child(settings);
    col().key("sidebar-footer").shrink_by(0.0).px(PROFILE_PAD).py(FOOTER_PAD).child(bar)
}

#[cfg(test)]
mod tests {
    use super::has_activity_dot;
    use crate::prefs::Prefs;
    use crate::testing;

    #[test]
    fn activity_dot_matches_unread_badge_and_ringing_count() {
        let mut s = testing::with_activity();
        let check = |s: &crate::state::Teams| {
            let expected = s.unread_badge_count() > 0 || s.ringing_alert_count() > 0;
            let got = has_activity_dot(&s.m.read(), s.ui.recent_shown);
            assert_eq!(got, expected);
            got
        };
        assert!(check(&s));

        // Clear activity rows and followed threads so only unread chats remain.
        {
            let mut m = s.m.write();
            for a in &mut m.activity.rows {
                a.read = true;
            }
            for f in &mut m.activity.followed {
                f.unread = false;
            }
        }
        assert!(check(&s));

        // Mark all chats read, leave one channel unread, then mute its team locally.
        let team_id = {
            let mut m = s.m.write();
            let sidebar = &mut m.sidebar;
            for c in sidebar.folders.iter_mut().flat_map(|f| f.chats.iter_mut()).chain(sidebar.recent.iter_mut()) {
                c.unread = false;
            }
            for c in m.sidebar.teams.iter_mut().flat_map(|t| t.channels.iter_mut()) {
                c.unread = false;
            }
            let team = &mut m.sidebar.teams[0];
            team.channels[0].unread = true;
            team.channels[0].muted = false;
            team.id.clone()
        };
        assert!(check(&s));

        s.m.write().prefs.mutes.insert(Prefs::team_key(&team_id), None);
        assert!(!check(&s));

        // Removing the local team mute brings the dot back.
        s.m.write().prefs.mutes.clear();
        assert!(check(&s));

        // All caught up -> dot clears.
        for c in s.m.write().sidebar.teams.iter_mut().flat_map(|t| t.channels.iter_mut()) {
            c.unread = false;
        }
        assert!(!check(&s));
    }
}
