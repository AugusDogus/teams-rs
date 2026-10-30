//! The main pane's top bar, as the GPUI app's (`render_topbar` and
//! `render_header_extra` in `src/ui/app/shell.rs`): the button that brings
//! a folded sidebar back, the title (the open chat's, or the view's; the
//! calendar's after its Today and arrows, its views, New and Calendars at
//! the bar's right past the space that moves the window), and
//! beside a chat's title what the GPUI app has there: a person's presence
//! (its dot and label) with Call and Add people, a channel's Files, a
//! group's member count, which opens its members, and Add people, which
//! opens the palette on a new group; a channel's Files opens its Files tab
//! (`files.rs`). Call calls the person (its pre-join screen, `call/`); a
//! meeting chat whose call is running has its clock, the faces of who is
//! in it and their count (the peek's, `call::sync_meeting_peek`) and Join
//! beside the member count. The window's own buttons are the system
//! frame's.

use rune::{Cursor, El, Tx, col, el, icon, row, text};
use teams_model::{AppView, ChatVm};

use crate::icons;
use crate::look::{self, Look};
use crate::sidebar::glyph_button;
use crate::state::{Pane, Teams};

/// The bar over the main pane. Kit overlays its controls build go into
/// `floating`, mounted over the window (`chrome`).
pub fn view(s: &Teams, t: &Look, floating: &mut Vec<El>) -> El {
    let shell = &s.ui.shell;
    let model = s.m.read();
    let chat = match shell.view {
        AppView::Chat => model.panes[Pane::Main.ix()].conv.as_ref(),
        _ => None,
    };
    let title = match shell.view {
        AppView::Chat => chat.map(|c| c.title.clone()).unwrap_or_default(),
        AppView::Activity => "Activity".to_owned(),
        AppView::Calendar => s.ui.cal.view.title(s.ui.cal.anchor),
        AppView::Recordings => "Recordings".to_owned(),
    };
    // A chat's title is a name like any other in streamer mode.
    let title = match shell.view {
        AppView::Chat => t.name(&title),
        _ => text(title),
    };
    let title = title.key("chat-title").font(look::HEADING).color(t.text);
    // The calendar's title keeps its width between its date controls and
    // the space that moves the window.
    let calendar = shell.view == AppView::Calendar;
    let (title, extra) = match shell.view {
        AppView::Calendar => (title, None),
        _ => (title.truncate().shrink(), chat.and_then(|c| model.sidebar.find(&c.id)).and_then(|c| beside_title(s, c, t))),
    };
    let (lead, trail) = if calendar { (Some(crate::calendar::toolbar::lead(t)), Some(crate::calendar::toolbar::trail(s, t, floating))) } else { (None, None) };
    // A load the reader waits on that has run past the delay: the GPUI
    // app's 14 pt spinner after the title and what is beside it.
    let loading = (shell.view == AppView::Chat && s.conv_loading(Pane::Main)).then(|| crate::motion::spinner(s, "header-loading", 14.0, t.tertiary).ml(10.0));
    let heading = row().grow(1.0).min_w(0.0).h_full().items_center().window_drag().child(title).children(extra).children(loading);
    let expand = shell.collapsed.then(|| {
        glyph_button("expand-sidebar", &icons::component::PANEL_LEFT, 16.0, t.tertiary, false, t)
            .on_press_tx(|s: &mut Teams, tx: &mut Tx| s.set_sidebar_collapsed(false, tx))
    });
    // 44 points with the hairline under it, as the GPUI app's bordered bar.
    let bar = row().w_full().h(43.0).px(16.0).gap(8.0).items_center().children(expand).children(lead).child(heading).children(trail).children(crate::activity::tabs(s, t));
    col().key("topbar").w_full().child(bar).child(el().w_full().h(1.0).fill(t.border))
}

