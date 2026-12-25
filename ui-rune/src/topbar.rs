//! The main card's top bar, as the GPUI app's (`render_topbar` and
//! `render_header_extra` in `src/ui/app/shell.rs`), as rune-kit's
//! `Toolbar` in `SplitView`'s band: the title (the open chat's, or the
//! view's; the calendar's after its Today and arrows, its views, New and
//! Calendars at the band's right past the space that moves the window;
//! Activity's tabs mid-band and Mark all as read at its right), and a
//! chat's as the GPUI app's header has them: what it says beside the
//! title, and its actions at the bar's right edge, labelled. A person's
//! presence (its dot and label) by the name, with Call (its pre-join
//! screen, `call/`) and Add people (the palette on a new group) at the
//! edge; a channel's Files (its Files tab, `files.rs`); a group's Call
//! and its members' count, which opens the list beside the messages where
//! there is room (`transcript::members`) and the members menu where there
//! isn't. A meeting's chat says when it next is, has Join from ten minutes
//! before it starts and Meeting details (its event); while its call runs
//! it says "Live" and for how long, Join joins that call, and the faces
//! of who is in it with their number stand in the members' place (the
//! peek's, `call::sync_meeting_peek`). The sidebar toggle leads the band
//! and the window controls trail it.

use rune::{Cx, El, row, text};
use rune_kit::shell::Toolbar;
use anomaly_rune_ui::{Button as Action, ButtonSize, ButtonTone};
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
            if width < crate::calendar::toolbar::WIDE {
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
        .on_press(move |s: &mut Teams, tx: &mut rune::Tx| s.set_sidebar_collapsed(!collapsed, tx))
        .build(&t.kit).key("sidebar-toggle").size(26.0, 26.0);
    let bar = Toolbar::new().leading(toggle);
    let bar = match shell.view {
        #[cfg(any(feature = "calls", target_arch = "wasm32"))]
        AppView::Recordings if !s.recording_is_open() => {
            let bar = bar.leading(title.truncate().shrink());
            if width < crate::recordings::SWITCH_WIDTH { bar } else { bar.trailing(crate::recordings::layout_switch(s, t)) }
        }
        // Keep the full date available even when the visible title is shortened.
        AppView::Calendar => {
            let date = s.ui.cal.view.title(s.ui.cal.anchor);
            let mut button = Button::new(format!("{date}, toggle calendar agenda"))
                .help(date)
                .variant(ButtonVariant::Ghost)
                .expanded(model.prefs.calendar_agenda_open.unwrap_or(false))
                .label_with(move |_, ink| {
                    if width < 500.0 {
                        rune::icon(&icons::component::CHEVRON_DOWN, 12.0).color(ink)
                    } else {
                        title.truncate().min_w(0.0).shrink()
                    }
                })
                .on_press(|s: &mut Teams| s.toggle_calendar_agenda());
            if width >= crate::calendar::toolbar::WIDE {
                button = button.trailing(rune::icon(&icons::component::CHEVRON_DOWN, 14.0).color(t.tertiary));
            }
            bar.leading(crate::calendar::toolbar::lead(t, button, width))
                .trailing(crate::calendar::toolbar::trail(s, t, width, floating))
        }
        AppView::Activity => {
            let bar = bar.leading(title.truncate().shrink());
            match crate::activity::mark_all(s, t) {
                Some(mark) => bar.trailing(mark),
                None => bar,
            }
        }
        _ => {
            let chat = chat.and_then(|c| model.sidebar.find(&c.id));
            let identity = chat.map(|chat| {
                model.sidebar.teams.iter().find(|team| team.channels.iter().any(|channel| channel.id == chat.id))
                    .map_or_else(|| crate::avatar::Face::of(chat, &model).el(24.0), |team| {
                        row().gap(8.0).items_center().child(t.name(&team.name).font(look::LABEL).color(t.secondary))
                            .child(text("/").font(look::LABEL).color(t.tertiary))
                    })
            });
            let Beside { near, far } = chat.map(|c| beside_title(s, c, width, t)).unwrap_or_default();
            // A load the reader waits on that has run past the delay: the
            // GPUI app's 14 pt spinner after the title and what is beside
            // it.
            let loading = (shell.view == AppView::Chat && s.conv_loading(Pane::Main)).then(|| crate::sidebar::loader(s, "header-loading", 14.0, t).ml(6.0));
            // The title keeps its name: it gives way last, after what is
            // said beside it.
            let heading = row().key("heading").min_w(0.0).shrink().items_center().ml(4.0).gap(8.0)
                .children(identity).child(title.truncate().shrink()).children(near).children(loading);
            let bar = bar.leading(heading);
            match far {
                Some(actions) => bar.trailing(actions),
                None => bar,
            }
        }
    };
    let prejoin_here = s.call_drawn_here() && s.m.read().call.call.is_none() && s.m.read().call.prejoin.is_some();
    if !prejoin_here && let Some(controls) = crate::window_frame::buttons(s, cx, t) {
        bar.trailing(rune_kit::Divider::vertical().build(&t.kit).key("window-controls-divider").h(16.0).mx(6.0)).trailing(controls)
    } else {
        bar
    }
}

