//! Date and quick-add parsing for calendar search.

/// A time of day at the head of `words`: "1pm", "1:30pm", "1 pm",
/// "13:00", "noon", or a bare hour after "at" (`after_at`). With it, how
/// many of the words it took. Without am or pm, one to seven is the
/// afternoon, a working day's, unless written "07:30".
fn clock_at(words: &[&str], after_at: bool) -> Option<(chrono::NaiveTime, usize)> {
    let first = words.first()?.to_lowercase();
    match first.as_str() {
        "noon" => return chrono::NaiveTime::from_hms_opt(12, 0, 0).map(|time| (time, 1)),
        "midnight" => return chrono::NaiveTime::from_hms_opt(0, 0, 0).map(|time| (time, 1)),
        _ => {}
    }
    let (digits, pm, used) = if let Some(digits) = first.strip_suffix("am") {
        (digits.to_string(), Some(false), 1)
    } else if let Some(digits) = first.strip_suffix("pm") {
        (digits.to_string(), Some(true), 1)
    } else {
        match words.get(1).map(|word| word.to_lowercase()).as_deref() {
            Some("am") => (first.clone(), Some(false), 2),
            Some("pm") => (first.clone(), Some(true), 2),
            _ => (first.clone(), None, 1),
        }
    };
    if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit() || c == ':') {
        return None;
    }
    let (hour, minute) = match digits.split_once(':') {
        // (Two digits of minutes: "1:1" is a meeting, not a time.)
        Some((hour, minute)) if minute.len() == 2 => (hour.parse::<u32>().ok()?, minute.parse::<u32>().ok()?),
        Some(_) => return None,
        None => (digits.parse::<u32>().ok()?, 0),
    };
    let hour = match pm {
        Some(pm) if (1..=12).contains(&hour) => hour % 12 + if pm { 12 } else { 0 },
        Some(_) => return None,
        None if digits.contains(':') || after_at => {
            if (1..=7).contains(&hour) && !digits.starts_with('0') { hour + 12 } else { hour }
        }
        None => return None,
    };
    chrono::NaiveTime::from_hms_opt(hour, minute, 0).map(|time| (time, used))
}

/// A length of time at the head of `words` ("45m", "1.5h", "90
/// minutes"), in minutes, and how many of the words it took.
fn length_at(words: &[&str]) -> Option<(i64, usize)> {
    let first = words.first()?.to_lowercase();
    let split = first.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(first.len());
    let (number, unit) = first.split_at(split);
    let number: f32 = number.parse().ok()?;
    let (unit, used) = if unit.is_empty() { (words.get(1)?.to_lowercase(), 2) } else { (unit.to_string(), 1) };
    let minutes = match unit.as_str() {
        "m" | "min" | "mins" | "minute" | "minutes" => number,
        "h" | "hr" | "hrs" | "hour" | "hours" => number * 60.,
        _ => return None,
    };
    (5. ..=24. * 60.).contains(&minutes).then(|| (minutes.round() as i64, used))
}

/// A new event written as a line ("lunch with Felix tomorrow 1pm",
/// "standup fri 9:30 for 15m"): its title, start and end. It must give a
/// time of day and leave words for a title; its day is today unless it
/// names one (as `parse_day` reads them), and it runs thirty minutes
/// unless it says how long.
pub fn parse_quick_add(line: &str, now: chrono::NaiveDateTime) -> Option<(String, chrono::NaiveDateTime, chrono::NaiveDateTime)> {
    let words: Vec<&str> = line.split_whitespace().collect();
    let mut used = vec![false; words.len()];
    let take = |used: &mut Vec<bool>, at: usize, n: usize, lead: &str| {
        for slot in used.iter_mut().skip(at).take(n) {
            *slot = true;
        }
        // (The little word before it goes with it: "at 3", "for 1h", "on friday".)
        if at > 0 && !used[at - 1] && words[at - 1].eq_ignore_ascii_case(lead) {
            used[at - 1] = true;
        }
    };
    let time = (0..words.len()).find_map(|at| {
        let after_at = at > 0 && words[at - 1].eq_ignore_ascii_case("at");
        clock_at(&words[at..], after_at).map(|(time, n)| (at, time, n))
    });
    let (at, time, n) = time?;
    take(&mut used, at, n, "at");
    let mut length = chrono::Duration::minutes(30);
    if let Some((at, minutes, n)) = (0..words.len()).filter(|at| !used[*at]).find_map(|at| length_at(&words[at..]).map(|(minutes, n)| (at, minutes, n))) {
        length = chrono::Duration::minutes(minutes);
        take(&mut used, at, n, "for");
    }
    // The day: the longest run of words left that names one.
    let mut day = now.date();
    'named: for n in (1..=3usize).rev() {
        for at in 0..(words.len() + 1).saturating_sub(n) {
            if used[at..at + n].iter().any(|used| *used) {
                continue;
            }
            if let Some(found) = parse_day(&words[at..at + n].join(" "), now.date()) {
                day = found;
                take(&mut used, at, n, "on");
                break 'named;
            }
        }
    }
    let title = words.iter().zip(&used).filter(|(_, used)| !**used).map(|(word, _)| *word).collect::<Vec<_>>().join(" ");
    if title.is_empty() {
        return None;
    }
    let start = day.and_time(time);
    Some((title, start, start + length))
}

