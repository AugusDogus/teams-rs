//! The main card's top bar, as the GPUI app's (`render_topbar` and
//! `render_header_extra` in `src/ui/app/shell.rs`), as rune-kit's
//! `Toolbar` in `SplitView`'s band: the title (the open chat's, or the
//! view's; the calendar's after its Today and arrows, its views, New and
//! Calendars at the band's right past the space that moves the window;
//! Activity's tabs mid-band and Mark all as read at its right), and
//! beside a chat's title what the GPUI app has there: a person's presence
//! (its dot and label) with Call and Add people, a channel's Files, a
//! group's member count, which opens its members, and Add people, which
//! opens the palette on a new group; a channel's Files opens its Files tab
//! (`files.rs`). Call calls the person (its pre-join screen, `call/`); a
//! meeting chat whose call is running has its clock, the faces of who is
//! in it and their count (the peek's, `call::sync_meeting_peek`) and Join
//! beside the member count. The sidebar toggle leads the band and the
//! window controls trail it.

use rune::{Cx, El, el, row, text};
use rune_kit::shell::Toolbar;
use rune_kit::{Button, ButtonVariant, ControlSize};
use teams_model::{AppView, ChatVm};

use crate::icons;
use crate::look::{self, Look};
use crate::sidebar::icon_button;
use crate::state::{Pane, Teams};

/// The band over the main card. Kit overlays its controls build go into
/// `floating`, mounted over the window (`chrome`).
pub fn view(s: &Teams, t: &Look, width: f32, cx: &Cx<Teams>, floating: &mut Vec<El>) -> Toolbar {
    let shell = &s.ui.shell;
    let model = s.m.read();
    let chat = match shell.view {
        AppView::Chat => model.panes[Pane::Main.ix()].conv.as_ref(),
        _ => None,
    };
    let title = match shell.view {
        AppView::Chat => chat.map_or_else(|| "Select a chat".to_owned(), |c| c.title.clone()),
        AppView::Activity => "All activity".to_owned(),
        AppView::Calendar => {
            let title = s.ui.cal.view.title(s.ui.cal.anchor);
            let year = s.ui.cal.today().format("%Y").to_string();
            if width < 860.0 {
                title.strip_suffix(&format!(", {year}")).or_else(|| title.strip_suffix(&format!(" {year}")))
                    .unwrap_or(&title).to_owned()
            } else {
                title
            }
        }
        AppView::Recordings => "Recordings".to_owned(),
    };
    // A chat's title is a name like any other in streamer mode.
    let title = match shell.view {
        AppView::Chat if chat.is_some() => t.name(&title),
        _ => text(title),
    };
    let title = title.key("chat-title").font(rune::TextStyle::new(16.0, 600.0)).color(t.text);
    let collapsed = shell.collapsed();
    let label = if collapsed { "Show sidebar" } else { "Hide sidebar" };
    let shortcut = if cfg!(target_os = "macos") { "⇧⌘B" } else { "Ctrl+Shift+B" };
    let toggle = icon_button(&icons::component::PANEL_LEFT, label, Some(shortcut.to_owned()), false)
        .on_press_tx(move |s: &mut Teams, tx| s.set_sidebar_collapsed(!collapsed, tx))
        .build(&t.kit).key("sidebar-toggle").size(26.0, 26.0);
    let bar = Toolbar::new().leading(toggle);
    let bar = match shell.view {
        #[cfg(feature = "calls")]
        AppView::Recordings if s.ui.recordings.open.is_none() => bar.leading(title).trailing(crate::recordings::layout_switch(s, t)),
        // The calendar's title keeps its width between its date controls
        // and the space that moves the window.
        AppView::Calendar => {
            let title = row().key("cal-title").gap(6.0).items_center().min_w(0.0).shrink()
                .role("button").label("Toggle calendar agenda").child(title.truncate().shrink())
                .children((width >= 860.0).then(|| rune::icon(&icons::component::CHEVRON_DOWN, 14.0).color(t.tertiary)))
                .on_press(|s: &mut Teams| s.toggle_calendar_agenda());
            bar.leading(crate::calendar::toolbar::lead(t)).leading(title)
                .trailing(crate::calendar::toolbar::trail(s, t, width, floating))
        }
        AppView::Activity => {
            let bar = bar.leading(title.truncate().shrink());
            let bar = match crate::activity::tabs(s, t) {
                Some(tabs) => bar.center(tabs),
                None => bar,
            };
            match crate::activity::mark_all(s, t) {
                Some(mark) => bar.trailing(mark),
                None => bar,
            }
        }
        _ => {
            let chat = chat.and_then(|c| model.sidebar.find(&c.id));
            let identity = chat.map(|chat| {
                model.sidebar.teams.iter().find(|team| team.channels.iter().any(|channel| channel.id == chat.id))
                    .map_or_else(|| crate::avatar::Face::of(chat, &model.media).el(24.0), |team| {
                        row().gap(8.0).items_center().child(t.name(&team.name).font(look::LABEL).color(t.secondary))
                            .child(text("/").font(look::LABEL).color(t.tertiary))
                    })
            });
            let extra = chat.and_then(|c| beside_title(s, c, t));
            // A load the reader waits on that has run past the delay: the
            // GPUI app's 14 pt spinner after the title and what is beside
            // it.
            let loading = (shell.view == AppView::Chat && s.conv_loading(Pane::Main)).then(|| crate::sidebar::loader(s, "header-loading", 14.0, t).ml(6.0));
            let heading = row().key("heading").min_w(0.0).shrink().items_center().ml(4.0).gap(8.0)
                .children(identity).child(title.truncate().shrink()).children(extra).children(loading);
            bar.leading(heading)
        }
    };
    if let Some(controls) = crate::window_frame::buttons(cx, t) {
        bar.trailing(el().size(1.0, 16.0).mx(6.0).fill(t.border)).trailing(controls)
    } else {
        bar
    }
}