/// A ghost text button with an icon, 24 points: the kit's, muted, lit
/// while `on` (its panel or tab open).
fn pill(label: &str, glyph: &'static rune::Icon, on: bool) -> Button {
    Button::new(label).icon(glyph).variant(ButtonVariant::GhostMuted).control_size(ControlSize::Regular).expanded(on)
}

/// One of a header's actions: `label` beside its glyph where the bar has
/// room (`labelled`), the glyph alone with the label as its tooltip where
/// it hasn't, so the actions never run over the title or off the bar.
/// Out of the Tab order, a press leaving the keyboard where it was.
fn action(t: &Look, key: &str, label: &str, glyph: &'static rune::Icon, labelled: bool, press: impl Fn(&mut Teams) + 'static) -> El {
    let e = if labelled {
        Action::new(label).icon(glyph).tone(ButtonTone::GhostMuted).size(ButtonSize::Small)
            .help(label).on_press(press).build(t.paint())
    } else {
        icon_button(glyph, label, None, false).on_press(press).build(&t.kit)
    };
    crate::chrome::keeps_focus(e.key(key))
}

/// What a chat's header shows past its title: `near` it, and at the
/// bar's right edge (`far`).
#[derive(Default)]
struct Beside {
    near: Option<El>,
    far: Option<El>,
}

/// The narrowest the main card is with a header's actions labelled:
/// under it they are their glyphs alone (their labels their tooltips).
const LABELLED_FROM: f32 = 640.0;
/// The same for a meeting's chat, whose bar holds more.
const MEETING_LABELLED_FROM: f32 = 820.0;

