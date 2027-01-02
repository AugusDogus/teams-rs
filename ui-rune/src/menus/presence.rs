//! My presence's menu from the footer's avatar (the GPUI app's
//! `render_presence_menu`), laid out as the official client's: who and
//! how, a status row and a work-location row whose submenus open beside
//! them on hover, the status message, and Sign out; and the "Set status
//! duration" dialog (`render_duration_dialog`).
//!
//! Every choice is a write, through the gate; signing out is the live
//! copy's alone ([`SignOut`]).

use rune::{Align, El, Side, Tx, col, icon, row, text};
use anomaly_rune_ui::{Button, ButtonTone, ModalPanel, ModalWidth};
use rune_kit::{RadioGroup, RadioItem, TextInput};
use teams_core::api::Change;

use crate::chrome;
use crate::layers::Layer;
use crate::look::Look;
use crate::menus::{Place, Reach};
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
        #[cfg(not(target_arch = "wasm32"))]
        let delete = teams_core::auth::Session::delete;
        #[cfg(target_arch = "wasm32")]
        let delete = || anyhow::bail!("This demo uses sample data and has no session.");
        SignOut { delete: Box::new(delete), relaunch: Default::default() }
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
    Accounts,
}

/// The menu while open.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PresenceMenu {
    pub sub: Option<PresenceSub>,
    /// How the submenu out came out: from the keyboard, it has it.
    pub reach: Reach,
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
        self.deadline().map(|at| at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
    }

    fn deadline(self) -> Option<chrono::DateTime<chrono::Utc>> {
        match self {
            PresenceDuration::UntilReset => None,
            PresenceDuration::Minutes(m) => Some(chrono::Utc::now() + chrono::Duration::minutes(m as i64)),
            PresenceDuration::Today => Some(end_of_local_date(chrono::Local::now().date_naive())),
            PresenceDuration::ThisWeek => {
                use chrono::Datelike as _;
                let today = chrono::Local::now().date_naive();
                Some(end_of_local_date(today + chrono::Duration::days(i64::from(6 - today.weekday().num_days_from_monday()))))
            }
        }
    }
}