/// A ghost text button with an icon, 24 points: the kit's, muted, lit
/// while `on` (its panel or tab open).
fn pill(label: &str, glyph: &'static rune::Icon, on: bool) -> Button {
    Button::new(label).icon(glyph).variant(ButtonVariant::GhostMuted).control_size(ControlSize::Regular).expanded(on)
}

/// What the GPUI app shows beside a chat's title: nothing for the notes
/// chat, a person's presence and buttons, a channel's Files, a group's
/// member count.
fn beside_title(s: &Teams, chat: &ChatVm, t: &Look) -> Option<El> {
    let model = s.m.read();
    let k = &t.kit;
    if chat.user_id.as_deref().is_some_and(|u| !model.me.id.is_empty() && u == model.me.id) {
        return None;
    }
    if let Some(id) = &chat.user_id {
        let availability = model.people.of(id);
        // Nothing where it isn't known: no "Unknown" as if it were a
        // state (the GPUI app's header).
        let known = crate::people::label(availability) != "Unknown";
        let mut presence = row().key("dm-presence").gap(6.0).items_center();
        if known {
            presence = presence
                .child(rune::el().size(8.0, 8.0).radius(4.0).fill(crate::people::color(availability, t)))
                .child(text(crate::people::label(availability)).key("dm-presence-label").font(look::SMALL).color(t.tertiary));
        }
        let (person, name) = (id.clone(), chat.title.clone());
        // The call's openers keep the keyboard where it was: the pre-join
        // screen gives it back to what had it, and Space on a focused Call
        // would open it again.
        let call = crate::chrome::keeps_focus(icon_button(&icons::PHONE, "Call", None, false).on_press(move |s: &mut Teams| s.start_direct_call(&person, Some(name.clone()))).build(k).key("dm-call-btn").ml(6.0));
        let conv = chat.id.clone();
        let add = icon_button(&icons::USERS, "Add people", None, false).on_press(move |s: &mut Teams| s.open_add_people(&conv)).build(k).key("dm-add-people-btn");
        return Some(row().ml(10.0).gap(2.0).items_center().child(presence).child(call).child(add));
    }
    if chat.group_id.is_some() && model.sidebar.team_of(&chat.id).is_some() {
        let files = pill("Files", &icons::FILE, s.ui.files.is_some()).help("Files").on_press(|s: &mut Teams| s.toggle_channel_files()).build(k).key("channel-files-btn").ml(10.0);
        return Some(files);
    }
    if chat.member_ids.len() < 2 {
        return None;
    }
    // The count is what shows; the button says what it is.
    let count = (chat.member_ids.len() + 1).to_string();
    let members_open = s.ui.layers.members_menu.is_some();
    let members = pill(&format!("{count} members"), &icons::USERS, members_open)
        .help("Members")
        .label_with(move |font, ink| text(count.clone()).key("label").font(font).color(ink))
        .on_press(|s: &mut Teams| s.open_members_menu(Pane::Main))
        .build(k)
        .key("members-count")
        .ml(10.0);
    // A meeting chat whose call is running: how long it's been on, who is
    // in it (the first two faces and the count, from the peek, as the
    // official header shows) and a Join (the pre-join screen, not the
    // call itself).
    let join = model.call.live_meeting.as_ref().and(chat.meeting_join_url.clone()).map(|url| {
        let clock = text(model.call.meeting_clock.get().to_string()).key("meeting-clock").font(look::META).color(t.tertiary).min_w(52.0).live_text(&model.call.meeting_clock);
        let in_call = &model.call.meeting_roster;
        let faces = row().key("meeting-faces").items_center().children(in_call.iter().take(2).enumerate().map(|(i, p)| {
            let id = p.user_id().unwrap_or(&p.id);
            let picture = p.user_id().and_then(|u| model.media.picture(&crate::media::Pic::Avatar(u.to_owned())));
            let face = crate::avatar::person(&p.name, id, picture.as_ref(), 24.0);
            if i > 0 { face.ml(-8.0) } else { face }
        }));
        let people = (!in_call.is_empty()).then(|| row().gap(8.0).items_center().child(faces).child(text(in_call.len().to_string()).key("meeting-count").font(look::META).color(t.tertiary)));
        let join = crate::chrome::keeps_focus(Button::new("Join").variant(ButtonVariant::Submit).control_size(ControlSize::Regular).on_press(move |s: &mut Teams| s.start_live_call(&url)).build(k).key("join-meeting"));
        row().ml(10.0).gap(8.0).items_center().child(clock).children(people).child(join)
    });
    Some(row().items_center().children(join).child(members))
}
