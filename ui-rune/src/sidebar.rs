//! The sidebar as the GPUI app draws it (`src/ui/sidebar.rs`): the header
//! (the fold button and "Teams"), the filter field with New chat beside
//! it, the Calendar row with the Activity bell (its dot when anything is
//! unread or a meeting's reminder rings), the calendar's month under it
//! while the calendar shows, Recordings, the list of chats and teams
//! ([`crate::sidebar_rows`]), the stack of meetings due and unread
//! activity (`crate::activity::stack`), and the footer (Settings and my
//! avatar, which opens my presence's menu). New chat opens the palette on
//! people; Settings opens the settings page (`crate::settings`). Its
//! buttons and rows darken while pressed, as the GPUI app's dim.

use rune::{Cursor, El, Tx, col, el, icon, row, text, text_input};
use teams_model::AppView;

use crate::avatar;
use crate::icons;
use crate::look::{self, Look};
use crate::sidebar_rows;
use crate::state::Teams;

pub fn view(s: &Teams, t: &Look) -> El {
    let header = row()
        .key("sidebar-header")
        .w_full()
        .h(44.0)
        .px(12.0)
        .gap(8.0)
        .items_center()
        .child(glyph_button("collapse-sidebar", &icons::component::PANEL_LEFT, 16.0, t.tertiary, false, t).on_press_tx(|s: &mut Teams, tx: &mut Tx| s.set_sidebar_collapsed(true, tx)))
        .child(
            row()
                .grow(1.0)
                .h_full()
                .items_center()
                .window_drag()
                .child(text("Teams").font(look::TITLE).color(t.text))
                // The GPUI app's 13 pt spinner while the chat list loads.
                .children(s.updates_loading().then(|| crate::motion::spinner(s, "sidebar-loading", 13.0, t.tertiary).ml(8.0))),
        );
    // Offline with nothing cached there is nothing to wait for, so the
    // note says why the list is empty; online the list stays empty under
    // the header's spinner until `/updates` fills it, as the GPUI app's.
    let body = if s.m.read().sidebar.is_empty() && !s.svc.online() {
        col().key("sidebar-note").w_full().grow(1.0).px(18.0).py(12.0).child(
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
    let content = col()
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .child(header)
        .child(filter_row(s, t))
        .child(nav_row(s, t))
        .children(crate::calendar::toolbar::mini_month(s, t))
        .child(recordings_row(s, t))
        .child(body)
        .children(crate::activity::stack(s, t))
        .child(footer(s, t));
    // The hairline along its right edge is inside its width, as the GPUI
    // app's border is.
    // Its surface and grain are the slot's around it (`view::root`).
    row().key("sidebar-pane").w(s.ui.shell.sidebar_w).h_full().child(content).child(el().w(1.0).h_full().fill(t.sidebar_border))
}

/// The filter field, its clear button while it filters, and New chat.
fn filter_row(s: &Teams, t: &Look) -> El {
    let shell = &s.ui.shell;
    let field = text_input(&shell.filter, look::LABEL)
        .key("sidebar-filter")
        .single_line()
        // Where the GPUI app's input starts its text, inside its padding.
        .pl(10.0)
        .grow(1.0)
        .min_w(0.0)
        .color(t.text)
        .placeholder("Search", t.secondary)
        .caret(t.text, t.selection)
        .on_edit(|s: &mut Teams| &mut s.ui.shell.filter)
        .on_input_change(|s: &mut Teams, _| s.filter_changed())
        .on_input_key(|s: &mut Teams, ev, tx| s.filter_key(ev, tx))
        .on_submit(|s: &mut Teams, tx| s.open_filter_match(tx))
        .on_secondary_press(|s: &mut Teams, p, _| s.open_field_menu(crate::menus::field::Field::Filter, (p.x, p.y)));
    let clearing = s.filter_highlight().is_some() || !shell.filter.text.is_empty();
    let clear = clearing.then(|| {
        col()
            .key("sidebar-filter-clear")
            .size(18.0, 18.0)
            .radius(5.0)
            .center()
            .hover(t.overlay)
            .cursor(Cursor::Pointer)
            .child(icon(&icons::X, 11.0).color(t.tertiary))
            .on_press(|s: &mut Teams| s.clear_filter())
    });
    let search = row()
        .key("act-search")
        .grow(1.0)
        .min_w(0.0)
        .h(30.0)
        .px(8.0)
        .gap(8.0)
        .items_center()
        .radius(7.0)
        .hover(t.sidebar_item)
        .child(icon(&icons::component::SEARCH, 15.0).color(t.tertiary))
        .child(field)
        .children(clear);
    let new_chat = glyph_button("act-new", &icons::SQUARE_PEN, 15.0, t.secondary, false, t).on_press(|s: &mut Teams| s.open_new_chat());
    row().w_full().px(10.0).pb(6.0).gap(4.0).items_center().child(search).child(new_chat)
}

/// Calendar, with the Activity bell at the row's end.
fn nav_row(s: &Teams, t: &Look) -> El {
    let view = s.ui.shell.view;
    let calendar = nav_item("act-calendar", &icons::component::CALENDAR, "Calendar", view == AppView::Calendar, t)
        .on_press(|s: &mut Teams| s.view_button(AppView::Calendar));
    let mut bell = glyph_button("open-activity", &icons::component::BELL, 16.0, t.secondary, view == AppView::Activity, t)
        .on_press(|s: &mut Teams| s.view_button(AppView::Activity));
    // The dot the launcher's icon carries, on the bell: something a tab
    // lists, or a meeting card in the stack (a snoozed one is out of
    // sight, so out of the dot).
    if s.unread_badge_count() > 0 || s.ringing_alert_count() > 0 {
        bell = bell.child(col().key("activity-dot").size(8.0, 8.0).radius(4.0).fill(t.accent).border(1.0, t.sidebar).pin(None, Some(3.0), Some(3.0), None));
    }
    row().w_full().px(10.0).pb(4.0).gap(4.0).items_center().child(calendar).child(bell)
}

/// Recordings, under the calendar: the calls kept on this computer.
fn recordings_row(s: &Teams, t: &Look) -> El {
    let recordings = nav_item("act-recordings", &icons::VIDEO, "Recordings", s.ui.shell.view == AppView::Recordings, t)
        .on_press(|s: &mut Teams| s.view_button(AppView::Recordings));
    row().w_full().px(10.0).pb(4.0).child(recordings)
}

/// A nav row: an icon and a label, tinted while its view shows.
fn nav_item(key: &str, glyph: &'static rune::Icon, label: &str, on: bool, t: &Look) -> El {
    let item = row()
        .key(key)
        .grow(1.0)
        .min_w(0.0)
        .h(30.0)
        .px(8.0)
        .gap(8.0)
        .items_center()
        .radius(7.0)
        .hover(t.sidebar_item)
        .press(t.overlay_strong)
        .cursor(Cursor::Pointer)
        .child(icon(glyph, 15.0).color(t.secondary))
        .child(text(label).font(look::LABEL).color(t.secondary));
    if on { item.fill(t.sidebar_item) } else { item }
}

/// A 26 pt square icon button: one rhythm from the header to the footer.
pub fn glyph_button(key: &str, glyph: &'static rune::Icon, size: f32, tint: rune::Color, on: bool, t: &Look) -> El {
    let button = col()
        .key(key)
        .size(26.0, 26.0)
        .radius(6.0)
        .center()
        .hover(t.overlay)
        .press(t.overlay_strong)
        .cursor(Cursor::Pointer)
        .child(icon(glyph, size).color(tint));
    if on { button.fill(t.sidebar_item) } else { button }
}

/// Settings, and my avatar with its presence dot (the ghost colour until
/// presence is read).
fn footer(s: &Teams, t: &Look) -> El {
    let me = &s.m.read().me;
    let picture = s.m.read().media.picture(&crate::media::Pic::Avatar(me.id.clone()));
    let dot = crate::people::color(s.m.read().people.mine.as_deref(), t);
    let face = el()
        .key("me-avatar")
        .size(24.0, 24.0)
        .cursor(Cursor::Pointer)
        .on_press(|s: &mut Teams| s.open_presence_menu())
        .child(avatar::person(&me.name, &me.id, picture.as_ref(), 24.0))
        .child(col().key("me-presence").size(10.0, 10.0).radius(5.0).fill(dot).border(2.0, t.canvas).pin(None, None, Some(-2.0), Some(-2.0)));
    let settings = glyph_button("open-settings", &icons::component::SETTINGS, 16.0, t.tertiary, false, t).on_press_tx(|s: &mut Teams, tx: &mut Tx| {
        // The page takes the window at once, as the GPUI app's does.
        tx.instant();
        s.open_settings();
    });
    // 44 points with the hairline above, as the GPUI app's bordered row.
    let bar = row().w_full().h(43.0).px(12.0).gap(4.0).items_center().child(settings).child(el().grow(1.0)).child(face);
    col().key("sidebar-footer").w_full().child(el().w_full().h(1.0).fill(t.sidebar_border)).child(bar)
}