/// What the GPUI app shows beside a chat's title: nothing for the notes
/// chat, a person's presence and buttons, a channel's Files, a group's
/// member count.
fn beside_title(s: &Teams, chat: &ChatVm, t: &Look) -> Option<El> {
    let model = s.m.read();
    if chat.user_id.as_deref().is_some_and(|u| !model.me.id.is_empty() && u == model.me.id) {
        return None;
    }
    if let Some(id) = &chat.user_id {
        let availability = model.people.of(id);
        let presence = row()
            .key("dm-presence")
            .gap(6.0)
            .items_center()
            .child(col().size(8.0, 8.0).radius(4.0).fill(crate::people::color(availability, t)))
            .child(text(crate::people::label(availability)).key("dm-presence-label").font(look::SMALL).color(t.tertiary));
        let (person, name) = (id.clone(), chat.title.clone());
        let call = small_button("dm-call-btn", &icons::PHONE, t).ml(6.0).on_press(move |s: &mut Teams| s.start_direct_call(&person, Some(name.clone())));
        let conv = chat.id.clone();
        let add = small_button("dm-add-people-btn", &icons::USERS, t).help("Add people").on_press(move |s: &mut Teams| s.open_add_people(&conv));
        return Some(row().ml(10.0).gap(6.0).items_center().child(presence).child(call).child(add));
    }
    if chat.group_id.is_some() && model.sidebar.team_of(&chat.id).is_some() {
        let files = labelled("channel-files-btn", &icons::FILE, 13.0, "Files".to_owned(), t).on_press(|s: &mut Teams| s.toggle_channel_files());
        return Some(if s.ui.files.is_some() { files.fill(t.sidebar_item) } else { files });
    }
    if chat.member_ids.len() < 2 {
        return None;
    }
    let members = labelled("members-count", &icons::USERS, 14.0, format!("{}", chat.member_ids.len() + 1), t).on_press(|s: &mut Teams| s.open_members_menu(Pane::Main));
    // A meeting chat whose call is running: how long it's been on, who is
    // in it (the first two faces and the count, from the peek, as the
    // official header shows) and a Join (the pre-join screen, not the
    // call itself).
    let join = model.call.live_meeting.as_ref().and(chat.meeting_join_url.clone()).map(|url| {
        let clock = text(model.call.meeting_clock.get().to_string()).key("meeting-clock").font(look::SMALL).color(t.tertiary).min_w(52.0).live_text(&model.call.meeting_clock);
        let in_call = &model.call.meeting_roster;
        let faces = row().key("meeting-faces").items_center().children(in_call.iter().take(2).enumerate().map(|(i, p)| {
            let id = p.user_id().unwrap_or(&p.id);
            let picture = p.user_id().and_then(|u| model.media.picture(&crate::media::Pic::Avatar(u.to_owned())));
            let face = crate::avatar::person(&p.name, id, picture.as_ref(), 24.0);
            if i > 0 { face.ml(-8.0) } else { face }
        }));
        let people = (!in_call.is_empty()).then(|| row().gap(8.0).items_center().child(faces).child(text(in_call.len().to_string()).key("meeting-count").font(look::SMALL).color(t.tertiary)));
        let join = row()
            .key("join-meeting")
            .px(12.0)
            .h(26.0)
            .radius(7.0)
            .items_center()
            .fill(t.accent)
            .cursor(Cursor::Pointer)
            .child(text("Join").font(look::LABEL_STRONG).color(rune::Color::WHITE))
            .on_press(move |s: &mut Teams| s.start_live_call(&url));
        row().ml(10.0).gap(8.0).items_center().child(clock).children(people).child(join)
    });
    Some(row().items_center().children(join).child(members))
}

/// A 24 pt icon button.
fn small_button(key: &str, glyph: &'static rune::Icon, t: &Look) -> El {
    col().key(key).size(24.0, 24.0).radius(6.0).center().hover(t.overlay).cursor(Cursor::Pointer).child(icon(glyph, 13.0).color(t.tertiary))
}

/// A 24 pt pill of an icon and a short label.
fn labelled(key: &str, glyph: &'static rune::Icon, size: f32, label: String, t: &Look) -> El {
    row()
        .key(key)
        .ml(10.0)
        .h(24.0)
        .px(8.0)
        .gap(5.0)
        .items_center()
        .radius(6.0)
        .hover(t.overlay)
        .cursor(Cursor::Pointer)
        .child(icon(glyph, size).color(t.tertiary))
        .child(text(label).font(look::SMALL).color(t.tertiary))
}