/// 23:59:59.999 local time on `date`, as UTC: the second one where the
/// clock goes back over midnight. (chrono's `latest` can give the first.)
fn end_of_local_date(date: chrono::NaiveDate) -> chrono::DateTime<chrono::Utc> {
    date.and_hms_milli_opt(23, 59, 59, 999)
        .and_then(|t| {
            let at = t.and_local_timezone(chrono::Local);
            at.earliest().max(at.latest())
        })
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
        #[cfg(target_arch = "wasm32")]
        if !self.svc.online() {
            self.m.write().people.mine = Some(availability.into());
            self.ui.web.availability_until = duration.deadline();
            return;
        }
        let expires = duration.expires_at();
        self.presence_write("Setting your status", move |client| async move { client.set_availability(availability, expires.as_deref()).await });
    }

    pub fn reset_my_availability(&mut self) {
        self.ui.layers.presence_menu = None;
        #[cfg(target_arch = "wasm32")]
        if !self.svc.online() {
            return self.set_my_availability("Available", PresenceDuration::UntilReset);
        }
        self.presence_write("Resetting your status", |client| async move { client.reset_availability().await });
    }

    /// Save the typed status message (empty clears it).
    pub fn save_status_message(&mut self) {
        let note = self.ui.menus.status_note.text.trim().to_owned();
        if let Some(m) = self.presence_menu_mut() {
            m.editing = false;
        }
        #[cfg(target_arch = "wasm32")]
        if !self.svc.online() {
            self.m.write().people.my_note = (!note.is_empty()).then_some(note);
            return;
        }
        self.presence_write("Setting your status message", move |client| async move { client.publish_note(&note, None).await });
    }

    pub fn clear_status_message(&mut self) {
        #[cfg(target_arch = "wasm32")]
        if !self.svc.online() {
            self.m.write().people.my_note = None;
            return;
        }
        self.presence_write("Clearing your status message", |client| async move { client.publish_note("", None).await });
    }

    /// 1 is the office, 2 remote, 0 neither; a place set lapses at the end
    /// of the day.
    pub fn set_my_work_location(&mut self, location: u8) {
        #[cfg(target_arch = "wasm32")]
        if !self.svc.online() {
            self.m.write().people.my_location = LOCATIONS.iter().find(|(code, _)| *code == location).map(|(_, label)| (*label).to_owned());
            self.ui.web.location_until = if location == 0 { None } else { PresenceDuration::Today.deadline() };
            return;
        }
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
        if self.svc.canary().is_some() {
            return self.notify("Sign-out is disabled during the guarded live test.");
        }
        if !self.live_copy() {
            let why = self.held(Change::Other).unwrap_or(Held::Observer);
            return self.hold("Signing out", why);
        }
        tx.instant();
        self.close_layer(Layer::PresenceMenu);
        if let Err(e) = (self.svc.sign_out.delete)() {
            log::warn!("sign out: the session wasn't deleted: {e:#}");
            return self.notify_private(format!("Couldn't sign out: {}. The window stays open; try again.", crate::status::whole(&e)),
                "Could not sign out. The window stays open. Try again.");
        }
        log::info!("signed out: starting again for sign-in once the window has closed");
        self.svc.sign_out.relaunch.store(true, std::sync::atomic::Ordering::SeqCst);
        tx.quit();
    }

    fn presence_write<F>(&mut self, what: &'static str, request: impl FnOnce(std::sync::Arc<teams_core::api::TeamsClient>) -> F)
    where
        F: crate::services::Request<Output = anyhow::Result<()>> + 'static,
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
    let k = &t.kit;
    let me = &model.me;
    let availability = model.people.mine.as_deref();
    let note = model.people.my_note.clone().unwrap_or_default();
    let location = model.people.my_location.clone();
    let picture = model.media.picture(&crate::media::Pic::Avatar(me.id.clone()));
    let accounts = &model.accounts;
    let active_acct = accounts.active();
    let org_line = active_acct.and_then(|a| {
        let org = a.org.trim();
        let email = a.email.trim();
        match (!org.is_empty(), !email.is_empty()) {
            (true, true) => Some(format!("{} · {}", t.shown(org), t.shown(email))),
            (true, false) => Some(t.shown(org).into_owned()),
            (false, true) => Some(t.shown(email).into_owned()),
            (false, false) => None,
        }
    });
    let face = rune::el()
        .size(42.0, 42.0)
        .shrink_by(0.0)
        .child(crate::avatar::person(&me.name, &me.id, picture.as_ref(), 42.0))
        .child(
            rune::el()
                .size(12.0, 12.0)
                .radius(6.0)
                .fill(crate::people::color(availability, &t))
                .border(2.0, t.raised)
                .pin(None, None, Some(-1.0), Some(-1.0)),
        );
    let header = row()
        .gap(12.0)
        .items_center()
        .px(12.0)
        .py(10.0)
        .child(face)
        .child(
            col()
                .min_w(0.0)
                .shrink()
                .gap(2.0)
                .child(t.name(&me.name).font(k.ty.ui_medium).color(k.c.text_base).truncate())
                .children(org_line.map(|line| text(line).font(k.ty.text_xsmall).color(k.c.text_muted).truncate()))
                .child(text(if note.is_empty() { "No status message".to_owned() } else { note.clone() }).font(k.ty.text_xsmall).color(k.c.text_faint).max_lines(4)),
        );
    let mut panel = chrome::menu(&t).w(292.0).padding(6.0).gap(2.0).child(header).child(chrome::menu_separator(&t));
    let rows = Rows::of(m);
    let status = rows.row(&t, "presence-status")
        .label(crate::people::label(availability))
        .child(rune::el().size(16.0, 16.0).center().child(crate::people::dot(availability, 10.0, &t)))
        .child(label(&t, crate::people::label(availability)).grow(1.0))
        .child(caret(&t));
    panel = panel.child(sub_row(&t, m, PresenceSub::Status, status));
    if m.editing {
        // The kit's field: Escape goes up the window's chain (closing the
        // edit), Return saves.
        let field = TextInput::new(&s.ui.menus.status_note)
            .placeholder("What's your status?")
            .width(None)
            .on_edit(|s: &mut Teams| &mut s.ui.menus.status_note)
            .on_key(|s: &mut Teams, ev, tx| ev.key == rune::Key::Escape && s.escape(tx))
            .on_submit(|s: &mut Teams, _| s.save_status_message())
            .build(k)
            .key("presence-note-field");
        let hint = text("Enter saves · Esc cancels").font(k.ty.small).color(k.c.text_faint);
        panel = panel.child(col().px(12.0).py(6.0).gap(4.0).child(field).child(hint));
    } else {
        let words = if note.is_empty() { "Set status message" } else { "Edit status message" };
        let prefill = note.clone();
        let note_row = rows.row(&t, "presence-note")
            .label(words)
            .child(icon(&crate::icons::PENCIL, 16.0).color(k.c.icon_muted))
            .child(label(&t, words).grow(1.0));
        panel = panel.child(plain(note_row).on_press(move |s: &mut Teams| {
            s.ui.menus.status_note = rune::TextEdit::new(&prefill);
            s.ui.menus.status_note.focused = true;
            if let Some(m) = s.presence_menu_mut() {
                m.editing = true;
                m.sub = None;
                m.reach = Reach::Pointer;
            }
        }));
        if !note.is_empty() {
            let clear_row = rows.row(&t, "presence-note-clear")
                .label("Clear status message")
                .child(icon(&crate::icons::X, 16.0).color(k.c.icon_muted))
                .child(label(&t, "Clear status message").grow(1.0));
            panel = panel.child(plain(clear_row).on_press(|s: &mut Teams| s.clear_status_message()));
        }
    }
    let place = rows.row(&t, "presence-location")
        .label("Work location")
        .child(icon(&crate::icons::MAP_PIN, 16.0).color(k.c.icon_muted))
        .child(label(&t, "Work location").grow(1.0))
        .child(text(location.clone().unwrap_or_else(|| "Not set".to_owned())).font(k.ty.ui).color(k.c.text_muted))
        .child(caret(&t));
    panel = panel.child(sub_row(&t, m, PresenceSub::Location, place)).child(chrome::menu_separator(&t));

    // Always offer Switch accounts so users can add a second account directly from the profile menu.
    let other_unread = accounts.other_unread();
    let mut switch_label = "Switch accounts".to_owned();
    if other_unread > 0 {
        switch_label.push_str(&format!(", {other_unread} unread"));
    }
    let switch = rows.row(&t, "presence-accounts")
        .label(switch_label)
        .child(icon(&crate::icons::USERS, 16.0).color(k.c.icon_muted))
        .child(label(&t, "Switch accounts").grow(1.0))
        .children((other_unread > 0).then(|| crate::accounts::manage::unread_pill(&t, other_unread)))
        .child(caret(&t));
    panel = panel.child(sub_row(&t, m, PresenceSub::Accounts, switch)).child(chrome::menu_separator(&t));

    // A row to be careful with in the danger ink, as a kit danger item.
    let active_id = active_acct.map(|a| a.id.clone());
    let sign_out_label = match active_acct.filter(|_| accounts.has_multiple()) {
        Some(a) => format!("Sign out of {}", t.shown(&a.org)),
        None => "Sign out".to_owned(),
    };
    let sign_out = rows.row(&t, "presence-sign-out")
        .label(sign_out_label.clone())
        .child(text(sign_out_label).font(k.ty.ui).color(k.c.danger.fg));
    panel = panel.child(plain(sign_out).on_press(move |s: &mut Teams, tx: &mut Tx| {
        if let Some(id) = &active_id && s.m.read().accounts.has_multiple() {
            s.sign_out_account(id, tx);
        } else {
            s.sign_out(tx);
        }
    }));

    let sub = m.sub.map(|which| {
        let (row, panel) = match which {
            PresenceSub::Status => ("presence-status", status_submenu(&t, rows, availability)),
            PresenceSub::Location => ("presence-location", location_submenu(&t, rows, location.as_deref())),
            PresenceSub::Accounts => (
                "presence-accounts",
                crate::accounts::manage::accounts_submenu(&t, &model, |t, key| rows.row(t, key)),
            ),
        };
        super::submenu("presence-submenu", row, panel, m.reach, Teams::close_presence_submenu, Teams::dismiss_top_layer)
    });
    let at = Place::By { key: "me-avatar".to_owned(), placement: rune_kit::Placement::TopStart, gap: 6.0 };
    super::popover("presence-menu", at, panel, sub, Teams::dismiss_top_layer)
}

