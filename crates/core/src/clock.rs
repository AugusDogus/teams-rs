//! Local display formats. The UI installs the window preference alongside
//! the theme. Keep wire times and the cache comparison in util::short_time
//! independent of this choice.
use std::cell::Cell;

thread_local! {
    static TWENTY_FOUR: Cell<bool> = const { Cell::new(false) };
}

pub fn install(use_24_hour: bool) {
    TWENTY_FOUR.set(use_24_hour);
}

pub fn is_24_hour() -> bool {
    TWENTY_FOUR.get()
}

pub fn time() -> &'static str {
    if is_24_hour() { "%H:%M" } else { "%-I:%M %p" }
}

/// Where a range already shows AM/PM on its other end.
pub fn compact() -> &'static str {
    if is_24_hour() { "%H:%M" } else { "%-I:%M" }
}

pub fn hour() -> &'static str {
    if is_24_hour() { "%H:%M" } else { "%-I" }
}

pub fn event() -> &'static str {
    if is_24_hour() { "%a %-m/%-d/%Y %H:%M" } else { "%a %-m/%-d/%Y %-I:%M %p" }
}

pub fn dated() -> &'static str {
    if is_24_hour() { "%b %-d, %H:%M" } else { "%b %-d, %-I:%M %p" }
}

pub fn short_time(iso: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(iso)
        .map(|dt| dt.with_timezone(&chrono::Local).format(dated()).to_string())
        .unwrap_or_else(|_| iso.to_owned())
}
