//! The calendar's keys and gestures, and what a card's look means, in one
//! sheet (`?`, or the Calendars menu's "Shortcuts and legend"), as the
//! GPUI app's `render_cal_help`: what goes where and its keys in two
//! columns, the legend of a card's looks drawn as the cards draw them,
//! and under them when the keys work.

use rune::{El, col, el, icon, row, text};
use rune_kit::{ControlSize, ListRow};
use teams_model::keymap::Command;

use super::ts;
use anomaly_rune_ui::{ModalPanel, ModalWidth};
use crate::icons;
use crate::look::Look;
use crate::state::Teams;

const MAC: bool = cfg!(target_os = "macos");
const PRIMARY: &str = if MAC { "⌘" } else { "Ctrl" };
const OPTION: &str = if MAC { "⌥" } else { "Alt" };
const SHIFT: &str = if MAC { "⇧" } else { "Shift" };
const PRIMARY_SHIFT: [&str; 2] = if MAC { [SHIFT, PRIMARY] } else { [PRIMARY, SHIFT] };

/// Where the calendar goes, and by which keys.
const GO: [(&str, &[&str]); 9] = [
    ("Today", &["T"]),
    ("Find a meeting or go to a date", &["G", "/"]),
    ("Day, 3 days", &["D", "3"]),
    ("Work week, week, month", &["X", "W", "M"]),
    ("Hour height, 0 resets", &[PRIMARY_SHIFT[0], PRIMARY_SHIFT[1], ",", ".", "0"]),
    ("Previous / next period", &["PgUp", "PgDn"]),
    ("The same, with no event focused", &["←", "→"]),
    ("Show / hide agenda", &["A"]),
    ("This sheet", &["?"]),
];

/// What the keys do to events.
const EVENTS: [(&str, &[&str]); 9] = [
    ("Walk between events", &["↑", "↓", "←", "→"]),
    ("Open the focused event", &["Enter"]),
    ("Clear event focus", &["Esc"]),
    ("New event at the next hour", &["C"]),
    ("New event, the whole dialog", &["N"]),
    ("Save from title (quick / full)", &["Enter", "or", PRIMARY, "Enter"]),
    ("Delete or cancel it (asks again)", &["Del"]),
    ("Make another like it", &[PRIMARY, "D"]),
    ("Undo, redo a move", &[PRIMARY, "Z", "or", PRIMARY_SHIFT[0], PRIMARY_SHIFT[1], "Z"]),
];

const ADJUST: [(&str, &[&str]); 3] = [
    ("Move it 15 minutes, or a day", &[OPTION, "arrows"]),
    ("Change its end", &[OPTION, SHIFT, "arrows"]),
    ("Change its start", &[if MAC { "⌃" } else { "Ctrl" }, OPTION, SHIFT, "arrows"]),
];

/// What the pointer does.
const POINTER: [(&str, &[&str]); 8] = [
    ("Open an event", &["click"]),
    ("New 30-minute event", &["double-click"]),
    ("Draw a new event", &["drag"]),
    ("Move an event of yours", &["drag"]),
    ("Change its start or end", &["drag an edge"]),
    ("Five-minute steps", &[OPTION]),
    ("Cancel drag", &["Esc"]),
    ("Open, cancel or delete", &["right-click"]),
];

impl Teams {
    /// The sheet of the calendar's keys and what a card's look means.
    pub fn open_calendar_help(&mut self) {
        self.ui.cal.help = true;
    }
}

/// A group's title over its rows.
fn heading(title: &str, t: &Look) -> El {
    col().pb(4.0).child(text(title.to_uppercase()).font(ts(11.0, 600.0)).color(t.tertiary))
}

