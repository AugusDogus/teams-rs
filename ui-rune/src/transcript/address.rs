//! A message's HTML as the GPUI app draws it (`body_html` in its
//! `messages.rs`, from which these are taken): a long bare web address
//! drawn short, the whole of it in its link and in what is copied, and a
//! channel post's own heading line set as its title.

/// The longest a site's name is drawn whole.
const SITE_SHOWN: usize = 48;
/// The longest a path is shown whole after its site.
const PATH_SHOWN: usize = 16;

/// A web address drawn short, when it is long: the scheme off, a very
/// long site name as its start and its end (the end says whose site it
/// is), then the first of the path, an ellipsis and its last few letters.
/// `None` for an address short enough to show as it is.
pub fn short_address(address: &str) -> Option<String> {
    let shown = address.strip_prefix("https://").or_else(|| address.strip_prefix("http://")).unwrap_or(address);
    let shown = shown.strip_prefix("www.").unwrap_or(shown).trim_end_matches('/');
    let (site, path) = shown.split_once('/').unwrap_or((shown, ""));
    let site_len = site.chars().count();
    let letters = |text: &str, skip: usize, take: usize| text.chars().skip(skip).take(take).collect::<String>();
    // A very long site name keeps most of its start (what tells one
    // deployment from another) and its end (whose site it is).
    // Cut between its words where it has them ("ask-git-t3-margot-…-larkspur
    // .vercel.app"): the first few, an ellipsis, the last, and the rest of
    // the name whole.
    let site = if site_len > SITE_SHOWN {
        let (label, rest) = site.split_once('.').map_or((site, String::new()), |(label, rest)| (label, format!(".{rest}")));
        let words: Vec<&str> = label.split('-').collect();
        let mut head = String::new();
        for word in words.iter().take(words.len().saturating_sub(1)) {
            if head.chars().count() + word.chars().count() + 1 > 19 {
                break;
            }
            if !head.is_empty() {
                head.push('-');
            }
            head.push_str(word);
        }
        match words.last() {
            Some(last) if words.len() > 2 && !head.is_empty() && rest.chars().count() <= 16 => format!("{head}-…-{last}{rest}"),
            _ => format!("{}…{}", letters(site, 0, 28), letters(site, site_len - 11, 11)),
        }
    } else {
        site.to_string()
    };
    // A long path is its first part and its last few letters ("chat/…e6b66"):
    // enough to tell one address from another, the whole of it in the link.
    let path_len = path.chars().count();
    let short = if path.is_empty() {
        site
    } else if path_len <= PATH_SHOWN {
        format!("{site}/{path}")
    } else {
        let first = path.split(['/', '?', '#']).next().unwrap_or_default();
        let tail = letters(path, path_len - 5, 5);
        if first.chars().count() <= 12 && first.len() < path.len() { format!("{site}/{first}/…{tail}") } else { format!("{site}/…{tail}") }
    };
    (short != address).then_some(short)
}

/// A message's HTML with each long bare web address (a link whose text is
/// its own address) drawn short (see `short_address`:
/// "ask.larkspur.example/chat/19f5e03e-86de-4310-8df7-…e6b66").
/// With it, each short form beside the address it stands for, so a copy
/// can put the address back.
pub fn shortened_links(html: &str) -> (String, Vec<(String, String)>) {
    if !html.contains("<a ") {
        return (html.to_string(), Vec::new());
    }
    let plain = |s: &str| s.replace("&amp;", "&");
    let mut out = String::with_capacity(html.len());
    let mut pairs = Vec::new();
    let mut rest = html;
    while let Some(at) = rest.find("<a ") {
        let (before, tag) = rest.split_at(at);
        out.push_str(before);
        // The tag, its text and its close; anything unexpected is kept as is.
        let parts = tag.find('>').and_then(|end| tag[end + 1..].find("</a>").map(|close| (end, end + 1 + close)));
        let Some((tag_end, close)) = parts else {
            out.push_str(tag);
            rest = "";
            break;
        };
        let (open, inner) = (&tag[..=tag_end], &tag[tag_end + 1..close]);
        let href = open.find("href=\"").map(|h| &open[h + 6..]).and_then(|h| h.find('"').map(|q| plain(&h[..q])));
        let text = plain(inner);
        let bare = href.as_deref().is_some_and(|href| !inner.contains('<') && text.starts_with("http") && text.trim_end_matches('/') == href.trim_end_matches('/'));
        out.push_str(open);
        match bare.then(|| short_address(&text)).flatten() {
            Some(short) => {
                out.push_str(&short.replace('&', "&amp;"));
                pairs.push((short, text));
            }
            None => out.push_str(inner),
        }
        out.push_str("</a>");
        rest = &tag[close + 4..];
    }
    out.push_str(rest);
    (out, pairs)
}

