use super::*;

/// Render reaction badges (Fluent emoji image + count) as a small row.
/// Clicking a badge toggles your own reaction of that kind; yours is tinted.
/// Prepare Teams message HTML for the native renderer and collect inline image
/// object ids. Emoji images become their Unicode `alt`; AMS/asyncgw images are
/// removed from the text (their object id is returned so they can be fetched and
/// rendered as real images).
pub(super) fn process_message_html(html: &str) -> (String, Vec<MsgImage>) {
    // Mentions become links the renderer colours (their href is inert), and
    // the composer's spacing spans are unwrapped: a lone space inside its
    // own span is dropped by the renderer, which glued "Adrian Pierce"
    // into one word.
    let html = unwrap_spacing_spans(&mentions_to_links(html));
    let html = html.as_str();
    let mut out = String::with_capacity(html.len());
    let mut images = Vec::new();
    let mut rest = html;
    while let Some(start) = rest.find("<img") {
        out.push_str(&rest[..start]);
        let Some(end) = rest[start..].find('>') else {
            rest = &rest[start + 4..];
            continue;
        };
        let tag = &rest[start..start + end + 1];
        if tag.contains("schema.skype.com/Emoji") {
            out.push_str(&attr(tag, "alt").unwrap_or_else(|| "🙂".into()));
        } else if let Some(id) = attr(tag, "src").as_deref().and_then(ams_object_id) {
            let dim = |name| attr(tag, name).and_then(|v| v.parse::<f32>().ok());
            images.push(MsgImage {
                id,
                w: dim("width"),
                h: dim("height"),
                url: None,
            });
            out.push_str(PICTURE_MARK);
        } else if let Some(src) = attr(tag, "src").filter(|s| s.starts_with("https://") || s.starts_with("http://")) {
            // A picture hosted elsewhere (Giphy GIFs come this way).
            let dim = |name| attr(tag, name).and_then(|v| v.parse::<f32>().ok());
            images.push(MsgImage {
                id: src.clone(),
                w: dim("width"),
                h: dim("height"),
                url: Some(src),
            });
            out.push_str(PICTURE_MARK);
        }
        rest = &rest[start + end + 1..];
    }
    out.push_str(rest);
    // The composer wraps an inserted picture in empty paragraphs; with the
    // picture drawn on its own, they'd be blank lines in the bubble. Only
    // those right around a picture go: an empty paragraph elsewhere is a
    // blank line the sender typed, and stays one.
    let out = strip_picture_padding(&out);
    // The composer writes ordinary spacing as non-breaking spaces (before an
    // emoji, at a line's end); as glue they'd forbid wrapping there and make
    // ragged lines. Emoji sit in the flow as pictures, so a plain space does.
    // A paragraph that is nothing but one stays as it is: that's a blank line.
    let out = out.replace(BLANK_LINE, "\u{0}").replace("&nbsp;", " ").replace('\u{0}', BLANK_LINE);
    // Blank lines at the very end (a post's padding) would only lengthen
    // the bubble.
    let mut out = out;
    loop {
        let trimmed = out.trim_end();
        match trimmed.strip_suffix(BLANK_LINE) {
            Some(rest) => {
                let keep = rest.len();
                out.truncate(keep);
            }
            None => {
                let keep = trimmed.len();
                out.truncate(keep);
                break;
            }
        }
    }
    let mut html = rewrite_emoticon_spans(&out);
    // Emoji-only messages render large, like Teams does.
    if html_to_text(&html).trim().is_empty() && html.contains("/emoticons/") {
        html = html.replace(r#"width="20" height="20""#, r#"width="40" height="40""#);
    }
    (html, images)
}

/// Replace Teams emoticon spans
/// (`<span type="(key)" class="animated-emoticon-…">🙂</span>`) with `<img>`
/// tags pointing at the Fluent emoji assets on the Teams CDN, so inline emoji
/// render as the real Teams artwork instead of relying on an emoji font. The
/// span's `type` key doubles as the CDN asset id; the Unicode inner text is
/// kept as `alt`, which is also the fallback when the key can't be parsed.
pub(super) fn rewrite_emoticon_spans(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(start) = rest.find("<span") {
        let Some(tag_end) = rest[start..].find('>') else {
            break;
        };
        let tag = &rest[start..start + tag_end + 1];
        let after_tag = &rest[start + tag_end + 1..];
        let close = after_tag.find("</span>");
        if !tag.contains("animated-emoticon") || close.is_none() {
            out.push_str(&rest[..start + tag_end + 1]);
            rest = after_tag;
            continue;
        }
        let close = close.unwrap();
        let unicode = &after_tag[..close];
        out.push_str(&rest[..start]);
        let key = attr(tag, "type")
            .map(|t| t.trim_matches(['(', ')']).to_string())
            .filter(|k| !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'));
        match key {
            // Inside a span: the HTML renderer treats a bare <img> in a
            // paragraph as a block of its own (breaking the line before
            // and after), but one wrapped in an inline element flows with
            // the text.
            Some(key) => out.push_str(&fluent_emoji_img(&key, unicode)),
            None => out.push_str(unicode),
        }
        rest = &after_tag[close + "</span>".len()..];
    }
    out.push_str(rest);
    out
}

/// `<span itemtype="http://schema.skype.com/Mention" itemid="N">Name</span>`
/// becomes `<a href="mention:N">Name</a>`: the renderer colours links, and
/// the href is intercepted so it never opens.
pub(super) fn mentions_to_links(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(start) = rest.find("<span") {
        let Some(tag_end) = rest[start..].find('>') else { break };
        let tag = &rest[start..start + tag_end + 1];
        let after = &rest[start + tag_end + 1..];
        let is_mention = tag.contains("schema.skype.com/Mention");
        let Some(close) = after.find("</span>") else { break };
        let inner = &after[..close];
        if !is_mention || inner.contains("<span") {
            out.push_str(&rest[..start + tag_end + 1]);
            rest = after;
            continue;
        }
        out.push_str(&rest[..start]);
        let id = attr(tag, "itemid").unwrap_or_default();
        out.push_str(&format!(r#"<a href="mention:{id}">{inner}</a>"#));
        rest = &after[close + "</span>".len()..];
    }
    out.push_str(rest);
    out
}

/// Unwrap `<span style="font-size:inherit">…</span>` (the composer's
/// wrapper around plain runs), when it holds no further span.
pub(super) fn unwrap_spacing_spans(html: &str) -> String {
    const OPEN: &str = r#"<span style="font-size:inherit">"#;
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(start) = rest.find(OPEN) {
        let after = &rest[start + OPEN.len()..];
        let Some(close) = after.find("</span>") else { break };
        let inner = &after[..close];
        if inner.contains("<span") {
            out.push_str(&rest[..start + OPEN.len()]);
            rest = after;
            continue;
        }
        out.push_str(&rest[..start]);
        out.push_str(inner);
        rest = &after[close + "</span>".len()..];
    }
    out.push_str(rest);
    out
}

/// Where a picture was pulled out of the text, until its padding is dealt with.
pub(super) const PICTURE_MARK: &str = "<!--picture-->";
/// The composer's blank line.
pub(super) const BLANK_LINE: &str = "<p>&nbsp;</p>";

/// Remove the blank paragraphs directly before and after each picture mark,
/// and the marks themselves.
pub(super) fn strip_picture_padding(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(at) = rest.find(PICTURE_MARK) {
        out.push_str(&rest[..at]);
        // Before: trailing whitespace, then a blank line, then whitespace.
        loop {
            let trimmed = out.trim_end();
            if let Some(stripped) = trimmed.strip_suffix(BLANK_LINE) {
                let keep = stripped.len();
                out.truncate(keep);
            } else {
                let keep = trimmed.len();
                out.truncate(keep);
                break;
            }
        }
        rest = &rest[at + PICTURE_MARK.len()..];
        // After: the same, forward.
        loop {
            let trimmed = rest.trim_start();
            if let Some(stripped) = trimmed.strip_prefix(BLANK_LINE) {
                rest = stripped;
            } else {
                rest = trimmed;
                break;
            }
        }
        out.push('\n');
    }
    out.push_str(rest);
    out
}

/// An inline Fluent emoji picture for the HTML renderer, wrapped so it flows
/// with the text around it; `alt` is the Unicode fallback.
pub(super) fn fluent_emoji_img(key: &str, unicode: &str) -> String {
    format!(
        r#"<span><img src="https://statics.teams.cdn.office.net/evergreen-assets/personal-expressions/v2/assets/emoticons/{key}/default/20_f.png" width="20" height="20" alt="{unicode}"></span>"#
    )
}

/// Extract the AMS object id from an image src (`.../objects/<id>/views/...`).
pub(super) fn ams_object_id(src: &str) -> Option<String> {
    let after = src.split("/objects/").nth(1)?;
    let id = after.split('/').next()?;
    (!id.is_empty()).then(|| id.to_string())
}

/// Extract an HTML attribute value (double-quoted) from a tag string.
pub(super) fn attr(tag: &str, name: &str) -> Option<String> {
    let key = format!("{name}=\"");
    let start = tag.find(&key)? + key.len();
    let end = tag[start..].find('"')? + start;
    Some(tag[start..end].to_string())
}

/// Unicode fallback for a reaction key (used if the bundled image is missing).
/// An invisible layer that notes its (its parent's) painted bounds.
/// Escape text embedded into message HTML (a reply quote's author/preview).
pub(super) fn escape_text(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

#[cfg(test)]
mod message_html_tests {
    use super::*;

    #[test]
    fn a_typed_blank_line_survives_the_space_conversion() {
        let (html, images) = process_message_html("<p>one&nbsp;two</p>\n<p>&nbsp;</p>\n<p>three</p>");
        assert!(images.is_empty());
        assert_eq!(html, "<p>one two</p>\n<p>&nbsp;</p>\n<p>three</p>");
    }

    #[test]
    fn mentions_become_inert_links_with_their_spacing_kept() {
        let (html, _) = process_message_html(
            "<p><span itemtype=\"http://schema.skype.com/Mention\" itemscope=\"\" itemid=\"0\">Adrian</span><span style=\"font-size:inherit\">&nbsp;</span><span itemtype=\"http://schema.skype.com/Mention\" itemscope=\"\" itemid=\"1\">Pierce</span><span style=\"font-size:inherit\">&nbsp;/&nbsp;</span>hi</p>",
        );
        assert_eq!(html, "<p><a href=\"mention:0\">Adrian</a> <a href=\"mention:1\">Pierce</a> / hi</p>");
    }

    #[test]
    fn trailing_blank_lines_are_trimmed() {
        let (html, _) = process_message_html("<p>done</p>\n<p>&nbsp;</p>\n<p><span style=\"font-size:inherit\">&nbsp;</span></p>\n");
        assert_eq!(html, "<p>done</p>");
    }

    #[test]
    fn only_the_blank_lines_around_a_picture_go() {
        let (html, images) = process_message_html(
            "<p>look:</p>\n<p>&nbsp;</p>\n<img src=\"https://x/a.gif\" width=\"1\" height=\"1\">\n<p>&nbsp;</p>\n<p>&nbsp;</p>\n<p>after</p>",
        );
        assert_eq!(images.len(), 1);
        assert_eq!(html, "<p>look:</p>\n<p>after</p>");
    }
}
