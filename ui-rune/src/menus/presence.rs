//! My presence's menu from the footer's avatar (the GPUI app's
//! `render_presence_menu`), laid out as the official client's: who and
//! how, a status row and a work-location row whose submenus open beside
//! them on hover, the status message, and Sign out; and the "Set status
//! duration" dialog (`render_duration_dialog`).
//!
//! Every choice is a write, through the gate; signing out is the live
//! copy's alone ([`SignOut`]).

use rune::{Cursor, El, Tx, col, row, text, text_input};
use teams_core::api::Change;

use crate::layers::Layer;
use crate::look::Look;
use crate::menu::{self, Place};
use crate::notice::Held;
use crate::state::Teams;

/// How signing out deletes the session and asks to start again: the
/// session's own `Session::delete` and the flag `run` reads once the
/// window has closed, or a test's fakes.
pub struct SignOut {
    pub delete: Box<dyn Fn() -> anyhow::Result<()>>,
    /// Set once the session is gone: this copy starts again for sign-in
    /// when its window has closed and its live lock is let go.
    pub relaunch: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl Default for SignOut {
    fn default() -> SignOut {
        SignOut { delete: Box::new(teams_core::auth::Session::delete), relaunch: Default::default() }
    }
}

/// The statuses one can set, with their labels.
pub const AVAILABILITIES: [(&str, &str); 6] = [
    ("Available", "Available"),
    ("Busy", "Busy"),
    ("DoNotDisturb", "Do not disturb"),
    ("BeRightBack", "Be right back"),
    ("Away", "Appear away"),
    ("Offline", "Appear offline"),
];

/// Which of the menu's submenus is out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresenceSub {
    Status,
    Location,
}

/// The menu while open.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PresenceMenu {
    pub sub: Option<PresenceSub>,
    /// The status message is being typed (`MenusUi.status_note`).
    pub editing: bool,
}

/// How long a status set from the menu lasts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresenceDuration {
    UntilReset,
    Minutes(u64),
    Today,
    ThisWeek,
}

impl PresenceDuration {
    /// The "Reset status after" choices of the duration dialog.
    pub const CHOICES: [PresenceDuration; 5] =
        [PresenceDuration::Minutes(30), PresenceDuration::Minutes(60), PresenceDuration::Minutes(120), PresenceDuration::Today, PresenceDuration::ThisWeek];

    pub fn label(self) -> &'static str {
        match self {
            PresenceDuration::UntilReset => "Until reset",
            PresenceDuration::Minutes(30) => "30 minutes",
            PresenceDuration::Minutes(60) => "1 hour",
            PresenceDuration::Minutes(120) => "2 hours",
            PresenceDuration::Minutes(_) => "Custom",
            PresenceDuration::Today => "Today",
            PresenceDuration::ThisWeek => "This week",
        }
    }

    /// When it lapses, RFC 3339 UTC, or `None` for "until reset".
    pub fn expires_at(self) -> Option<String> {
        let at = match self {
            PresenceDuration::UntilReset => return None,
            PresenceDuration::Minutes(m) => chrono::Utc::now() + chrono::Duration::minutes(m as i64),
            PresenceDuration::Today => end_of_local_date(chrono::Local::now().date_naive()),
            PresenceDuration::ThisWeek => {
                use chrono::Datelike as _;
                let today = chrono::Local::now().date_naive();
                end_of_local_date(today + chrono::Duration::days(i64::from(6 - today.weekday().num_days_from_monday())))
            }
        };
        Some(at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
    }
}

/// 23:59:59.999 local time on `date`, as UTC.
fn end_of_local_date(date: chrono::NaiveDate) -> chrono::DateTime<chrono::Utc> {
    date.and_hms_milli_opt(23, 59, 59, 999)
        .and_then(|t| t.and_local_timezone(chrono::Local).single())
        .map(|t| t.with_timezone(&chrono::Utc))
        .unwrap_or_else(chrono::Utc::now)
}

/// The duration dialog's choice: a status and how long until it resets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DurationDraft {
    pub availability: &'static str,
    pub reset_after: PresenceDuration,
}