/// What the GPUI app's header shows for a chat (`render_header_extra`):
/// nothing for the notes chat; a person's presence, and Call and Add
/// people at the edge; a channel's Files; a group's or a meeting's
/// actions and members.
fn beside_title(s: &Teams, chat: &ChatVm, width: f32, t: &Look) -> Beside {
    let model = s.m.read();
    let k = &t.kit;
    if chat.bot_mri.is_some() || chat.user_id.as_deref().is_some_and(|u| !model.me.id.is_empty() && u == model.me.id) {
        return Beside::default();
    }
    let labelled = width >= LABELLED_FROM;
    if let Some(id) = &chat.user_id {
        let availability = model.people.of(id);
        // Nothing where it isn't known: no "Unknown" as if it were a
        // state (the GPUI app's header).
        let known = crate::people::label(availability) != "Unknown";
        let mut presence = row().key("dm-presence").ml(2.0).gap(6.0).items_center().shrink_by(0.0);
        if known {
            presence = presence
                .child(crate::people::dot(availability, 8.0, t))
                .child(text(crate::people::label(availability)).key("dm-presence-label").font(look::SMALL).color(t.tertiary));
        }
        let (person, name) = (id.clone(), chat.title.clone());
        // The call's openers keep the keyboard where it was: the pre-join
        // screen gives it back to what had it, and Space on a focused Call
        // would open it again.
        let call = action(t, "dm-call-btn", "Call", &icons::PHONE, labelled, move |s: &mut Teams| s.start_direct_call(&person, Some(name.clone())));
        let conv = chat.id.clone();
        let add = action(t, "dm-add-people-btn", "Add people", &icons::USERS, labelled, move |s: &mut Teams| s.open_add_people(&conv));
        return Beside { near: Some(presence), far: Some(row().gap(2.0).items_center().child(call).child(add)) };
    }
    if chat.group_id.is_some() && model.sidebar.team_of(&chat.id).is_some() {
        // The channel's actions at the bar's right edge, as a chat's are.
        let files = pill("Files", &icons::FILE, s.ui.files.is_some()).help("Files").on_press(|s: &mut Teams| s.toggle_channel_files()).build(k).key("channel-files-btn");
        return Beside { near: None, far: Some(files) };
    }
    // A meeting has its Join and its details whoever is known to be in it.
    if !chat.is_meeting() && chat.member_ids.len() < 2 {
        return Beside::default();
    }
    let labelled = width >= if chat.is_meeting() { MEETING_LABELLED_FROM } else { LABELLED_FROM };
    let count = chat.member_ids.len() + 1;
    // A meeting chat whose call is running: that it is on and for how
    // long beside its name, and a Join (the pre-join screen, not the call
    // itself); who is in it stands in the members' place.
    let live = model.call.live_meeting.as_ref().and(chat.meeting_join_url.clone());
    let is_live = live.is_some();
    let in_call = &model.call.meeting_roster;
    let compact_live = width < 600.0;
    let status = live.is_some().then(|| {
        let dot = rune::el().size(7.0, 7.0).radius(3.5).fill(t.success);
        if compact_live {
            return dot.key("meeting-live").label("Live meeting").help(format!("Live · {}", model.call.meeting_clock.get()));
        }
        // The clock in the GPUI app's words ("17 min"), a live text: it
        // follows the minute with no view run.
        let clock = text(model.call.meeting_clock.get().to_string()).key("meeting-clock").font(look::SMALL).color(t.secondary).min_w(62.0).live_text(&model.call.meeting_clock);
        row().key("meeting-live").ml(2.0).shrink_by(0.0).gap(6.0).items_center()
            .child(dot)
            .child(text("Live ·").font(look::SMALL).color(t.secondary))
            .child(clock)
    });
    let join_action = || Action::new("Join").tone(ButtonTone::Primary).size(ButtonSize::Small);
    let join_live = live.map(|url| join_action().on_press(move |s: &mut Teams| s.start_live_call(&url)).build(t.paint()).key("join-meeting"));
    // The meeting this chat belongs to, where the calendar has it: its
    // next occurrence, or the one on now; else the last there was.
    let now = s.ui.cal.now;
    let ends_after_now = |e: &teams_model::EventVm| e.end.is_some_and(|end| end.naive_local() > now);
    let details = chat.is_meeting().then(|| {
        let mut of_chat: Vec<&teams_model::EventVm> = model.calendar.events.iter().filter(|e| !e.cancelled && e.chat_id.as_deref() == Some(chat.id.as_str())).collect();
        of_chat.sort_by_key(|e| e.start);
        of_chat.iter().find(|e| ends_after_now(e)).or(of_chat.last()).map(|e| (*e).clone())
    }).flatten();
    // From ten minutes before it starts, the way in is in the header.
    let join = join_live.or_else(|| {
        let e = details.as_ref().filter(|e| e.start.zip(e.end).is_some_and(|(start, end)| now >= start.naive_local() - chrono::Duration::minutes(10) && now < end.naive_local()))?;
        let (url, subject) = (e.join_url.clone()?, e.subject.clone());
        Some(join_action().on_press(move |s: &mut Teams| s.start_call(&url, Some(subject.clone()))).build(t.paint()).key("meeting-join-soon"))
    }).map(crate::chrome::keeps_focus);
    // When it next is, beside its name. Not while its call is running:
    // the clock and Join say that it is on, and the bar's room is its
    // name's. It gives way before the name does.
    let next = details.as_ref().filter(|e| status.is_none() && ends_after_now(e)).and_then(|e| e.start).map(|start| next_label(start.naive_local(), now));
    let next = next.map(|when| text(when).key("meeting-next").font(look::SMALL).color(t.tertiary).truncate().min_w(0.0).shrink_by(8.0).ml(2.0));
    let near = match (status, next) {
        (None, None) => None,
        (status, next) => Some(row().key("meeting-beside").min_w(0.0).shrink().items_center().children(status).children(next)),
    };
    let mut far = row().gap(2.0).items_center();
    // A group's call starts where a person's does, first among the bar's
    // actions and through the pre-join screen; a meeting has Join there
    // when it is on or about to be.
    if chat.is_group() {
        let (thread, name) = (chat.id.clone(), chat.title.clone());
        far = far.child(action(t, "group-call-btn", "Call", &icons::PHONE, labelled, move |s: &mut Teams| s.start_call(&thread, Some(name.clone()))));
    }
    far = far.children(join);
    // A meeting's chat has the way to its meeting among its actions: what
    // tells it from a group's.
    if let Some(event) = details {
        far = far.child(action(t, "meeting-details", "Meeting details", &icons::CALENDAR, labelled, move |s: &mut Teams| s.open_event(event.clone())));
    }
    // The members: their number, or while the call runs the faces of who
    // is in it and theirs. It opens the list beside the messages, or the
    // members menu where that has no room (`Teams::press_members_button`).
    let attending = (is_live && !in_call.is_empty()).then_some(in_call.len());
    let said = match attending {
        Some(n) => format!("{n} in call"),
        None => format!("{count} members"),
    };
    let open = s.ui.layers.members_menu.is_some() || s.members_panel_shown_at(width);
    let words = said.clone();
    let members = match attending {
        Some(n) if compact_live => pill(&said, &icons::USERS, open).label_with(move |font, ink| text(n.to_string()).key("meeting-count").font(font).color(ink)),
        Some(_) => {
            // The first two faces, the second over the first's edge.
            let faces: Vec<(String, String, Option<crate::media::Picture>)> = in_call
                .iter()
                .take(2)
                .map(|p| (p.name.clone(), p.user_id().unwrap_or(&p.id).to_owned(), p.user_id().and_then(|u| model.media.picture(&crate::media::Pic::Avatar(u.to_owned())))))
                .collect();
            Button::new(said.clone()).variant(ButtonVariant::GhostMuted).control_size(ControlSize::Regular).expanded(open).label_with(move |font, ink| {
                let faces = row().key("meeting-faces").items_center().children(faces.iter().enumerate().map(|(i, (name, id, picture))| {
                    let face = crate::avatar::person(name, id, picture.as_ref(), 20.0);
                    if i > 0 { face.ml(-8.0) } else { face }
                }));
                row().gap(6.0).items_center().child(faces).child(text(words.clone()).key("meeting-count").font(font).color(ink))
            })
        }
        None if labelled => pill(&said, &icons::USERS, open).label_with(move |font, ink| text(words.clone()).key("label").font(font).color(ink)),
        // The count alone where the bar is narrow: the button says what
        // it is.
        None => pill(&said, &icons::USERS, open).label_with(move |font, ink| text(count.to_string()).key("label").font(font).color(ink)),
    };
    let members = members.help(if attending.is_some() { "In the call" } else { "Members" }).on_press(|s: &mut Teams| s.press_members_button()).build(k).key("members-count");
    Beside { near, far: Some(far.children((!chat.member_ids.is_empty() || attending.is_some()).then(|| crate::chrome::keeps_focus(members)))) }
}

