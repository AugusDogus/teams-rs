//! Small presentation helpers shared across the UI.

/// Convert a Teams HTML message body into readable plain text. This is a
/// deliberately small pass: strip tags, decode the handful of entities Teams
/// emits, and collapse whitespace. Rich rendering can come later.
pub fn html_to_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut chars = html.chars().peekable();
    let mut in_tag = false;
    while let Some(c) = chars.next() {
        match c {
            '<' => {
                // Turn block/break tags into newlines so multi-paragraph
                // messages don't run together.
                let mut tag = String::new();
                for t in chars.by_ref() {
                    if t == '>' {
                        break;
                    }
                    tag.push(t);
                }
                let name = tag.trim_start_matches('/').trim();
                let name = name.split_whitespace().next().unwrap_or("").to_lowercase();
                if matches!(name.as_str(), "br" | "p" | "div" | "li") {
                    if !out.ends_with('\n') && !out.is_empty() {
                        out.push('\n');
                    }
                }
                let _ = in_tag;
            }
            '&' => {
                let mut ent = String::new();
                while let Some(&t) = chars.peek() {
                    if t == ';' {
                        chars.next();
                        break;
                    }
                    if ent.len() > 8 {
                        break;
                    }
                    ent.push(t);
                    chars.next();
                }
                out.push_str(match ent.as_str() {
                    "amp" => "&",
                    "lt" => "<",
                    "gt" => ">",
                    "quot" => "\"",
                    "#39" | "apos" => "'",
                    "nbsp" => " ",
                    _ => "",
                });
            }
            _ => out.push(c),
        }
    }
    // Collapse runs of blank lines and trim each line.
    let mut lines: Vec<&str> = out.lines().map(|l| l.trim()).collect();
    lines.retain(|l| !l.is_empty());
    lines.join("\n")
}

/// Format an ISO-8601 timestamp as a short local time string. Falls back to the
/// raw input if it can't be parsed.
pub fn short_time(iso: &str) -> String {
    match chrono::DateTime::parse_from_rfc3339(iso) {
        Ok(dt) => {
            let local = dt.with_timezone(&chrono::Local);
            local.format("%b %-d, %-I:%M %p").to_string()
        }
        Err(_) => iso.to_string(),
    }
}