/// A menu row's label, at full UI size.
fn label(t: &Look, words: &str) -> El {
    text(words.to_owned()).font(t.kit.ty.ui).color(t.kit.c.text_base).truncate().shrink()
}

/// The kit's mark for a row a submenu hangs off.
fn caret(t: &Look) -> El {
    icon(t.kit.glyph.caret_right, 16.0).color(t.kit.c.text_faint)
}

/// How the menu's rows light. A kit `MenuItem`'s one highlight follows
/// the pointer only while no text field has the keyboard (rune gives a
/// highlight row no focus from the pointer then), so while the status
/// message is typed in its field the rows, and a submenu's, take the hover
/// wash under the pointer as the call bar's do (`chrome::bar_menu_row`),
/// the field keeping the keyboard, as the GPUI app's rows light whatever
/// has it.
#[derive(Clone, Copy)]
enum Rows {
    /// The kit's highlight, for the pointer and the keyboard alike.
    Highlight,
    /// The hover wash, while the status message is typed.
    Typing,
}

impl Rows {
    fn of(m: &PresenceMenu) -> Rows {
        if m.editing { Rows::Typing } else { Rows::Highlight }
    }

    /// A roomy row keyed `key` (38 pt tall, comfortable padding and gap).
    fn row(self, t: &Look, key: impl rune::memo::IntoMemoKey) -> El {
        let base = match self {
            Rows::Highlight => chrome::menu_row(t, key),
            Rows::Typing => chrome::bar_menu_row(t, key),
        };
        base.h(38.0).px(12.0).gap(10.0).radius(6.0)
    }