/// `month` and `day` with no year given: this year's, or next year's once
/// that is some months past ("jan 5" in December).
fn yearless(month: u32, day: u32, today: chrono::NaiveDate) -> Option<chrono::NaiveDate> {
    use chrono::Datelike as _;
    let this = chrono::NaiveDate::from_ymd_opt(today.year(), month, day)?;
    if (today - this).num_days() > 92 { chrono::NaiveDate::from_ymd_opt(today.year() + 1, month, day) } else { Some(this) }
}

/// The day some words name, from `today`: "today", "tomorrow", a weekday
/// (the next one), "nov 20" or "20 nov" (with a year or without),
/// "11/20", "11/20/2027", "2027-11-20".
pub fn parse_day(query: &str, today: chrono::NaiveDate) -> Option<chrono::NaiveDate> {
    use chrono::Datelike as _;
    const DAYS: [&str; 7] = ["monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday"];
    const MONTHS: [&str; 12] = ["january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december"];
    let words: Vec<String> = query.to_lowercase().replace(',', " ").split_whitespace().map(String::from).collect();
    let q = words.join(" ");
    match q.as_str() {
        "today" => return Some(today),
        "tomorrow" => return today.succ_opt(),
        "yesterday" => return today.pred_opt(),
        "next week" => return Some(today + chrono::Duration::days(7)),
        "last week" => return Some(today - chrono::Duration::days(7)),
        _ => {}
    }
    let word = q.strip_prefix("next ").unwrap_or(&q);
    if word.len() >= 3 {
        if let Some(ix) = DAYS.iter().position(|day| day.starts_with(word)) {
            let ahead = (ix as i64 - i64::from(today.weekday().num_days_from_monday())).rem_euclid(7);
            return Some(today + chrono::Duration::days(if ahead == 0 { 7 } else { ahead }));
        }
    }
    if let Ok(day) = chrono::NaiveDate::parse_from_str(&q, "%Y-%m-%d") {
        return Some(day);
    }
    let parts: Vec<&str> = q.split('/').collect();
    if (2..=3).contains(&parts.len()) && parts.iter().all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit())) {
        let (month, day) = (parts[0].parse().ok()?, parts[1].parse().ok()?);
        return match parts.get(2) {
            Some(year) => chrono::NaiveDate::from_ymd_opt(year.parse::<i32>().ok().map(|year| if year < 100 { 2000 + year } else { year })?, month, day),
            None => yearless(month, day, today),
        };
    }
    let month_of = |word: &str| (word.len() >= 3).then(|| MONTHS.iter().position(|month| month.starts_with(word))).flatten().map(|ix| ix as u32 + 1);
    let (month, day, rest) = match words.as_slice() {
        [a, b, rest @ ..] => match (month_of(a), b.parse::<u32>().ok(), a.parse::<u32>().ok(), month_of(b)) {
            (Some(month), Some(day), _, _) => (month, day, rest),
            (_, _, Some(day), Some(month)) => (month, day, rest),
            _ => return None,
        },
        _ => return None,
    };
    match rest {
        [] => yearless(month, day, today),
        [year] => chrono::NaiveDate::from_ymd_opt(year.parse().ok()?, month, day),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_line_reads_as_a_new_event() {
        let d = |y, m, d, h, min| chrono::NaiveDate::from_ymd_opt(y, m, d).unwrap().and_hms_opt(h, min, 0).unwrap();
        // A Tuesday morning.
        let now = d(2026, 11, 10, 9, 20);
        let read = |line: &str| super::parse_quick_add(line, now);
        assert_eq!(read("lunch with Felix tomorrow 1pm"), Some(("lunch with Felix".to_string(), d(2026, 11, 11, 13, 0), d(2026, 11, 11, 13, 30))));
        assert_eq!(read("Standup fri 9:30 for 15m"), Some(("Standup".to_string(), d(2026, 11, 13, 9, 30), d(2026, 11, 13, 9, 45))));
        assert_eq!(read("Design review at 3 on nov 20 1.5h"), Some(("Design review".to_string(), d(2026, 11, 20, 15, 0), d(2026, 11, 20, 16, 30))));
        assert_eq!(read("retro 2 pm"), Some(("retro".to_string(), d(2026, 11, 10, 14, 0), d(2026, 11, 10, 14, 30))));
        assert_eq!(read("Planning 11/20 noon"), Some(("Planning".to_string(), d(2026, 11, 20, 12, 0), d(2026, 11, 20, 12, 30))));
        // No time of day, or nothing left for a title: not a new event.
        assert_eq!(read("scrum"), None);
        assert_eq!(read("friday"), None);
        assert_eq!(read("tomorrow 1pm"), None);
        assert_eq!(read("Q3 planning"), None);
    }

    #[test]
    fn words_name_a_day() {
        let d = |y, m, d| chrono::NaiveDate::from_ymd_opt(y, m, d).unwrap();
        // A Tuesday.
        let today = d(2026, 11, 10);
        assert_eq!(super::parse_day("tomorrow", today), Some(d(2026, 11, 11)));
        assert_eq!(super::parse_day("Friday", today), Some(d(2026, 11, 13)));
        assert_eq!(super::parse_day("tue", today), Some(d(2026, 11, 17)));
        assert_eq!(super::parse_day("nov 20", today), Some(d(2026, 11, 20)));
        assert_eq!(super::parse_day("20 November, 2027", today), Some(d(2027, 11, 20)));
        assert_eq!(super::parse_day("11/20", today), Some(d(2026, 11, 20)));
        assert_eq!(super::parse_day("1/5/27", today), Some(d(2027, 1, 5)));
        assert_eq!(super::parse_day("2027-01-05", today), Some(d(2027, 1, 5)));
        assert_eq!(super::parse_day("scrum", today), None);
        assert_eq!(super::parse_day("feb 30", today), None);
    }

    #[test]
    fn a_one_to_one_is_no_time_of_day() {
        let d = |y, m, d, h, min| chrono::NaiveDate::from_ymd_opt(y, m, d).unwrap().and_hms_opt(h, min, 0).unwrap();
        let read = |line: &str| super::parse_quick_add(line, d(2026, 11, 10, 9, 20)).map(|(title, start, _)| (title, start));
        assert_eq!(read("1:1 Felix"), None);
        assert_eq!(read("1:1 with Felix tomorrow 2pm"), Some(("1:1 with Felix".into(), d(2026, 11, 11, 14, 0))));
        assert_eq!(read("standup 07:30"), Some(("standup".into(), d(2026, 11, 10, 7, 30))));
        assert_eq!(read("standup 7:30"), Some(("standup".into(), d(2026, 11, 10, 19, 30))), "a working day's, as before");
    }

    #[test]
    fn a_date_long_past_is_next_years() {
        let d = |y, m, d| chrono::NaiveDate::from_ymd_opt(y, m, d).unwrap();
        let christmas_eve = d(2026, 12, 24);
        assert_eq!(super::parse_day("jan 5", christmas_eve), Some(d(2027, 1, 5)));
        assert_eq!(super::parse_day("1/5", christmas_eve), Some(d(2027, 1, 5)));
        assert_eq!(super::parse_day("dec 1", christmas_eve), Some(d(2026, 12, 1)), "one lately past is meant");
        assert_eq!(super::parse_day("jan 5 2026", christmas_eve), Some(d(2026, 1, 5)));
    }
}