impl Teams {
    /// The footer's avatar was pressed: the menu over it, my presence read
    /// again.
    pub fn open_presence_menu(&mut self) {
        self.ui.layers.presence_menu = Some(PresenceMenu::default());
        self.refresh_presence();
    }

    fn presence_menu_mut(&mut self) -> Option<&mut PresenceMenu> {
        self.ui.layers.presence_menu.as_mut()
    }

    /// Set my status for `duration` (the GPUI app's `set_my_availability`),
    /// my presence read again once it is taken.
    pub fn set_my_availability(&mut self, availability: &'static str, duration: PresenceDuration) {
        self.ui.layers.presence_menu = None;
        self.ui.layers.duration_dialog = None;
        let expires = duration.expires_at();
        self.presence_write("Setting your status", move |client| async move { client.set_availability(availability, expires.as_deref()).await });
    }

    pub fn reset_my_availability(&mut self) {
        self.ui.layers.presence_menu = None;
        self.presence_write("Resetting your status", |client| async move { client.reset_availability().await });
    }

    /// Save the typed status message (empty clears it).
    pub fn save_status_message(&mut self) {
        let note = self.ui.menus.status_note.text.trim().to_owned();
        if let Some(m) = self.presence_menu_mut() {
            m.editing = false;
        }
        self.presence_write("Setting your status message", move |client| async move { client.publish_note(&note, None).await });
    }

    pub fn clear_status_message(&mut self) {
        self.presence_write("Clearing your status message", |client| async move { client.publish_note("", None).await });
    }