    /// A roomy row with its words at full UI size.
    fn item(self, t: &Look, key: impl rune::memo::IntoMemoKey, words: &str) -> El {
        self.row(t, key).label(words).child(label(t, words).grow(1.0))
    }

    /// `row` held lit while its submenu is out: the wash as its fill, and
    /// none over it to double it.
    fn held(self, t: &Look, row: El) -> El {
        match self {
            Rows::Highlight => chrome::menu_row_held(t, row),
            Rows::Typing => row.fill(t.kit.c.hover).hover(rune::Color::TRANSPARENT),
        }
    }
}

/// A plain row: hovering it puts the submenu away.
fn plain(row: El) -> El {
    row.on_hover_change(|s: &mut Teams, hovered, _| {
        if hovered {
            s.close_presence_submenu();
        }
    })
}

impl Teams {
    /// The submenu out put away (Left in it, the pointer on a plain row).
    fn close_presence_submenu(&mut self) {
        if let Some(m) = self.presence_menu_mut() {
            m.sub = None;
            m.reach = Reach::Pointer;
        }
    }

    /// `which` out: under the pointer (`toggle`: a press puts it away
    /// again), or from the keyboard, with the keyboard in it.
    fn show_presence_submenu(&mut self, which: PresenceSub, reach: Reach, toggle: bool) {
        if let Some(m) = self.presence_menu_mut() {
            m.sub = if toggle && m.sub == Some(which) { None } else { Some(which) };
            m.reach = reach;
        }
    }
}

/// A row a submenu hangs off: lit while it is out, opened by a hover or a
/// press, or with the keyboard in it by Right, Enter or Space.
fn sub_row(t: &Look, m: &PresenceMenu, which: PresenceSub, row: El) -> El {
    let row = row
        .expanded(m.sub == Some(which))
        .on_hover_change(move |s: &mut Teams, hovered, _| {
            if hovered {
                s.show_presence_submenu(which, Reach::Pointer, false);
            }
        })
        .on_key(move |s: &mut Teams, ev, tx| super::submenu_row_key(ev, tx, || s.show_presence_submenu(which, Reach::Keys, false)))
        .on_press(move |s: &mut Teams| s.show_presence_submenu(which, Reach::Pointer, true));
    if m.sub == Some(which) { Rows::of(m).held(t, row) } else { row }
}

/// The statuses, the current one ticked; Duration and Reset status.
fn status_submenu(t: &Look, rows: Rows, availability: Option<&str>) -> El {
    let mut sub = chrome::menu(t).w(240.0).padding(6.0).gap(2.0);
    for (key, words) in AVAILABILITIES {
        let row = chrome::menu_choice(t, rows.item(t, format!("presence-choice-{key}"), words).child(crate::people::dot(Some(key), 9.0, t)), availability == Some(key));
        sub = sub.child(row.on_press(move |s: &mut Teams| s.set_my_availability(key, PresenceDuration::UntilReset)));
    }
    // "Duration" opens the dialog on the current status.
    let drafted = AVAILABILITIES.iter().map(|(key, _)| *key).find(|key| availability == Some(*key)).unwrap_or("Busy");
    sub.child(chrome::menu_separator(t))
        .child(rows.item(t, "presence-duration", "Duration").on_press(move |s: &mut Teams| {
            s.close_layer(Layer::PresenceMenu);
            s.ui.layers.duration_dialog = Some(DurationDraft { availability: drafted, reset_after: PresenceDuration::Minutes(30) });
        }))
        .child(rows.item(t, "presence-reset", "Reset status").on_press(|s: &mut Teams| s.reset_my_availability()))
}