/// When a meeting next is, as the GPUI app's header says it: "On now",
/// or "Next: today, 3:00 PM" (tomorrow; else its day).
fn next_label(start: chrono::NaiveDateTime, now: chrono::NaiveDateTime) -> String {
    if start <= now {
        return "On now".to_owned();
    }
    let day = match (start.date() - now.date()).num_days() {
        0 => "today".to_owned(),
        1 => "tomorrow".to_owned(),
        _ => start.format("%a, %b %-d").to_string(),
    };
    format!("Next: {day}, {}", start.format(teams_core::clock::time()))
}

#[cfg(test)]
mod tests {
    use super::next_label;

    #[test]
    fn a_meetings_next_time_is_said_by_its_day() {
        let at = |d: u32, h: u32, m: u32| chrono::NaiveDate::from_ymd_opt(2026, 10, d).and_then(|day| day.and_hms_opt(h, m, 0)).unwrap_or_default();
        let now = at(28, 10, 20);
        assert_eq!(next_label(at(28, 10, 0), now), "On now");
        assert_eq!(next_label(at(28, 15, 0), now), "Next: today, 3:00 PM");
        assert_eq!(next_label(at(29, 9, 30), now), "Next: tomorrow, 9:30 AM");
        assert_eq!(next_label(at(31, 9, 30), now), "Next: Sat, Oct 31, 9:30 AM");
    }
}