    /// 1 is the office, 2 remote, 0 neither; a place set lapses at the end
    /// of the day.
    pub fn set_my_work_location(&mut self, location: u8) {
        let expires = (location != 0).then(|| end_of_local_date(chrono::Local::now().date_naive()).to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
        self.presence_write("Setting your work location", move |client| async move { client.set_work_location(location, expires.as_deref()).await });
    }

    /// Sign out (the GPUI app's `sign_out`): the live copy deletes the
    /// session, and once its window has closed and the live lock is free
    /// (`lib::after_window`) starts again, for sign-in. An observer or an
    /// offline window shares the session with teams-client, so never: the
    /// notice says why. When the session couldn't be deleted, the notice
    /// says so and the window stays.
    pub fn sign_out(&mut self, tx: &mut Tx) {
        if !self.live_copy() {
            let why = self.held(Change::Other).unwrap_or(Held::Observer);
            return self.hold("Signing out", why);
        }
        tx.instant();
        self.close_layer(Layer::PresenceMenu);
        if let Err(e) = (self.svc.sign_out.delete)() {
            log::warn!("sign out: the session wasn't deleted: {e:#}");
            return self.notify(format!("Couldn't sign out: {}. The window stays open; try again.", crate::status::short(&e)));
        }
        log::info!("signed out: starting again for sign-in once the window has closed");
        self.svc.sign_out.relaunch.store(true, std::sync::atomic::Ordering::SeqCst);
        tx.quit();
    }

    fn presence_write<F>(&mut self, what: &'static str, request: impl FnOnce(std::sync::Arc<teams_core::api::TeamsClient>) -> F)
    where
        F: std::future::Future<Output = anyhow::Result<()>> + Send + 'static,
    {
        self.write(what, Change::Other, request, |s: &mut Teams, _, _| {
            s.refresh_presence();
            true
        });
    }
}

/// The menu, over the footer's avatar.
pub fn view(s: &Teams, m: &PresenceMenu) -> El {
    let model = s.m.read();
    let t = Look::current();
    let me = &model.me;
    let availability = model.people.mine.as_deref();
    let note = model.people.my_note.clone().unwrap_or_default();
    let location = model.people.my_location.clone();
    let picture = model.media.picture(&crate::media::Pic::Avatar(me.id.clone()));
    let header = row()
        .gap(10.0)
        .items_center()
        .px(10.0)
        .py(8.0)
        .child(crate::avatar::person(&me.name, &me.id, picture.as_ref(), 36.0))
        .child(
            col()
                .min_w(0.0)
                .shrink()
                .child(t.name(&me.name).font(rune::TextStyle::new(14.0, 600.0).lh(22.6)).color(t.text).truncate())
                .child(text(if note.is_empty() { "No status message".to_owned() } else { note.clone() }).font(menu::NOTE).color(t.secondary).truncate()),
        );
    let mut panel = menu::panel(&t).w(260.0).child(header).child(menu::separator(&t));
    let status = menu::item(&t, "presence-status")
        .child(menu::label_text(crate::people::label(availability), t.text))
        .child(menu::spacer())
        .child(menu::dot(crate::people::color(availability, &t), 8.0))
        .child(menu::chevron(&t));
    panel = panel.child(sub_row(&t, m, PresenceSub::Status, status));
    if m.editing {
        let field = text_input(&s.ui.menus.status_note, menu::ROW)
            .key("presence-note-field")
            .single_line()
            .w_full()
            .px(8.0)
            .py(4.0)
            .radius(6.0)
            .border(1.0, t.border)
            .color(t.text)
            .placeholder("What's your status?", t.secondary)
            .caret(t.text, t.selection)
            .on_edit(|s: &mut Teams| &mut s.ui.menus.status_note)
            .on_input_key(|s: &mut Teams, ev, tx: &mut Tx| ev.key == rune::Key::Escape && s.escape(tx))
            .on_submit(|s: &mut Teams, _| s.save_status_message());
        panel = panel.child(col().px(10.0).py(4.0).gap(2.0).child(field).child(text("Enter saves · Esc cancels").font(menu::HEADING).color(t.ghost)));
    } else {
        let label = if note.is_empty() { "Set status message" } else { "Edit status message" };
        let prefill = note.clone();
        panel = panel.child(plain(menu::row_of(&t, "presence-note", label)).on_press(move |s: &mut Teams| {
            s.ui.menus.status_note = rune::TextEdit::new(&prefill);
            s.ui.menus.status_note.focused = true;
            if let Some(m) = s.presence_menu_mut() {
                m.editing = true;
                m.sub = None;
            }
        }));
        if !note.is_empty() {
            panel = panel.child(plain(menu::row_of(&t, "presence-note-clear", "Clear status message")).on_press(|s: &mut Teams| s.clear_status_message()));
        }
    }
    let place = menu::item(&t, "presence-location")
        .child(menu::label_text("Work location", t.text))
        .child(menu::spacer())
        .child(text(location.clone().unwrap_or_else(|| "Not set".to_owned())).font(menu::ROW).color(t.secondary))
        .child(menu::chevron(&t));
    panel = panel.child(sub_row(&t, m, PresenceSub::Location, place)).child(menu::separator(&t));
    panel = panel.child(plain(menu::danger_row(&t, "presence-sign-out", None, "Sign out")).on_press_tx(|s: &mut Teams, tx: &mut Tx| s.sign_out(tx)));

    let sub = m.sub.map(|which| match which {
        PresenceSub::Status => menu::submenu("presence-submenu", "presence-status", status_submenu(&t, availability)),
        PresenceSub::Location => menu::submenu("presence-submenu", "presence-location", location_submenu(&t, location.as_deref())),
    });
    let at = Place::By { key: "me-avatar".to_owned(), side: rune::Side::Top, align: rune::Align::Start, gap: 6.0 };
    menu::popover("presence-menu", at, panel, sub)
}

/// A plain row: hovering it puts the submenu away.
fn plain(row: El) -> El {
    row.on_hover_change(|s: &mut Teams, hovered, _| {
        if hovered && let Some(m) = s.presence_menu_mut() {
            m.sub = None;
        }
    })
}

/// A row a submenu hangs off: lit while it is out, opened by a hover or a
/// press.
fn sub_row(t: &Look, m: &PresenceMenu, which: PresenceSub, row: El) -> El {
    let row = row
        .on_hover_change(move |s: &mut Teams, hovered, _| {
            if hovered && let Some(m) = s.presence_menu_mut() {
                m.sub = Some(which);
            }
        })
        .on_press(move |s: &mut Teams| {
            if let Some(m) = s.presence_menu_mut() {
                m.sub = if m.sub == Some(which) { None } else { Some(which) };
            }
        });
    if m.sub == Some(which) { row.fill(t.overlay) } else { row }
}

/// The statuses, the current one ticked; Duration and Reset status.
fn status_submenu(t: &Look, availability: Option<&str>) -> El {
    let mut sub = menu::panel(t).w(220.0);
    for (key, label) in AVAILABILITIES {
        let row = menu::row_of(t, format!("presence-choice-{key}"), label)
            .child(menu::spacer())
            .children((availability == Some(key)).then(|| menu::tick(t)))
            .child(menu::dot(crate::people::color(Some(key), t), 8.0));
        sub = sub.child(row.on_press(move |s: &mut Teams| s.set_my_availability(key, PresenceDuration::UntilReset)));
    }
    // "Duration" opens the dialog on the current status.
    let drafted = AVAILABILITIES.iter().map(|(key, _)| *key).find(|key| availability == Some(*key)).unwrap_or("Busy");
    sub.child(menu::separator(t))
        .child(menu::row_of(t, "presence-duration", "Duration").on_press(move |s: &mut Teams| {
            s.close_layer(Layer::PresenceMenu);
            s.ui.layers.duration_dialog = Some(DurationDraft { availability: drafted, reset_after: PresenceDuration::Minutes(30) });
        }))
        .child(menu::row_of(t, "presence-reset", "Reset status").on_press(|s: &mut Teams| s.reset_my_availability()))
}

/// The office or remote, the current one ticked; and clearing it.
fn location_submenu(t: &Look, location: Option<&str>) -> El {
    let mut sub = menu::panel(t).w(160.0);
    for (code, label) in [(1u8, "Office"), (2u8, "Remote")] {
        let row = menu::row_of(t, format!("presence-location-{code}"), label).child(menu::spacer()).children((location == Some(label)).then(|| menu::tick(t)));
        sub = sub.child(row.on_press(move |s: &mut Teams| s.set_my_work_location(code)));
    }
    if location.is_some() {
        sub = sub.child(menu::separator(t)).child(menu::row_of(t, "presence-location-clear", "Clear work location").on_press(|s: &mut Teams| s.set_my_work_location(0)));
    }
    sub
}

/// The "Set status duration" dialog: a status and how long until it
/// resets, applied together by Done.
pub fn duration_view(draft: &DurationDraft) -> El {
    let t = Look::current();
    let chip = |key: String, label: &str, on: bool| {
        row()
            .key(key)
            .gap(6.0)
            .items_center()
            .px(10.0)
            .py(5.0)
            .radius(6.0)
            .border(1.0, if on { t.accent } else { t.border })
            .hover(t.overlay)
            .cursor(Cursor::Pointer)
            .child(text(label).font(menu::ROW).color(if on { t.accent } else { t.text }))
    };
    let mut statuses = row().flex_wrap().gap(6.0);
    for (key, name) in AVAILABILITIES {
        statuses = statuses.child(chip(format!("duration-status-{key}"), name, draft.availability == key).child(menu::dot(crate::people::color(Some(key), &t), 8.0)).on_press(
            move |s: &mut Teams| {
                if let Some(d) = s.ui.layers.duration_dialog.as_mut() {
                    d.availability = key;
                }
            },
        ));
    }
    let mut durations = row().flex_wrap().gap(6.0);
    for (ix, choice) in PresenceDuration::CHOICES.into_iter().enumerate() {
        durations = durations.child(chip(format!("duration-for-{ix}"), choice.label(), draft.reset_after == choice).on_press(move |s: &mut Teams| {
            if let Some(d) = s.ui.layers.duration_dialog.as_mut() {
                d.reset_after = choice;
            }
        }));
    }
    let label = |l: &str| text(l).font(menu::NOTE).color(t.tertiary);
    let draft = *draft;
    let panel = menu::dialog(&t, 440.0, "Set status duration", None)
        .child(col().px(20.0).py(6.0).gap(6.0).child(label("Status")).child(statuses))
        .child(col().px(20.0).py(6.0).gap(6.0).child(label("Reset status after")).child(durations))
        .child(menu::buttons(vec![
            menu::button(&t, "duration-cancel", "Cancel", false).on_press(|s: &mut Teams| s.close_layer(Layer::DurationDialog)),
            menu::button(&t, "duration-done", "Done", true).on_press(move |s: &mut Teams| s.set_my_availability(draft.availability, draft.reset_after)),
        ]));
    menu::modal("duration-dialog", panel, false)
}