const LOCATIONS: [(u8, &str); 2] = [(1, "Office"), (2, "Remote")];

/// The office or remote, the current one ticked; and clearing it.
fn location_submenu(t: &Look, rows: Rows, location: Option<&str>) -> El {
    let mut sub = chrome::menu(t).w(210.0).padding(6.0).gap(2.0);
    for (code, words) in LOCATIONS {
        let row = chrome::menu_choice(t, rows.item(t, format!("presence-location-{code}"), words), location == Some(words));
        sub = sub.child(row.on_press(move |s: &mut Teams| s.set_my_work_location(code)));
    }
    if location.is_some() {
        sub = sub.child(chrome::menu_separator(t)).child(rows.item(t, "presence-location-clear", "Clear work location").on_press(|s: &mut Teams| s.set_my_work_location(0)));
    }
    sub
}

/// The "Set status duration" dialog: a status and how long until it
/// resets, applied together by Done.
pub fn duration_view(draft: &DurationDraft) -> El {
    let t = Look::current();
    let k = &t.kit;
    let mut statuses = RadioGroup::new().label("Status");
    for (key, name) in AVAILABILITIES {
        statuses = statuses.item(RadioItem::new(name, draft.availability == key).on_select(move |s: &mut Teams| {
            if let Some(d) = s.ui.layers.duration_dialog.as_mut() {
                d.availability = key;
            }
        }));
    }
    // Styled RadioItem takes text only. Anchor a decorative mark inside
    // each row so the radio still owns clicks and keyboard navigation.
    // The kit keys both groups item0, item1, ... so keep Status first.
    let dots = AVAILABILITIES.into_iter().enumerate().map(|(i, (key, _))| {
        crate::people::dot(Some(key), 8.0, &t)
            .key(format!("duration-dot-{key}"))
            .anchored(format!("item{i}"), Side::Right, Align::Center, -32.0)
            .a11y_hidden()
            .inert()
    });
    let mut durations = RadioGroup::new().label("Reset status after");
    for choice in PresenceDuration::CHOICES {
        durations = durations.item(RadioItem::new(choice.label(), draft.reset_after == choice).on_select(move |s: &mut Teams| {
            if let Some(d) = s.ui.layers.duration_dialog.as_mut() {
                d.reset_after = choice;
            }
        }));
    }
    let draft = *draft;
    let cancel = Button::new("Cancel").tone(ButtonTone::Ghost).on_press(|s: &mut Teams| s.close_layer(Layer::DurationDialog))
        .build(t.paint()).key("duration-cancel");
    let done = Button::new("Done").tone(ButtonTone::Primary)
        .on_press(move |s: &mut Teams| s.set_my_availability(draft.availability, draft.reset_after))
        .build(t.paint()).key("duration-done");
    let body = row().w_full().gap(48.0).items_start()
        .child(statuses.build(k).key("duration-status").grow(1.0).children(dots))
        .child(durations.build(k).key("duration-for").grow(1.0));
    let panel = ModalPanel::new("duration-dialog", "Set status duration", ModalWidth::Narrow)
        .body(body).button(cancel).button(done);
    chrome::form(&t, "duration", panel)
}

#[cfg(all(test, unix))]
mod tests {
    use super::end_of_local_date;

    /// Chile's clocks go back at the end of 4 April 2026, so its last
    /// minute comes twice. (The zone is a process's own, so another one
    /// checks.)
    #[test]
    fn a_day_whose_last_hour_comes_twice_ends_the_second_time() {
        const ZONE: &str = "America/Santiago";
        if std::env::var("TZ").as_deref() != Ok(ZONE) {
            let ran = std::process::Command::new(std::env::current_exe().expect("the test binary"))
                .args(["--exact", std::thread::current().name().expect("the test's name")])
                .env("TZ", ZONE)
                .output()
                .expect("the test in Chile");
            let said = String::from_utf8_lossy(&ran.stdout);
            assert!(ran.status.success() && said.contains("1 passed"), "{said}{}", String::from_utf8_lossy(&ran.stderr));
            return;
        }
        let day = chrono::NaiveDate::from_ymd_opt(2026, 4, 4).expect("a day");
        assert_eq!(end_of_local_date(day).to_rfc3339(), "2026-04-05T03:59:59.999+00:00");
    }
}