/// A post whose first bold line reads as a heading (a paragraph that
/// opens with a bold run of a dozen letters or more, alone on its line and
/// not a label ending in a colon) has that line set as a title: the body's
/// size, heavier, on a line of its own (a step under the header's own
/// title). Posts carry no subject of their own when written this way.
pub fn post_title(html: &str) -> String {
    let mut from = 0;
    while let Some(at) = html[from..].find("<p><strong>").map(|at| at + from) {
        let inner = at + "<p><strong>".len();
        let Some(close) = html[inner..].find("</strong>").map(|c| c + inner) else { break };
        let after = &html[close + "</strong>".len()..];
        let title = &html[inner..close];
        let text = teams_core::util::html_to_text(title);
        let letters = text.trim().chars().count();
        // What follows the bold run: a line break (the paragraph goes on)
        // or the paragraph's end.
        let rest = if let Some(rest) = after.strip_prefix("<br>") {
            Some(format!("<p>{}", rest.trim_start()))
        } else {
            after.strip_prefix("</p>").map(str::to_string)
        };
        match rest {
            Some(rest) if (12..=90).contains(&letters) && !text.trim().ends_with(':') && !title.contains("<br") => {
                return format!("{}<h5>{title}</h5>{rest}", &html[..at]);
            }
            _ => from = close,
        }
    }
    html.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A long bare address is drawn short and paired with the whole of it;
    /// a short one, and a link with words of its own, are left alone.
    #[test]
    fn long_bare_addresses_are_drawn_short_and_copied_whole() {
        let long = "https://ask-git-t3-margot-pending-tols-larkspur.vercel.app/chat/00000000-0000-4000-8000-0000000e7d7f";
        let html = format!(
            "<p>See <a href=\"{long}\" title=\"{long}\">{long}</a>, <a href=\"https://larkspur.example/a?b=1&amp;c=2\">https://larkspur.example/a?b=1&amp;c=2</a> and <a href=\"{long}\">the chat</a>.</p>"
        );
        let (shown, pairs) = shortened_links(&html);
        let short = "ask-git-t3-margot-pending-tols-larkspur.vercel.app/chat/…e7d7f";
        assert_eq!(pairs, vec![(short.to_string(), long.to_string()), ("larkspur.example/a?b=1&c=2".to_string(), "https://larkspur.example/a?b=1&c=2".to_string())]);
        assert_eq!(
            shown,
            format!(
                "<p>See <a href=\"{long}\" title=\"{long}\">{short}</a>, <a href=\"https://larkspur.example/a?b=1&amp;c=2\">larkspur.example/a?b=1&amp;c=2</a> and <a href=\"{long}\">the chat</a>.</p>"
            )
        );
        assert_eq!(shortened_links("<p>no links, an ellipsis…</p>"), ("<p>no links, an ellipsis…</p>".to_string(), Vec::new()));
        assert_eq!(short_address("https://ask-git-t3-margot-pending-tols-larkspur.vercel.app").as_deref(), Some("ask-git-t3-margot-pending-tols-larkspur.vercel.app"));
        assert_eq!(
            short_address("https://ask-git-t3-margot-pending-tols-and-more-of-the-same-larkspur.vercel.app").as_deref(),
            Some("ask-git-t3-margot-…-larkspur.vercel.app")
        );
        assert_eq!(short_address("https://ask.larkspur.example/chat/00000000-0000-4000-8000-0000000e6b66").as_deref(), Some("ask.larkspur.example/chat/…e6b66"));
        assert_eq!(short_address("https://larkspur.example/apartments").as_deref(), Some("larkspur.example/apartments"));
        assert_eq!(short_address("larkspur.example/apartments"), None);
    }

    #[test]
    fn a_posts_bold_line_becomes_its_title() {
        assert_eq!(post_title("<p>Hi all</p><p><strong>Margot: pending TOLs (#263)</strong><br>\r\nAsk can count them.</p>"), "<p>Hi all</p><h5>Margot: pending TOLs (#263)</h5><p>Ask can count them.</p>");
        assert_eq!(post_title("<p><strong>Release notes for today</strong></p><p>Body</p>"), "<h5>Release notes for today</h5><p>Body</p>");
        // A label before its value, a short bold word and bold inside a sentence stay as they are.
        for same in ["<p><strong>User story:</strong> ADO 5978</p>", "<p><strong>Note</strong><br>Body</p>", "<p><strong>Margot: pending TOLs (#263)</strong> is ready</p>"] {
            assert_eq!(post_title(same), same);
        }
    }
}
