//! Small presentation helpers shared across the UI.

/// One-line sidebar preview for a message body: its text, or, when it has
/// none, what it carries instead ("📷 Image", "😀" for an emoji-only message,
/// "GIF", "📎 File"), the way the Teams client describes it.
pub fn preview_text(html: &str) -> String {
    let text = html_to_text(html).replace('\n', " ");
    let text = text.trim();
    if !text.is_empty() {
        return text.to_string();
    }
    let lower = html.to_lowercase();
    // Emoji-only: Teams puts the emoji character in the img's alt.
    if lower.contains("/emoticons/") {
        let alts: Vec<String> = attr_values(html, "alt").into_iter().filter(|a| !a.is_empty()).collect();
        if !alts.is_empty() {
            return alts.join("");
        }
    }
    if lower.contains("itemtype=\"http://schema.skype.com/giphy\"") || lower.contains("giphy") {
        return "GIF".to_string();
    }
    let images = lower.matches("<img").count();
    if images > 1 {
        return format!("📷 {images} images");
    }
    if images == 1 {
        return "📷 Image".to_string();
    }
    if lower.contains("<attachment") || lower.contains("schema.skype.com/file") {
        return "📎 File".to_string();
    }
    String::new()
}

/// Values of every `name="…"` attribute in `html`, in order.
fn attr_values(html: &str, name: &str) -> Vec<String> {
    let needle = format!("{name}=\"");
    let mut out = Vec::new();
    let mut rest = html;
    while let Some(i) = rest.find(&needle) {
        rest = &rest[i + needle.len()..];
        let Some(end) = rest.find('"') else { break };
        out.push(rest[..end].to_string());
        rest = &rest[end..];
    }
    out
}

/// Convert a Teams HTML message body into readable plain text. This is a
/// deliberately small pass: strip tags, decode the handful of entities Teams
/// emits, and collapse whitespace. Rich rendering can come later.
pub fn html_to_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut chars = html.chars().peekable();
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
                if matches!(name.as_str(), "br" | "p" | "div" | "li")
                    && !out.ends_with('\n')
                    && !out.is_empty()
                {
                    out.push('\n');
                }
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

#[cfg(test)]
mod preview_tests {
    use super::preview_text;

    #[test]
    fn previews_describe_media_when_there_is_no_text() {
        assert_eq!(preview_text("<p>hello <b>there</b></p>"), "hello there");
        assert_eq!(preview_text(r#"<p><img src="https://x/objects/0-abc/views/imgo" itemtype="http://schema.skype.com/AMSImage"></p>"#), "📷 Image");
        assert_eq!(preview_text(r#"<img src="a"><img src="b">"#), "📷 2 images");
        assert_eq!(preview_text(r#"<p><img itemtype="http://schema.skype.com/Emoji" src="https://cdn/emoticons/laugh/default/20_f.png" alt="😆"></p>"#), "😆");
        assert_eq!(preview_text(r#"<img itemtype="http://schema.skype.com/Giphy" src="https://giphy.com/x.gif">"#), "GIF");
        assert_eq!(preview_text(""), "");
    }
}
