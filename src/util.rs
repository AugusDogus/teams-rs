//! Small presentation helpers shared across the UI.

use serde::{Deserialize, Serialize};

/// What a text-less message carries, drawn as an icon in the sidebar so it
/// lines up with the text (colour emoji sit off the baseline).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PreviewIcon {
    Image,
    File,
}

/// One-line sidebar preview of a message body.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Preview {
    pub icon: Option<PreviewIcon>,
    pub text: String,
}

impl Preview {
    /// The message's text, or, when it has none, what it carries instead
    /// ("Image", the emoji of an emoji-only message, "GIF", "File"), the way
    /// the Teams client describes it. `from_me` adds the "You: " prefix; the
    /// line is capped at 80 characters.
    pub fn line(html: &str, from_me: bool) -> Preview {
        let prefix = if from_me { "You: " } else { "" };
        let mut p = Preview::of(html);
        let mut s = format!("{prefix}{}", p.text);
        if s.chars().count() > 80 {
            s = s.chars().take(80).collect::<String>() + "…";
        }
        p.text = s;
        p
    }

    fn of(html: &str) -> Preview {
        let text = |t: &str| Preview { icon: None, text: t.to_string() };
        let plain = html_to_text(html).replace('\n', " ");
        let plain = plain.trim();
        if !plain.is_empty() {
            return text(plain);
        }
        let lower = html.to_lowercase();
        // Emoji-only: Teams puts the emoji character in the img's alt.
        if lower.contains("/emoticons/") {
            let alts: Vec<String> = attr_values(html, "alt").into_iter().filter(|a| !a.is_empty()).collect();
            if !alts.is_empty() {
                return text(&alts.join(""));
            }
        }
        if lower.contains("giphy") {
            return text("GIF");
        }
        let images = lower.matches("<img").count();
        if images > 0 {
            let label = if images > 1 { format!("{images} images") } else { "Image".to_string() };
            return Preview { icon: Some(PreviewIcon::Image), text: label };
        }
        if lower.contains("<attachment") || lower.contains("schema.skype.com/file") {
            return Preview { icon: Some(PreviewIcon::File), text: "File".to_string() };
        }
        Preview::default()
    }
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
    use super::{Preview, PreviewIcon};

    fn p(html: &str) -> (Option<PreviewIcon>, String) {
        let p = Preview::line(html, false);
        (p.icon, p.text)
    }

    #[test]
    fn previews_describe_media_when_there_is_no_text() {
        assert_eq!(p("<p>hello <b>there</b></p>"), (None, "hello there".into()));
        assert_eq!(
            p(r#"<p><img src="https://x/objects/0-abc/views/imgo" itemtype="http://schema.skype.com/AMSImage"></p>"#),
            (Some(PreviewIcon::Image), "Image".into())
        );
        assert_eq!(p(r#"<img src="a"><img src="b">"#), (Some(PreviewIcon::Image), "2 images".into()));
        assert_eq!(
            p(r#"<p><img itemtype="http://schema.skype.com/Emoji" src="https://cdn/emoticons/laugh/default/20_f.png" alt="😆"></p>"#),
            (None, "😆".into())
        );
        assert_eq!(p(r#"<img itemtype="http://schema.skype.com/Giphy" src="https://giphy.com/x.gif">"#), (None, "GIF".into()));
        assert_eq!(p(""), (None, String::new()));
        assert_eq!(Preview::line("<img src='a'>", true).text, "You: Image");
    }
}