/// A group of rows: what each does, then its keys.
fn group(title: &str, rows: &[(&str, &[&str])], lead: Option<(&str, Vec<String>)>, t: &Look) -> El {
    let line = |what: &str, keys: &[&str]| {
        let mut caps = row().gap(6.0).items_center();
        let separator = if !keys.contains(&"or") { " " } else if MAC { "" } else { "+" };
        let mut names = Vec::new();
        for (i, chord) in keys.split(|key| *key == "or").enumerate() {
            if i > 0 {
                caps = caps.child(text("or").font(t.kit.ty.text_xsmall).color(t.tertiary));
            }
            caps = caps.child(t.hint(&format!("keys-{i}"), chord));
            names.push(chord.join(separator));
        }
        ListRow::new(what).control_size(ControlSize::Mini)
            .trailing_accessory(caps)
            .build(&t.kit).label(format!("{what}, {}", names.join(" or ")))
    };
    let mut group = col().key(format!("cal-help-{}", title.to_lowercase().replace(' ', "-"))).child(heading(title, t));
    if let Some((what, keys)) = lead {
        let keys: Vec<&str> = keys.iter().map(String::as_str).collect();
        group = group.child(line(what, &keys));
    }
    for (what, keys) in rows {
        group = group.child(line(what, keys));
    }
    group
}

/// A row of the legend: a card's look, drawn small, and what it means.
fn look(mark: El, label: &str, t: &Look) -> El {
    ListRow::new(label).control_size(ControlSize::Mini)
        .leading(row().w(22.0).justify_center().items_center().child(mark))
        .build(&t.kit)
}

pub fn view(s: &Teams, t: &Look, width: f32) -> Option<El> {
    if !s.ui.cal.help || s.ui.shell.view != teams_model::AppView::Calendar {
        return None;
    }
    let left = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(12.0)
        .child(group("Go", &GO, Some(("Open the calendar, from anywhere", s.shortcut_caps(Command::ViewCalendar))), t))
        .child(group("Events", &EVENTS, None, t));
    // What a card's look means, each drawn as the cards draw it.
    let filled = el().size(20.0, 12.0).radius(3.0).clip_rounded(3.0).fill(t.accent.alpha(0.18)).child(el().pin(Some(0.0), Some(0.0), None, Some(0.0)).w(3.0).fill(t.accent));
    let hollow = row().gap(3.0).items_center().child(el().size(12.0, 12.0).radius(3.0).border(1.0, t.text.alpha(0.24))).child(el().size(9.0, 9.0).radius(4.5).border(2.0, t.text));
    let join = row().h(14.0).px(4.0).items_center().radius(4.0).fill(t.accent).child(text("Join").font(ts(9.0, 600.0)).color(t.on_accent));
    let amber = row().gap(4.0).items_center().child(el().size(10.0, 2.0).fill(t.warning)).child(el().size(6.0, 6.0).radius(3.0).fill(t.warning));
    let legend = col()
        .key("cal-help-on-a-card")
        .child(heading("On a card", t))
        .child(look(filled, "Filled: you accepted, or it is yours", t))
        .child(look(hollow, "Outlined with a ring: not answered", t))
        .child(look(icon(&icons::CIRCLE_HELP, 13.0).color(t.text), "Outlined with a question: tentative", t))
        .child(look(icon(&icons::BAN, 13.0).color(t.secondary), "Outlined with a barred circle: declined", t))
        .child(look(el().size(20.0, 12.0).radius(3.0).fill(t.accent.alpha(0.18 * 0.35)), "Muted: it has ended", t))
        .child(look(text("Abc").font(ts(11.0, 400.0)).color(t.tertiary).strike(0, 3, None), "Struck through: canceled", t))
        .child(look(join, "Join: on now, or starts within 5 minutes", t))
        .child(look(amber, "Amber (a dot on a month's day): shared time", t));
    let right = col().grow(1.0).min_w(0.0).gap(12.0).child(group("Change event times", &ADJUST, None, t)).child(group("With the pointer", &POINTER, None, t)).child(legend);
    let body = if width < 688.0 {
        col().child(left.w_full()).child(right.w_full())
    } else {
        row().items_start().child(left).child(right)
    }.key("cal-help-body").w_full().gap(20.0);
    let opens = s.shortcut_label(Command::ViewCalendar).unwrap_or_default();
    let note = text(format!(
        "The keys work while the calendar has the keyboard: it has it when opened ({opens} from anywhere), and after a click on the grid or an event. Only meetings you organize, or on a calendar you can edit, can be moved."
    ))
    .key("cal-help-note")
    .font(t.kit.ty.small.lh(18.0))
    .color(t.tertiary)
    .wrap()
    .w_full();
    let panel = ModalPanel::new("cal-help-dialog", "Calendar shortcuts", ModalWidth::Wide)
        .body(body).footer_lead(note);
    Some(crate::chrome::form_with(t, "cal-help", panel, |s| s.ui.cal.help = false))
}
