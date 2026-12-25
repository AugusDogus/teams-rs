//! Message HTML: Teams' markup made ready for the renderer (emoji as
//! Fluent pictures, mentions as links, pictures lifted out), and ours made
//! into the markup the official clients send.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt::Write;
use std::ops::Range;

use crate::types::MsgImage;
use crate::util::html_to_text;

/// Render reaction badges (Fluent emoji image + count) as a small row.
/// Clicking a badge toggles your own reaction of that kind; yours is tinted.
/// The emoji Teams knows. Filled from the catalogue once it is loaded;
/// process-wide, as message HTML is made in many places.
static EMOJI: std::sync::RwLock<EmojiTable> = std::sync::RwLock::new(EmojiTable {
    glyphs: Vec::new(),
    shared: BTreeMap::new(),
    by_first: Vec::new(),
    by_first_idx: Vec::new(),
    variants: Vec::new(),
    variant_ranges: Vec::new(),
});

struct EmojiTable {
    /// `(unicode, key, title)`, longest Unicode first so a sequence (a
    /// flag, a skin tone) matches before its first character.
    glyphs: Vec<(String, String, String)>,
    /// Each glyph's emoticons (see [`glyph_sharers`]).
    shared: BTreeMap<String, Vec<String>>,
    /// Distinct leading characters `>= U+2000`, sorted by `char`, mapping to
    /// slices of `by_first_idx` (preserving `glyphs`'s longest-first order).
    by_first: Vec<(char, Range<usize>)>,
    by_first_idx: Vec<usize>,
    /// Pre-resolved glyph indices for shared emoji
    /// (`variant_ranges[i]` indexes into `variants`), so [`emoticon_at`] avoids
    /// allocating `bare_glyph` and scanning `glyphs` on every match.
    variants: Vec<usize>,
    variant_ranges: Vec<Range<usize>>,
}

/// The emoticons of each glyph (by [`bare_glyph`]), as keys in the order
/// of `catalog` (key and glyph). The catalog gives one glyph to several
/// (👍 is the `yes` hand and the `like` face giving a thumbs up): the
/// glyph alone is the first of them, and a mark after it says another
/// ([`marked_glyph`]).
pub fn glyph_sharers<'a>(catalog: impl IntoIterator<Item = (&'a str, &'a str)>) -> BTreeMap<String, Vec<String>> {
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (key, glyph) in catalog {
        let keys = out.entry(bare_glyph(glyph)).or_default();
        if !keys.iter().any(|k| k == key) {
            keys.push(key.to_string());
        }
    }
    out
}

/// The characters that, after a glyph in a composer's text, say which of
/// the glyph's emoticons it is, each glyph for itself as the web client's
/// box keeps it in each picture: the supplement's variation selectors,
/// which are drawn as nothing, belong to the character before them, and
/// mean nothing after an emoji. They never leave the composer: the send
/// makes the emoticon's markup of glyph and mark together.
const EMOTICON_MARKS: std::ops::Range<u32> = 0xE0100..0xE01F0;

pub fn is_emoticon_mark(c: char) -> bool {
    EMOTICON_MARKS.contains(&u32::from(c))
}

/// Which of its glyph's emoticons the text after a glyph says it is (0,
/// the first, where it says nothing), and the bytes that say so.
pub fn emoticon_mark_at(after: &str) -> (usize, usize) {
    match after.chars().next().filter(|c| is_emoticon_mark(*c)) {
        Some(c) => (usize::try_from(u32::from(c) - EMOTICON_MARKS.start).map_or(0, |n| n + 1), c.len_utf8()),
        None => (0, 0),
    }
}

/// `glyph` as the `nth` of its emoticons: alone for the first (and where
/// there are more than there are marks).
pub fn marked_glyph(glyph: &str, nth: usize) -> String {
    let mark = nth.checked_sub(1).and_then(|n| u32::try_from(n).ok()).and_then(|n| char::from_u32(EMOTICON_MARKS.start + n)).filter(|c| is_emoticon_mark(*c));
    match mark {
        Some(mark) => format!("{glyph}{mark}"),
        None => glyph.to_string(),
    }
}

/// What a catalog emoticon is in a composer's text: its glyph, marked
/// where the glyph alone is another emoticon.
pub fn emoticon_text(key: &str) -> Option<String> {
    let table = EMOJI.read().unwrap_or_else(|e| e.into_inner());
    let (glyph, _, _) = table.glyphs.iter().find(|(_, k, _)| k == key)?;
    let nth = table.shared.get(&bare_glyph(glyph)).and_then(|keys| keys.iter().position(|k| k == key)).unwrap_or(0);
    Some(marked_glyph(glyph, nth))
}

/// The emoticon a glyph means where several share it, by key: the official
/// client's own table of glyphs to emoticons (its module 193318, read from
/// the 2026-10 captures), for the glyphs the catalog gives to more than
/// one. 👍 is `yes`, the plain hand, where the catalog lists `like` first,
/// a face giving a thumbs up; likewise 🤦, 😃, 🙌 and 👏. A shared glyph
/// the table does not name means the catalog's first.
const GLYPH_MEANS: [&str; 13] = [
    "smile",
    "sad",
    "yes",
    "grinningfacewithsmilingeyes",
    "smileeyes",
    "sweatgrinning",
    "1f926_personfacepalming",
    "expressionless",
    "highfive",
    "cool",
    "happyface",
    "handsinair",
    "clappinghands",
];

/// `emoticons` (the catalog's, in its order) with the one a shared glyph
/// means ahead of the others of that glyph: whoever resolves a glyph takes
/// the first.
pub fn glyph_meaning_first<T>(emoticons: &mut [T], key: impl Fn(&T) -> &str) {
    emoticons.sort_by_key(|e| !GLYPH_MEANS.contains(&key(e)));
}

/// The catalog's emoji as `(unicode, key, title)`, in the catalog's order.
pub fn set_emoji_table(mut table: Vec<(String, String, String)>) {
    glyph_meaning_first(&mut table, |(_, key, _)| key);
    let shared = glyph_sharers(table.iter().map(|(unicode, key, _)| (key.as_str(), unicode.as_str())));
    table.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.0.cmp(&b.0)));
    let mut buckets: BTreeMap<char, Vec<usize>> = BTreeMap::new();
    let mut first_by_key: BTreeMap<&str, usize> = BTreeMap::new();
    for (idx, (unicode, key, _)) in table.iter().enumerate() {
        first_by_key.entry(key.as_str()).or_insert(idx);
        if let Some(first) = unicode.chars().next() {
            if (first as u32) >= 0x2000 {
                buckets.entry(first).or_default().push(idx);
            }
        }
    }
    let mut by_first = Vec::with_capacity(buckets.len());
    let mut by_first_idx = Vec::with_capacity(table.len());
    for (ch, idxs) in buckets {
        let start = by_first_idx.len();
        by_first_idx.extend(idxs);
        by_first.push((ch, start..by_first_idx.len()));
    }
    let mut variants = Vec::new();
    let mut variant_ranges = Vec::with_capacity(table.len());
    for (idx, (unicode, key, _)) in table.iter().enumerate() {
        let start = variants.len();
        if let Some(keys) = shared.get(&bare_glyph(unicode)).filter(|keys| keys.len() > 1) {
            // Keep catalog order even though lookup checks longest glyphs first.
            for meant in keys {
                variants.push(if meant == key { idx } else { first_by_key[meant.as_str()] });
            }
        }
        variant_ranges.push(start..variants.len());
    }
    *EMOJI.write().unwrap_or_else(|e| e.into_inner()) = EmojiTable {
        glyphs: table,
        shared,
        by_first,
        by_first_idx,
        variants,
        variant_ranges,
    };
}

/// Every UTF-8 codepoint `>= U+2000` starts with a byte `>= 0xE2`, and no
/// continuation byte (`0x80..=0xBF`) or lower codepoint ever contains one.
/// That makes the returned byte index an exact UTF-8 character boundary.
#[inline]
fn next_potential_emoji(s: &str) -> Option<usize> {
    s.as_bytes().iter().position(|&b| b >= 0xE2)
}

#[inline]
fn has_potential_emoji(s: &str) -> bool {
    next_potential_emoji(s).is_some()
}

/// `html` with `f` applied to each run of text between tags, other than
/// inside `<code>` and `<pre>`; the tags themselves pass through untouched.
fn map_text_nodes(html: &str, f: impl Fn(&str, &mut String)) -> String {
    map_text_nodes_except(html, |_| false, f)
}

/// Transform prose without changing tags, code or structured mentions.
/// The latter have their own name masking, including single-word aliases.
pub fn map_message_prose(html: &str, f: impl Fn(&str, &mut String)) -> String {
    map_text_nodes_except(html, |tag| tag.contains("href=\"mention:") || tag.contains("schema.skype.com/Mention"), f)
}

fn map_text_nodes_except(html: &str, skip: impl Fn(&str) -> bool, f: impl Fn(&str, &mut String)) -> String {
    let mut out = String::with_capacity(html.len() + 64);
    let mut rest = html;
    let mut verbatim: Option<&str> = None;
    while !rest.is_empty() {
        let (text, tag, after) = match rest.find('<') {
            Some(i) => match rest[i..].find('>') {
                Some(j) => (&rest[..i], &rest[i..i + j + 1], &rest[i + j + 1..]),
                None => (rest, "", ""),
            },
            None => (rest, "", ""),
        };
        if verbatim.is_some() {
            out.push_str(text);
        } else {
            f(text, &mut out);
        }
        out.push_str(tag);
        let name = tag.trim_start_matches('<').trim_start_matches('/');
        let name = name.split(|c: char| c == '>' || c.is_whitespace()).next().unwrap_or("");
        match verbatim {
            None if tag.starts_with("<code") || tag.starts_with("<pre") || skip(tag) => verbatim = Some(name),
            Some(open) if tag.starts_with("</") && name == open => verbatim = None,
            _ => {}
        }
        rest = after;
    }
    out
}

/// Index in `table.glyphs` of the emoji at the start of `text`, if any.
fn known_emoji_idx(table: &EmojiTable, text: &str) -> Option<usize> {
    let first = text.chars().next()?;
    // Only what could start an emoji: nothing before the symbol blocks.
    if (first as u32) < 0x2000 {
        return None;
    }
    let pos = table.by_first.binary_search_by_key(&first, |entry| entry.0).ok()?;
    let range = table.by_first[pos].1.clone();
    table.by_first_idx[range]
        .iter()
        .copied()
        .find(|&idx| text.starts_with(table.glyphs[idx].0.as_str()))
}

/// The emoticon at the start of `text`, as the bytes it takes (its glyph
/// and the mark after it, if any), its glyph, key and title: of the
/// emoticons sharing the glyph, the one the mark says, else the first.
fn emoticon_at<'a>(table: &'a EmojiTable, text: &str) -> Option<(usize, &'a str, &'a str, &'a str)> {
    let idx = known_emoji_idx(table, text)?;
    let unicode = &table.glyphs[idx].0;
    let (nth, mark) = emoticon_mark_at(&text[unicode.len()..]);
    let variants = &table.variants[table.variant_ranges[idx].clone()];
    let selected = variants.get(nth).or_else(|| variants.first()).copied().unwrap_or(idx);
    let (_, key, title) = &table.glyphs[selected];
    Some((unicode.len() + mark, unicode, key, title))
}

/// Visit each known emoji in plain `text`, in order, with its byte range in
/// `text`, its Unicode glyph and its emoticon key (matching
/// [`emoji_to_fluent`] on plain text without building HTML).
pub fn scan_text_emoji(text: &str, mut f: impl FnMut(Range<usize>, &str, &str)) {
    if !has_potential_emoji(text) {
        return;
    }
    let table = EMOJI.read().unwrap_or_else(|e| e.into_inner());
    if table.by_first.is_empty() {
        return;
    }
    let mut at = 0;
    while at < text.len() {
        let rest = &text[at..];
        let Some(rel) = next_potential_emoji(rest) else { break };
        at += rel;
        let rest = &text[at..];
        match emoticon_at(&table, rest) {
            Some((len, unicode, key, _)) => {
                f(at..at + len, unicode, key);
                at += len;
            }
            None => {
                at += rest.chars().next().map_or(1, char::len_utf8);
            }
        }
    }
}

fn emoji_to_fluent_if_changed(html: &str) -> Option<String> {
    if !has_potential_emoji(html) {
        return None;
    }
    let table = EMOJI.read().unwrap_or_else(|e| e.into_inner());
    if table.by_first.is_empty() {
        return None;
    }
    let mut out: Option<String> = None;
    let mut copied_until = 0usize;
    let mut at = 0usize;
    let mut verbatim: Option<&str> = None;
    while at < html.len() {
        let rest = &html[at..];
        let (text_end, tag_end) = match rest.find('<') {
            Some(i) => match rest[i..].find('>') {
                Some(j) => (at + i, at + i + j + 1),
                None => (html.len(), html.len()),
            },
            None => (html.len(), html.len()),
        };
        if verbatim.is_none() {
            let text = &html[at..text_end];
            let mut pos = 0;
            while pos < text.len() {
                let tail = &text[pos..];
                let Some(rel) = next_potential_emoji(tail) else { break };
                pos += rel;
                let tail = &text[pos..];
                match emoticon_at(&table, tail) {
                    Some((len, unicode, key, _)) => {
                        let buf = out.get_or_insert_with(|| String::with_capacity(html.len() + 64));
                        buf.push_str(&html[copied_until..at + pos]);
                        push_fluent_emoji_img(buf, key, unicode);
                        pos += len;
                        copied_until = at + pos;
                    }
                    None => {
                        pos += tail.chars().next().map_or(1, char::len_utf8);
                    }
                }
            }
        }
        let tag = &html[text_end..tag_end];
        let name = tag.trim_start_matches('<').trim_start_matches('/');
        let name = name.split(|c: char| c == '>' || c.is_whitespace()).next().unwrap_or("");
        match verbatim {
            None if tag.starts_with("<code") || tag.starts_with("<pre") => verbatim = Some(name),
            Some(open) if tag.starts_with("</") && name == open => verbatim = None,
            _ => {}
        }
        at = tag_end;
    }
    let mut buf = out?;
    buf.push_str(&html[copied_until..]);
    Some(buf)
}

/// Bare Unicode emoji in the text (ours, and other clients' plain text)
/// drawn as the Fluent pictures the markup ones get.
pub fn emoji_to_fluent(html: &str) -> String {
    emoji_to_fluent_if_changed(html).unwrap_or_else(|| html.to_string())
}

/// Outgoing: each `:name:` of a custom emoji in the text as the markup the
/// official client sends (captured 2026-10-16), the picture 20px square
/// from its asyncgw object. A `:name:` that is no custom emoji stays as
/// typed.
pub fn custom_emoji_to_teams_markup(html: &str, custom: &[crate::api::models::Emoticon]) -> String {
    if custom.is_empty() || !html.contains(':') {
        return html.to_string();
    }
    map_text_nodes(html, |text, out| {
        let mut rest = text;
        while let Some(open) = rest.find(':') {
            out.push_str(&rest[..open]);
            let after = &rest[open + 1..];
            let name_len = after.bytes().take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')).count();
            let found = (name_len > 0 && after[name_len..].starts_with(':'))
                .then(|| &after[..name_len])
                .and_then(|name| custom.iter().find(|e| e.shortcuts.iter().any(|s| s == name) || e.id.split(';').next() == Some(name)));
            match found.and_then(|e| e.id.split_once(';').map(|(_, doc)| (e.id.clone(), doc.to_string()))) {
                Some((id, doc)) => {
                    let name = &after[..name_len];
                    out.push_str(&format!(
                        r#"<span contenteditable="false"><img alt="{name}" itemid="{id}" itemtype="http://schema.skype.com/CustomEmoji" src="https://us-prod.asyncgw.teams.microsoft.com/v1/objects/{doc}/views/imgt2_anim" style="width:20px;height:20px;"></span>"#
                    ));
                    rest = &after[name_len + 1..];
                }
                None => {
                    out.push(':');
                    rest = after;
                }
            }
        }
        out.push_str(rest);
    })
}

/// `glyph` without the emoji variation selector, so a glyph with or
/// without it is the same glyph.
pub fn bare_glyph(glyph: &str) -> String {
    glyph.chars().filter(|c| *c != '\u{FE0F}').collect()
}

/// A message's (processed) HTML with each emoticon's picture said by its
/// glyph as a composer has it ([`marked_glyph`]), so that the message
/// taken into a composer keeps each emoji the one it was sent as.
pub fn mark_emoticons(html: &str) -> String {
    if !html.contains("<img") {
        return html.to_string();
    }
    let table = EMOJI.read().unwrap_or_else(|e| e.into_inner());
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(start) = rest.find("<img") {
        let Some(end) = rest[start..].find('>') else { break };
        let tag = &rest[start..start + end + 1];
        out.push_str(&rest[..start]);
        let key = attr_str(tag, "src").and_then(|src| src.split_once("/emoticons/").and_then(|(_, after)| after.split('/').next()));
        let alt = attr_str(tag, "alt").filter(|a| !a.is_empty());
        let nth = key.zip(alt).and_then(|(key, alt)| table.shared.get(&bare_glyph(alt))?.iter().position(|k| k.as_str() == key)).unwrap_or(0);
        match alt {
            Some(alt) if nth > 0 => out.push_str(&tag.replacen(&format!("alt=\"{alt}\""), &format!("alt=\"{}\"", marked_glyph(alt, nth)), 1)),
            _ => out.push_str(tag),
        }
        rest = &rest[start + end + 1..];
    }
    out.push_str(rest);
    out
}

/// Outgoing: each emoji in the text as the markup the official clients send
/// (a Fluent picture carrying its key, title and Unicode in the animated
/// emoticon span, as captured 2026-10-27), so they draw
/// their artwork for ours as they do for their own; a glyph marked as one
/// of the emoticons sharing it goes as that one, and the mark goes with it.
pub fn emoji_to_teams_markup(html: &str) -> String {
    if !has_potential_emoji(html) {
        return html.to_string();
    }
    let table = EMOJI.read().unwrap_or_else(|e| e.into_inner());
    if table.by_first.is_empty() {
        return html.to_string();
    }
    map_text_nodes(html, |text, out| {
        let mut rest = text;
        while !rest.is_empty() {
            let Some(rel) = next_potential_emoji(rest) else {
                out.push_str(rest);
                break;
            };
            out.push_str(&rest[..rel]);
            rest = &rest[rel..];
            match emoticon_at(&table, rest) {
                Some((len, unicode, key, title)) => {
                    // The span is what makes an emoji-only message the official
                    // client's large animated emoji: a bare picture it draws
                    // small, in a bubble (seen 2026-10-27).
                    let title = escape_text(title);
                    let _ = write!(
                        out,
                        r#"<span contenteditable="false" title="{title}" type="({key})" class="animated-emoticon-20-{key}" itemscope><img itemscope itemtype="http://schema.skype.com/Emoji" itemid="{key}" src=""#,
                    );
                    push_emoticon_asset_url(out, key, "20_f");
                    let _ = write!(
                        out,
                        r#"" title="{title}" alt="{unicode}" style="width:20px;height:20px;"></span>"#,
                    );
                    rest = &rest[len..];
                }
                None => {
                    let c = rest.chars().next().unwrap_or(' ');
                    out.push(c);
                    rest = &rest[c.len_utf8()..];
                }
            }
        }
    })
}

/// Prepare Teams message HTML for the native renderer and collect inline image
/// object ids. Emoji images become inline Fluent pictures (their Unicode
/// `alt` when the key is unusable); AMS/asyncgw images are removed from the
/// text (their object id is returned so they can be fetched and rendered as
/// real images).
pub fn process_message_html(html: &str) -> (String, Vec<MsgImage>) {
    // Mentions become links the renderer colours (their href is inert), and
    // the composer's spacing spans are unwrapped: a lone space inside its
    // own span is dropped by the renderer, which glued "Adrian Pierce"
    // into one word.
    let s: Cow<'_, str> = if html.contains("schema.skype.com/Mention") {
        Cow::Owned(mentions_to_links(html))
    } else {
        Cow::Borrowed(html)
    };
    let s: Cow<'_, str> = if s.contains(SPACING_SPAN_OPEN) {
        Cow::Owned(unwrap_spacing_spans(&s))
    } else {
        s
    };
    let mut images = Vec::new();
    let s: Cow<'_, str> = if s.contains("<img") {
        Cow::Owned(process_images(&s, &mut images))
    } else {
        s
    };
    // The composer wraps an inserted picture in empty paragraphs; with the
    // picture drawn on its own, they'd be blank lines in the bubble. Only
    // those right around a picture go: an empty paragraph elsewhere is a
    // blank line the sender typed, and stays one.
    let s: Cow<'_, str> = if s.contains(PICTURE_MARK) {
        Cow::Owned(strip_picture_padding(&s))
    } else {
        s
    };
    // The composer writes ordinary spacing as non-breaking spaces (before an
    // emoji, at a line's end); as glue they'd forbid wrapping there and make
    // ragged lines. Emoji sit in the flow as pictures, so a plain space does.
    // A paragraph that is nothing but one stays as it is: that's a blank
    // line, and so is one right after a line break (`<br>&nbsp;</p>`, how
    // the official client's editor ends a paragraph with a blank line): a
    // plain space there would be trimmed away with the line.
    let s: Cow<'_, str> = match normalize_nbsp(&s) {
        Some(owned) => Cow::Owned(owned),
        None => s,
    };
    // Blank lines at the very end (a post's padding) would only lengthen
    // the bubble.
    let s: Cow<'_, str> = trim_trailing_blank_lines(s);
    let s: Cow<'_, str> = if s.contains("animated-emoticon") {
        Cow::Owned(rewrite_emoticon_spans(&s))
    } else {
        s
    };
    let mut html = match emoji_to_fluent_if_changed(&s) {
        Some(owned) => owned,
        None => s.into_owned(),
    };
    // A message of one to three emoji and nothing else renders large, as
    // Teams does (`big_emoji`), from the 40px art (the 20px stretched to 40
    // is blurred). A picture beside them is something else.
    if images.is_empty() && big_emoji(&html) {
        html = html.replace(r#"width="20" height="20""#, r#"width="40" height="40""#).replace("/default/20_f", "/default/40_f");
    }
    (html, images)
}

fn process_images(html: &str, images: &mut Vec<MsgImage>) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(start) = rest.find("<img") {
        out.push_str(&rest[..start]);
        let Some(end) = rest[start..].find('>') else {
            rest = &rest[start + 4..];
            continue;
        };
        let tag = &rest[start..start + end + 1];
        if tag.contains("schema.skype.com/CustomEmoji") {
            // A custom emoji draws from the art the picker cached, as a
            // 20px picture; before it is cached, its name.
            let key = attr_str(tag, "itemid").unwrap_or_default();
            let name = key.split(';').next().unwrap_or("");
            match crate::store::image_path(&format!("reaction-{key}")) {
                Some(path) if !name.is_empty() => {
                    let _ = write!(out, r#"<span><img src="file://{}" width="20" height="20" alt=":{name}:"></span>"#, path.display());
                }
                _ => {
                    out.push(':');
                    out.push_str(name);
                    out.push(':');
                }
            }
        } else if tag.contains("schema.skype.com/Emoji") {
            let unicode = attr_str(tag, "alt").unwrap_or("🙂");
            // The official client sends a picture inside its animated
            // emoticon span; a bare one (ours before 2026-10-27) it draws as
            // a small inline picture even alone, so it is marked here as
            // one that does not make a message emoji-only.
            let in_span = rest[..start].rfind('<').is_some_and(|i| rest[i..start].starts_with("<span") && rest[i..start].contains("animated-emoticon"));
            match attr_str(tag, "itemid").filter(|k| !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))) {
                Some(key) if in_span => push_fluent_emoji_img(&mut out, key, unicode),
                Some(key) => push_fluent_emoji_img_with_span(&mut out, BARE_PICTURE_SPAN, key, unicode),
                None => out.push_str(unicode),
            }
        } else if let Some(id) = attr_str(tag, "src").and_then(ams_object_id) {
            let dim = |name| attr_str(tag, name).and_then(|v| v.parse::<f32>().ok());
            images.push(MsgImage {
                id,
                w: dim("width"),
                h: dim("height"),
                url: None,
            });
            out.push_str(PICTURE_MARK);
        } else if let Some(src) = attr_str(tag, "src").filter(|s| s.starts_with("https://") || s.starts_with("http://")) {
            // A picture hosted elsewhere (Giphy GIFs come this way).
            let dim = |name| attr_str(tag, name).and_then(|v| v.parse::<f32>().ok());
            let src = src.replace("&amp;", "&");
            images.push(MsgImage { id: src.clone(), w: dim("width"), h: dim("height"), url: Some(src) });
            out.push_str(PICTURE_MARK);
        }
        rest = &rest[start + end + 1..];
    }
    out.push_str(rest);
    out
}

fn trim_trailing_blank_lines(s: Cow<'_, str>) -> Cow<'_, str> {
    let keep = {
        let mut trimmed = s.trim_end();
        while let Some(rest) = trimmed.strip_suffix(BLANK_LINE) {
            trimmed = rest.trim_end();
        }
        trimmed.len()
    };
    match s {
        Cow::Borrowed(b) => Cow::Borrowed(&b[..keep]),
        Cow::Owned(mut o) => {
            o.truncate(keep);
            Cow::Owned(o)
        }
    }
}

/// Replace Teams emoticon spans
/// (`<span type="(key)" class="animated-emoticon-…">🙂</span>`) with `<img>`
/// tags pointing at the Fluent emoji assets on the Teams CDN, so inline emoji
/// render as the real Teams artwork instead of relying on an emoji font. The
/// span's `type` key doubles as the CDN asset id; the Unicode inner text is
/// kept as `alt`, which is also the fallback when the key can't be parsed.
pub fn rewrite_emoticon_spans(html: &str) -> String {
    if !html.contains("animated-emoticon") {
        return html.to_string();
    }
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
        let inner = &after_tag[..close];
        // The span holds the character, or (the official client's own
        // messages) an `<img>` of the emoji whose `alt` is the character;
        // the picture pass has already made that a `<span><img …></span>`,
        // and the first `</span>` found is that inner one.
        let (unicode, close) = if inner.contains('<') {
            let alt = attr_str(inner, "alt").unwrap_or_default();
            let close = after_tag[close + "</span>".len()..].find("</span>").map(|c| c + close + "</span>".len()).unwrap_or(close);
            (alt, close)
        } else {
            (inner, close)
        };
        out.push_str(&rest[..start]);
        let key = attr_str(tag, "type")
            .map(|t| t.trim_matches(['(', ')']))
            .filter(|k| !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-')));
        match key {
            // Inside a span: the HTML renderer treats a bare <img> in a
            // paragraph as a block of its own (breaking the line before
            // and after), but one wrapped in an inline element flows with
            // the text.
            Some(key) => push_fluent_emoji_img(&mut out, key, unicode),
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
pub fn mentions_to_links(html: &str) -> String {
    if !html.contains("schema.skype.com/Mention") {
        return html.to_string();
    }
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
        let id = attr_str(tag, "itemid").unwrap_or_default();
        let _ = write!(out, r#"<a href="mention:{id}">{inner}</a>"#);
        rest = &after[close + "</span>".len()..];
    }
    out.push_str(rest);
    out
}

const SPACING_SPAN_OPEN: &str = r#"<span style="font-size:inherit">"#;

/// Unwrap `<span style="font-size:inherit">…</span>` (the composer's
/// wrapper around plain runs), when it holds no further span.
pub fn unwrap_spacing_spans(html: &str) -> String {
    if !html.contains(SPACING_SPAN_OPEN) {
        return html.to_string();
    }
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(start) = rest.find(SPACING_SPAN_OPEN) {
        let after = &rest[start + SPACING_SPAN_OPEN.len()..];
        let Some(close) = after.find("</span>") else { break };
        let inner = &after[..close];
        if inner.contains("<span") {
            out.push_str(&rest[..start + SPACING_SPAN_OPEN.len()]);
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

/// Replace `&nbsp;` with a plain space in a single pass, keeping `<p>&nbsp;</p>`
/// blank lines intact and turning the `&nbsp;` immediately following `<br>`
/// (with optional ASCII whitespace between) into `\u{a0}`.
fn normalize_nbsp(html: &str) -> Option<String> {
    if !html.contains("&nbsp;") {
        return None;
    }
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(at) = rest.find("&nbsp;") {
        out.push_str(&rest[..at]);
        let after = &rest[at + "&nbsp;".len()..];
        if out.ends_with("<p>") && after.starts_with("</p>") {
            out.push_str("&nbsp;");
        } else {
            let trimmed = out.trim_end_matches([' ', '\t', '\r', '\n']);
            if trimmed.ends_with("<br>") {
                let keep = trimmed.len();
                out.truncate(keep);
                out.push('\u{a0}');
            } else {
                out.push(' ');
            }
        }
        rest = after;
    }
    out.push_str(rest);
    Some(out)
}

/// Where a picture was pulled out of the text, until its padding is dealt with.
pub const PICTURE_MARK: &str = "<!--picture-->";
/// The composer's blank line.
pub const BLANK_LINE: &str = "<p>&nbsp;</p>";

/// Remove the blank paragraphs directly before and after each picture
/// mark; the marks stay, for the transcript to draw each picture where it
/// was (`split_pictures`).
pub fn strip_picture_padding(html: &str) -> String {
    if !html.contains(PICTURE_MARK) {
        return html.to_string();
    }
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
        out.push_str(PICTURE_MARK);
    }
    out.push_str(rest);
    out
}

/// The body cut where its pictures were: one more piece than marks, in
/// order, each a fragment the renderer draws on its own. The paragraph a
/// picture sat in by itself leaves nothing behind (its opening tag would
/// end the piece before, its closing tag begin the piece after); a
/// picture inside a line of text leaves the text's two halves.
pub fn split_pictures(html: &str) -> Vec<String> {
    html.split(PICTURE_MARK)
        .map(|piece| {
            let mut p = piece.trim();
            if let Some(open) = p.rfind("<p") {
                let tail = &p[open..];
                if tail.ends_with('>') && tail.find('>') == Some(tail.len() - 1) {
                    p = p[..open].trim_end();
                }
            }
            if let Some(rest) = p.strip_prefix("</p>") {
                p = rest.trim_start();
            }
            p.to_string()
        })
        .collect()
}

/// A forward as the service holds it: the sender's own message, then what
/// was forwarded in a `<blockquote itemtype="http://schema.skype.com/Forward">`.
/// The three are what is before the quote, what is in it and what is after
/// it; `None` for a body with no such quote. (The quote ends at the body's
/// last `</blockquote>`: what was forwarded can hold quotes of its own.)
pub fn split_forward(html: &str) -> Option<(&str, &str, &str)> {
    let mut from = 0;
    let (open, inner) = loop {
        let open = from + html[from..].find("<blockquote")?;
        let end = open + html[open..].find('>')?;
        if html[open..end].contains("schema.skype.com/Forward") {
            break (open, end + 1);
        }
        from = end + 1;
    };
    let close = html.rfind("</blockquote>").filter(|close| *close >= inner)?;
    Some((html[..open].trim(), html[inner..close].trim(), html[close + "</blockquote>".len()..].trim()))
}

#[cfg(test)]
mod picture_split_tests {
    use super::*;

    #[test]
    fn a_forward_splits_into_the_message_sent_with_it_and_what_was_forwarded() {
        let forward = "<p>Hello world</p>\r\n<blockquote itemtype=\"http://schema.skype.com/Forward\">\r\n<p>the original</p>\r\n</blockquote>";
        assert_eq!(split_forward(forward), Some(("<p>Hello world</p>", "<p>the original</p>", "")));
        // No message sent with it.
        assert_eq!(split_forward("<blockquote itemtype=\"http://schema.skype.com/Forward\"><p>only</p></blockquote>"), Some(("", "<p>only</p>", "")));
        // A quote in what was forwarded stays in it, and one before the
        // forward is the sender's own.
        let nested = "<blockquote><p>mine</p></blockquote><blockquote itemtype=\"http://schema.skype.com/Forward\"><p>a</p><blockquote><p>theirs</p></blockquote></blockquote>";
        assert_eq!(split_forward(nested), Some(("<blockquote><p>mine</p></blockquote>", "<p>a</p><blockquote><p>theirs</p></blockquote>", "")));
        assert_eq!(split_forward("<p>plain</p><blockquote><p>a quote</p></blockquote>"), None);
    }

    #[test]
    fn a_picture_goes_out_at_its_own_size_in_whole_pixels() {
        // The official client's own post of 2026-12-11: width="1912" height="2091".
        let tag = ams_image_tag("0-a", "png", Some((1912.0, 2091.0)));
        assert!(tag.contains(" width=\"1912\" height=\"2091\" "), "{tag}");
        let tag = ams_image_tag("0-a", "png", Some((400.4, 465.6)));
        assert!(tag.contains(" width=\"400\" height=\"466\" "), "{tag}");
    }

    #[test]
    fn a_messages_pictures_lift_out_as_tokens_and_back() {
        let raw = r#"<p>see <img alt="image" src="https://us-api.asm.skype.com/v1/objects/0-a/views/imgo" itemtype="http://schema.skype.com/AMSImage" width="120" height="80" itemid="0-a"> and 😁</p><p><img src="https://x/objects/0-b/views/imgo"></p>"#;
        let (html, images) = process_message_html(raw);
        let (lifted, tags) = lift_pictures(&html, &images);
        assert_eq!(crate::util::message_markdown(&lifted), "see [image 1] and 😁\n[image 2]");
        assert_eq!(tags.len(), 2);
        assert!(tags[0].contains("objects/0-a/") && tags[0].contains("width=\"120\"") && tags[0].contains("AMSImage"), "{}", tags[0]);
        assert!(tags[1].contains("objects/0-b/"));
        // An emoji picture is not a picture of the message's.
        let (html, images) = process_message_html(r#"<p><img itemtype="http://schema.skype.com/Emoji" itemid="grinningface" src="https://statics/emoticons/grinningface/default/20_f.png" alt="😁"></p>"#);
        let (same, none) = lift_pictures(&html, &images);
        assert!(none.is_empty() && same.contains("grinningface"));
    }

    #[test]
    fn a_picture_between_paragraphs_leaves_the_paragraphs_whole() {
        let (html, images) = process_message_html(
            r#"<p>look</p><p><img src="https://x/objects/0-a/views/imgo" itemtype="http://schema.skype.com/AMSImage"></p><p>after</p>"#,
        );
        assert_eq!(images.len(), 1);
        assert_eq!(split_pictures(&html), vec!["<p>look</p>", "<p>after</p>"]);
    }

    #[test]
    fn a_picture_inside_a_line_splits_the_line() {
        let (html, _) = process_message_html(r#"<p>hi <img src="https://x/objects/0-a/views/imgo"> there</p>"#);
        assert_eq!(split_pictures(&html), vec!["<p>hi", "there</p>"]);
    }

    #[test]
    fn pictures_first_and_last_leave_empty_pieces_in_their_place() {
        let (html, _) = process_message_html(
            r#"<p><img src="https://x/objects/0-a/views/imgo"></p><p>mid</p><p><img src="https://x/objects/0-b/views/imgo"></p>"#,
        );
        assert_eq!(split_pictures(&html), vec!["", "<p>mid</p>", ""]);
    }
}

/// Whether processed message `html` is nothing but emoji pictures. The text
/// alone cannot tell: `html_to_text` reads a picture as its character.
pub fn emoji_only(html: &str) -> bool {
    html.contains("/emoticons/") && html_to_text(&without_emoji_pictures(html)).trim().is_empty()
}

/// The most emoji a message of nothing else draws large: the official
/// client's (`m=3` in its `BigEmoticonPreprocessor`, read from its code
/// in the 2026-12-01 capture).
const BIG_EMOJI_MAX: usize = 3;

/// Whether processed message `html` is one the official client draws its
/// emoji large in: one to three emoji and nothing else (no words, no
/// table), with no line break before any of them. Its preprocessor counts
/// emoji as it walks the message, gives up at a fourth, at any other
/// picture or words, and at an emoji that comes after a `<br>`; a break
/// after the last changes nothing. (A picture, a file or a card beside
/// them also makes them small, which is the caller's to know.) It was
/// "any message of emoji alone" here until 2026-12-03, up to twelve of
/// them and with a picture beside them.
pub fn big_emoji(html: &str) -> bool {
    let mut count = 0usize;
    let mut last_start = 0usize;
    let mut from = 0usize;
    while let Some(rel) = html[from..].find(FLUENT_PICTURE_START) {
        count += 1;
        if count > BIG_EMOJI_MAX {
            return false;
        }
        last_start = from + rel;
        from = last_start + FLUENT_PICTURE_START.len();
    }
    if count == 0 || html[..last_start].contains("<br") || html.contains("<table") {
        return false;
    }
    emoji_only(html)
}

/// The emoticon keys, in order, of processed message `html` whose emoji
/// are large (`big_emoji`) and on one line: drawn as a row of their own,
/// with no bubble. Empty for anything else; large emoji over more lines
/// than one keep their layout in the text.
pub fn emoji_run(html: &str) -> Vec<String> {
    if !big_emoji(html) || html.contains("<br") || html.matches("<p").count() > 1 {
        return Vec::new();
    }
    html.match_indices("/emoticons/").filter_map(|(i, pat)| emoticon_key_of(html[i + pat.len()..].split('"').next()?)).collect()
}

/// The key of the emoticon whose picture is at `path` under the CDN's
/// emoticons, tone and all (what [`emoticon_asset_url`] made it from).
fn emoticon_key_of(path: &str) -> Option<String> {
    let (base, file) = path.split_once('/')?;
    let tone = file.strip_suffix(".png").and_then(|name| name.rsplit_once("_s")).and_then(|(_, tone)| tone.parse::<u8>().ok()).filter(|tone| (2..=6).contains(tone));
    Some(tone.map_or_else(|| base.to_owned(), |tone| format!("{base}-tone{}", tone - 1)))
}

/// `html` with its inline Fluent pictures taken out: what text is left.
fn without_emoji_pictures(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(i) = rest.find(FLUENT_PICTURE_START) {
        out.push_str(&rest[..i]);
        match rest[i..].find("</span>") {
            Some(j) => rest = &rest[i + j + "</span>".len()..],
            None => rest = "",
        }
    }
    out.push_str(rest);
    out
}

/// The wrapper of a bare emoji picture's Fluent picture: not
/// [`FLUENT_PICTURE_START`], so [`emoji_only`] reads it as text.
const BARE_PICTURE_SPAN: &str = "<span data-bare=\"\">";

const FLUENT_PICTURE_START: &str = "<span><img src=\"https://statics.teams.cdn.office.net/evergreen-assets/personal-expressions/v2/assets/emoticons/";

fn push_fluent_emoji_img_with_span(out: &mut String, span_open: &str, key: &str, unicode: &str) {
    out.push_str(span_open);
    out.push_str(r#"<img src=""#);
    push_emoticon_asset_url(out, key, "20_f");
    out.push_str(r#"" width="20" height="20" alt=""#);
    out.push_str(unicode);
    out.push_str(r#""></span>"#);
}

fn push_fluent_emoji_img(out: &mut String, key: &str, unicode: &str) {
    push_fluent_emoji_img_with_span(out, "<span>", key, unicode);
}

/// An inline Fluent emoji picture for the HTML renderer, wrapped so it flows
/// with the text around it; `alt` is the Unicode fallback.
pub fn fluent_emoji_img(key: &str, unicode: &str) -> String {
    let mut out = String::with_capacity(140 + key.len() + unicode.len());
    push_fluent_emoji_img(&mut out, key, unicode);
    out
}

/// The addresses of the emoji pictures in processed message `html`, as
/// its `<img>`s name them (the CDN's still art, small or large).
pub fn emoticon_picture_urls(html: &str) -> Vec<&str> {
    const START: &str = "src=\"https://statics.teams.cdn.office.net/evergreen-assets/personal-expressions/v2/assets/emoticons/";
    html.match_indices(START).filter_map(|(at, _)| html[at + "src=\"".len()..].split('"').next()).collect()
}

/// The address of the sprite sheet an emoji's still picture at `still`
/// is one frame of (`20_f.png` is `20_anim_f.png`'s, a tone's suffix
/// kept). `None` for an address that is not such a picture's.
pub fn emoticon_anim_url(still: &str) -> Option<String> {
    let (folder, name) = still.rsplit_once('/')?;
    ["20_f", "40_f"].iter().find_map(|size| {
        let rest = name.strip_prefix(size)?;
        (rest.starts_with('.') || rest.starts_with("_s")).then(|| format!("{folder}/{}_anim_f{rest}", &size[..2]))
    })
}

/// An emoticon key split from its skin tone: `yes-tone1` is `yes` at tone
/// 1 (the lightest of five), as the web client names a toned emoji or
/// reaction.
pub fn split_tone(key: &str) -> (&str, Option<u8>) {
    match key.rsplit_once("-tone") {
        Some((base, tone)) if !base.is_empty() => match tone.parse::<u8>() {
            Ok(n) if (1..=5).contains(&n) => (base, Some(n)),
            _ => (key, None),
        },
        _ => (key, None),
    }
}

fn push_emoticon_asset_url(out: &mut String, key: &str, frame: &str) {
    let (base, tone) = split_tone(key);
    out.push_str("https://statics.teams.cdn.office.net/evergreen-assets/personal-expressions/v2/assets/emoticons/");
    out.push_str(base);
    out.push_str("/default/");
    out.push_str(frame);
    if let Some(n) = tone {
        let _ = write!(out, "_s{}", n + 1);
    }
    out.push_str(".png");
}

/// The CDN's picture of an emoticon: `frame` is `20_f`, `40_f` or
/// `40_anim_f`. A toned key's picture is the base's at that tone, which
/// the CDN files as `_s2` to `_s6` (checked 2026-09-28: `_s1` does not
/// exist, `_s2` is the lightest).
pub fn emoticon_asset_url(key: &str, frame: &str) -> String {
    let mut out = String::with_capacity(110 + key.len() + frame.len());
    push_emoticon_asset_url(&mut out, key, frame);
    out
}

/// `glyph` at skin tone `n` (1 to 5): the Unicode modifier appended.
pub fn toned_glyph(glyph: &str, n: u8) -> String {
    match char::from_u32(0x1F3FA + u32::from(n)) {
        Some(modifier) => format!("{glyph}{modifier}"),
        None => glyph.to_string(),
    }
}

/// A message's pictures lifted out for editing: each picture mark the
/// processed HTML carries (see [`process_message_html`]) replaced by the
/// composer's `[image N]` token (N from 1, in order), and the tag each
/// goes back out as, rebuilt from its record, so an edit keeps the
/// pictures it does not take out.
pub fn lift_pictures(html: &str, images: &[MsgImage]) -> (String, Vec<String>) {
    let mut out = String::with_capacity(html.len());
    let mut tags = Vec::new();
    let mut rest = html;
    while let Some(at) = rest.find(PICTURE_MARK) {
        out.push_str(&rest[..at]);
        rest = &rest[at + PICTURE_MARK.len()..];
        let Some(im) = images.get(tags.len()) else { continue };
        let tag = match &im.url {
            // (A message cached by an earlier version has it escaped.)
            Some(url) => format!("<img src=\"{}\">", url.replace("&amp;", "&").replace('&', "&amp;")),
            None => {
                let size = match (im.w, im.h) {
                    (Some(w), Some(h)) => format!(" width=\"{w}\" height=\"{h}\""),
                    _ => String::new(),
                };
                format!("<img alt=\"image\" src=\"https://us-api.asm.skype.com/v1/objects/{id}/views/imgo\" itemtype=\"http://schema.skype.com/AMSImage\"{size} itemscope=\"png\" itemid=\"{id}\">", id = im.id)
            }
        };
        tags.push(tag);
        // The mark took the spaces around it; the token gets them back,
        // so the words either side stay apart in the box.
        if out.ends_with(|c: char| !c.is_whitespace() && c != '>') {
            out.push(' ');
        }
        out.push_str(&crate::util::image_token(tags.len()));
        if rest.starts_with(|c: char| !c.is_whitespace() && c != '<') {
            out.push(' ');
        }
    }
    out.push_str(rest);
    (out, tags)
}

/// A message's mentions lifted out for editing: each mention link the
/// processed HTML carries (`<a href="mention:N">Name</a>`, see
/// [`mentions_to_links`]) becomes `@Name`, the composer's text for one,
/// and who each name stands for is given back, so an edit keeps the
/// mentions it does not take out. A link `sent` doesn't name stays a name.
pub fn lift_mentions(html: &str, sent: &[crate::util::SentMention]) -> (String, Vec<crate::util::Mention>) {
    const OPEN: &str = "<a href=\"mention:";
    let mut out = String::with_capacity(html.len());
    let mut named: Vec<crate::util::Mention> = Vec::new();
    let mut rest = html;
    while let Some(at) = rest.find(OPEN) {
        let after = &rest[at + OPEN.len()..];
        let Some((itemid, after_id)) = after.split_once("\">") else { break };
        let Some((inner, after_link)) = after_id.split_once("</a>") else { break };
        out.push_str(&rest[..at]);
        let name = html_to_text(inner).trim().to_string();
        if let Some(m) = sent.iter().find(|m| m.itemid == itemid).filter(|_| !name.is_empty() && !inner.contains('<')) {
            out.push('@');
            if !named.iter().any(|n| n.name == name) {
                named.push(crate::util::Mention { name, mri: m.mri.clone(), kind: m.kind.clone() });
            }
        }
        out.push_str(inner);
        rest = after_link;
    }
    out.push_str(rest);
    (out, named)
}

/// The tag a picture goes out as, the official client's AMSImage markup,
/// sized as it sends: the picture's own size in whole pixels
/// (`width="1912" height="2091"` in its posts of 2026-12-11), which each
/// client then fits to its own box. Until that day ours said 250 tall at
/// most, the width scaled to it and not rounded (`width="214.79884"`).
pub fn ams_image_tag(id: &str, ext: &str, dims: Option<(f32, f32)>) -> String {
    let (w, h) = dims.unwrap_or((300., 200.));
    format!(
        "<img alt=\"image\" src=\"https://us-api.asm.skype.com/v1/objects/{id}/views/imgo\" itemtype=\"http://schema.skype.com/AMSImage\" width=\"{w:.0}\" height=\"{h:.0}\" itemscope=\"{ext}\" itemid=\"{id}\">"
    )
}

/// Extract the AMS object id from an image src (`.../objects/<id>/views/...`).
pub fn ams_object_id(src: &str) -> Option<String> {
    let after = src.split("/objects/").nth(1)?;
    let id = after.split('/').next()?;
    (!id.is_empty()).then(|| id.to_string())
}

fn attr_str<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let mut from = 0;
    while from < tag.len() {
        let Some(pos) = tag[from..].find(name) else { break };
        let at = from + pos;
        let after = at + name.len();
        if tag[after..].starts_with("=\"") {
            let start = after + 2;
            let end = tag[start..].find('"')? + start;
            return Some(&tag[start..end]);
        }
        from = at + tag[at..].chars().next().map_or(1, char::len_utf8);
    }
    None
}

/// Extract an HTML attribute value (double-quoted) from a tag string.
pub fn attr(tag: &str, name: &str) -> Option<String> {
    attr_str(tag, name).map(str::to_string)
}

/// Unicode fallback for a reaction key (used if the bundled image is missing).
/// An invisible layer that notes its (its parent's) painted bounds.
/// Escape text embedded into message HTML (a reply quote's author/preview).
pub fn escape_text(s: &str) -> String {
    if !s.as_bytes().iter().any(|&b| matches!(b, b'&' | b'<' | b'>')) {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len() + 16);
    let mut start = 0;
    for (i, b) in s.bytes().enumerate() {
        let rep = match b {
            b'&' => "&amp;",
            b'<' => "&lt;",
            b'>' => "&gt;",
            _ => continue,
        };
        out.push_str(&s[start..i]);
        out.push_str(rep);
        start = i + 1;
    }
    out.push_str(&s[start..]);
    out
}

#[cfg(test)]
mod message_html_tests {
    use super::*;

    #[test]
    fn toned_keys_take_the_cdn_tone_suffix() {
        assert_eq!(split_tone("yes-tone1"), ("yes", Some(1)));
        assert_eq!(split_tone("yes"), ("yes", None));
        assert_eq!(split_tone("yes-tone9"), ("yes-tone9", None));
        assert!(emoticon_asset_url("yes-tone1", "40_f").ends_with("/emoticons/yes/default/40_f_s2.png"));
        assert!(emoticon_asset_url("yes-tone5", "40_anim_f").ends_with("/emoticons/yes/default/40_anim_f_s6.png"));
        assert!(emoticon_asset_url("like", "20_f").ends_with("/emoticons/like/default/20_f.png"));
        assert_eq!(toned_glyph("👍", 1), "👍🏻");
        for key in ["yes", "yes-tone1", "yes-tone5"] {
            let url = emoticon_asset_url(key, "40_f");
            assert_eq!(url.split_once("/emoticons/").and_then(|(_, path)| emoticon_key_of(path)).as_deref(), Some(key));
        }
    }

    #[test]
    fn an_emoticon_span_around_a_picture_keeps_its_text() {
        // The official client's own messages wrap the emoji picture in the
        // emoticon span; the text around it stays and the alt is the emoji.
        let (html, _) = process_message_html(
            r#"<p>resubmit</strong> (Hugo) <span title="Checkmark button" type="(2705_whiteheavycheckmark)" class="animated-emoticon-20-2705_whiteheavycheckmark" itemscope=""><img itemscope="" itemtype="http://schema.skype.com/Emoji" itemid="2705_whiteheavycheckmark" src="https://x/20_f.png" title="Checkmark button" alt="✅" style="width:20px; height:20px"></span> after</p>"#,
        );
        assert_eq!(
            html,
            r#"<p>resubmit</strong> (Hugo) <span><img src="https://statics.teams.cdn.office.net/evergreen-assets/personal-expressions/v2/assets/emoticons/2705_whiteheavycheckmark/default/20_f.png" width="20" height="20" alt="✅"></span> after</p>"#
        );
    }

    #[test]
    fn a_typed_blank_line_survives_the_space_conversion() {
        let (html, images) = process_message_html("<p>one&nbsp;two</p>\n<p>&nbsp;</p>\n<p>three</p>");
        assert!(images.is_empty());
        assert_eq!(html, "<p>one two</p>\n<p>&nbsp;</p>\n<p>three</p>");
    }

    #[test]
    fn an_edit_gets_a_messages_mentions_back_as_at_names() {
        use crate::util::{Mention, SentMention};
        let sent = |itemid: &str, mri: &str, kind: &str| SentMention { itemid: itemid.into(), mri: mri.into(), kind: kind.into() };
        // (The official client sends a name a word a span.)
        let html = "<p><a href=\"mention:0\">Celeste</a> <a href=\"mention:1\">O&#39;Brien</a> and <a href=\"mention:2\">Dev Team</a>, see <a href=\"https://x.io\">x</a> <a href=\"mention:9\">Gone</a></p>";
        let (lifted, named) = lift_mentions(html, &[sent("0", "8:orgid:a", "person"), sent("1", "8:orgid:a", "person"), sent("2", "19:t@thread.tacv2", "team")]);
        assert_eq!(lifted, "<p>@Celeste @O&#39;Brien and @Dev Team, see <a href=\"https://x.io\">x</a> Gone</p>");
        assert_eq!(
            named,
            vec![
                Mention::person("Celeste", "8:orgid:a"),
                Mention::person("O'Brien", "8:orgid:a"),
                Mention { name: "Dev Team".into(), mri: "19:t@thread.tacv2".into(), kind: "team".into() },
            ]
        );
        // What the composer sends for that text is the message again.
        let (body, property) = crate::util::compose_html_mentions(&crate::util::message_markdown(&lifted), &named);
        assert_eq!(body.matches("schema.skype.com/Mention").count(), 3, "{body}");
        let property: serde_json::Value = serde_json::from_str(&property.expect("mentions")).expect("json");
        assert_eq!(property[2], serde_json::json!({"itemid": 2, "mri": "19:t@thread.tacv2", "mentionType": "team", "displayName": "Dev Team"}));
        assert_eq!(lift_mentions("<p>no one</p>", &[]), ("<p>no one</p>".to_string(), Vec::new()));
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
        assert_eq!(html, format!("<p>look:</p>{PICTURE_MARK}<p>after</p>"));
    }

    #[test]
    fn a_shared_glyph_means_what_the_official_client_takes_it_for() {
        // The catalog's order: the face giving a thumbs up before the hand.
        let mut catalog = vec![("like", "👍"), ("whew", "😅"), ("sweatgrinning", "😅"), ("fingerscrossed", "🤞"), ("yes", "👍"), ("crossedfingers", "🤞")];
        glyph_meaning_first(&mut catalog, |(key, _)| *key);
        let first = |glyph: &str| catalog.iter().find(|(_, g)| *g == glyph).map(|(key, _)| *key);
        assert_eq!(first("👍"), Some("yes"));
        assert_eq!(first("😅"), Some("sweatgrinning"));
        // Not in the official table: the catalog's first.
        assert_eq!(first("🤞"), Some("fingerscrossed"));
    }

    #[test]
    fn emoji_come_out_as_fluent_pictures_from_markup_and_from_bare_text() {
        set_emoji_table(vec![
            ("😁".into(), "grinningface".into(), "Grinning face".into()),
            ("🇺🇸".into(), "1f1fa_1f1f8_flagunitedstates".into(), "Flag".into()),
            ("🤞".into(), "fingerscrossed".into(), "Fingers crossed".into()),
            ("🤞".into(), "crossedfingers".into(), "Crossed fingers".into()),
            ("🤦".into(), "facepalm".into(), "Facepalm".into()),
            ("🤦".into(), "1f926_personfacepalming".into(), "Person facepalming".into()),
            ("👍".into(), "like".into(), "Yes".into()),
            ("👍".into(), "yes".into(), "Thumbs up".into()),
        ]);
        let pic = |key: &str, u: &str| fluent_emoji_img(key, u);
        // Another client's markup: the key names the picture.
        let (html, _) = process_message_html(
            r#"<p>hi <img itemscope="" itemtype="http://schema.skype.com/Emoji" itemid="smile" src="https://x/smile.png" title="Smile" alt="🙂" style="width:20px; height:20px"> there</p>"#,
        );
        assert_eq!(html, format!("<p>hi {} there</p>", pic("smile", "🙂").replacen("<span>", BARE_PICTURE_SPAN, 1)));
        // Bare text: the table names it, longest sequence first; a tag's
        // attributes and code are left alone.
        let (html, _) = process_message_html("<p>ok 😁 🇺🇸 <code>😁</code> <a href=\"x\" title=\"😁\">😁</a></p>");
        assert_eq!(
            html,
            format!("<p>ok {} {} <code>😁</code> <a href=\"x\" title=\"😁\">{}</a></p>", pic("grinningface", "😁"), pic("1f1fa_1f1f8_flagunitedstates", "🇺🇸"), pic("grinningface", "😁"))
        );
        // Outgoing: the official clients' form, title and all.
        let custom = vec![crate::api::models::Emoticon { id: "maaaaan;0-eus-d11-abc".into(), shortcuts: vec!["maaaaan".into()], ..Default::default() }];
        let hyphenated = crate::api::models::Emoticon { id: "agent-on-it;0-fx-doc".into(), ..Default::default() };
        let sent = custom_emoji_to_teams_markup("<p>:agent-on-it: :other-emoji:</p>", &[hyphenated]);
        assert!(sent.contains(r#"itemid="agent-on-it;0-fx-doc""#));
        assert!(sent.ends_with(" :other-emoji:</p>"));
        assert_eq!(
            custom_emoji_to_teams_markup("<p>well :maaaaan: ok :nope: 1:2</p>", &custom),
            r#"<p>well <span contenteditable="false"><img alt="maaaaan" itemid="maaaaan;0-eus-d11-abc" itemtype="http://schema.skype.com/CustomEmoji" src="https://us-prod.asyncgw.teams.microsoft.com/v1/objects/0-eus-d11-abc/views/imgt2_anim" style="width:20px;height:20px;"></span> ok :nope: 1:2</p>"#
        );
        let (html, _) = process_message_html(r#"<p><span contenteditable="false"><img alt="maaaaan" itemid="maaaaan;0-eus-d11-zzz" itemtype="http://schema.skype.com/CustomEmoji" src="https://us-prod.asyncgw.teams.microsoft.com/v1/objects/0-eus-d11-zzz/views/imgt2_anim" style="width:20px;height:20px;"></span></p>"#);
        assert_eq!(html, "<p><span contenteditable=\"false\">:maaaaan:</span></p>");
        let out = emoji_to_teams_markup("<p>yes 😁</p>");
        assert_eq!(
            out,
            r#"<p>yes <span contenteditable="false" title="Grinning face" type="(grinningface)" class="animated-emoticon-20-grinningface" itemscope><img itemscope itemtype="http://schema.skype.com/Emoji" itemid="grinningface" src="https://statics.teams.cdn.office.net/evergreen-assets/personal-expressions/v2/assets/emoticons/grinningface/default/20_f.png" title="Grinning face" alt="😁" style="width:20px;height:20px;"></span></p>"#
        );
        // A glyph two emoticons share goes as the catalog's first, unless
        // it is marked as the other, each glyph for itself: one message
        // holds both. The mark stays in the composer, and an edit's
        // pictures come back marked.
        let hand = r#"<span contenteditable="false" title="Crossed fingers" type="(crossedfingers)" class="animated-emoticon-20-crossedfingers" itemscope><img itemscope itemtype="http://schema.skype.com/Emoji" itemid="crossedfingers" src="https://statics.teams.cdn.office.net/evergreen-assets/personal-expressions/v2/assets/emoticons/crossedfingers/default/20_f.png" title="Crossed fingers" alt="🤞" style="width:20px;height:20px;"></span>"#;
        assert!(emoji_to_teams_markup("<p>🤞</p>").contains(r#"itemid="fingerscrossed""#));
        assert_eq!(emoticon_text("fingerscrossed").as_deref(), Some("🤞"));
        let marked = emoticon_text("crossedfingers").expect("in the table");
        assert_eq!(marked, "🤞\u{E0100}");
        assert_eq!(emoji_to_teams_markup(&format!("<p>{marked}</p>")), format!("<p>{hand}</p>"));
        let both = emoji_to_teams_markup(&format!("<p>{marked}🤞 ok</p>"));
        assert!(both.starts_with(&format!("<p>{hand}<span")) && both.contains(r#"itemid="fingerscrossed""#) && both.ends_with(" ok</p>"), "{both}");
        assert!(!both.chars().any(is_emoticon_mark));
        // Where the official table overrides catalog order (facepalm before
        // 1f926_personfacepalming, like before yes), bare glyphs send the
        // official default and the first alternate mark sends the classic one.
        assert_eq!(emoticon_text("1f926_personfacepalming").as_deref(), Some("🤦"));
        assert_eq!(emoticon_text("facepalm").as_deref(), Some("🤦\u{E0100}"));
        assert!(emoji_to_teams_markup("<p>🤦</p>").contains(r#"itemid="1f926_personfacepalming""#));
        assert!(emoji_to_teams_markup("<p>🤦\u{E0100}</p>").contains(r#"itemid="facepalm""#));
        assert_eq!(emoticon_text("yes").as_deref(), Some("👍"));
        assert_eq!(emoticon_text("like").as_deref(), Some("👍\u{E0100}"));
        assert!(emoji_to_teams_markup("<p>👍\u{E0100}</p>").contains(r#"itemid="like""#));
        assert!(emoji_to_teams_markup("<p>👍</p>").contains(r#"itemid="yes""#));
        let (html, _) = process_message_html(&format!("<p>luck {hand} {}</p>", emoji_to_teams_markup("🤞")));
        let lifted = mark_emoticons(&html);
        assert!(lifted.contains(&format!("alt=\"{marked}\"")) && lifted.contains("alt=\"🤞\""), "{lifted}");
        // An emoji-only message is drawn large, from the large art; text
        // beside the emoji is not emoji-only.
        let (html, _) = process_message_html("<p>😁</p>");
        assert!(html.contains("width=\"40\"") && html.contains("/default/40_f.png"), "{html}");
        assert!(emoji_only(&html));
        assert_eq!(emoji_run(&html), ["grinningface"]);
        // Several on a line are each one of the run; text beside them,
        // or a second line, makes it no run.
        let (html, _) = process_message_html("<p>😁 🤞😁</p>");
        assert_eq!(emoji_run(&html), ["grinningface", "fingerscrossed", "grinningface"]);
        assert!(emoji_run(&process_message_html("<p>😁</p><p>😁</p>").0).is_empty());
        assert!(emoji_run(&process_message_html("<p>ok 😁</p>").0).is_empty());
        // Each emoji picture's address, and the sprite sheet it is a frame of.
        let (toned, _) = process_message_html("<p>ok 😁</p>");
        let urls = emoticon_picture_urls(&toned);
        assert_eq!(urls, [emoticon_asset_url("grinningface", "20_f").as_str()]);
        assert_eq!(emoticon_anim_url(urls[0]), Some(emoticon_asset_url("grinningface", "20_anim_f")));
        assert_eq!(emoticon_anim_url(&emoticon_asset_url("yes-tone3", "40_f")), Some(emoticon_asset_url("yes-tone3", "40_anim_f")));
        assert_eq!(emoticon_anim_url(&emoticon_asset_url("yes", "40_anim_f")), None);
        assert_eq!(emoticon_anim_url("https://x/objects/0-a/views/imgo"), None);
        // Large is for one to three emoji and nothing else, as the official
        // client has it: a fourth, a picture beside them, a table, or a
        // line break before one, and they are small in the line.
        let (three, _) = process_message_html("<p>😁😁😁</p>");
        assert!(big_emoji(&three) && three.contains("width=\"40\"") && emoji_run(&three).len() == 3, "{three}");
        let (four, _) = process_message_html("<p>😁😁😁😁</p>");
        assert!(emoji_only(&four) && !big_emoji(&four) && four.contains("width=\"20\"") && !four.contains("/40_f") && emoji_run(&four).is_empty(), "{four}");
        let (broken, _) = process_message_html("<p>😁<br>😁</p>");
        assert!(!big_emoji(&broken) && broken.contains("width=\"20\""), "{broken}");
        let (trailing, _) = process_message_html("<p>😁<br></p>");
        assert!(big_emoji(&trailing) && trailing.contains("width=\"40\""), "{trailing}");
        // (Two lines of them are large, each on its line, and no run.)
        let (lines, _) = process_message_html("<p>😁</p><p>😁</p>");
        assert!(big_emoji(&lines) && lines.contains("width=\"40\"") && emoji_run(&lines).is_empty(), "{lines}");
        let (pictured, images) = process_message_html(r#"<p><img src="https://x/objects/0-a/views/imgo"><br>😁</p>"#);
        assert!(images.len() == 1 && pictured.contains("width=\"20\"") && !pictured.contains("/40_f"), "{pictured}");
        let (html, _) = process_message_html(&format!("<p>{hand}</p>"));
        assert!(emoji_only(&html), "{html}");
        let (html, _) = process_message_html(&format!("<p>luck {hand}</p>"));
        assert!(!emoji_only(&html));
        // A bare picture alone the official client draws small: not
        // emoji-only, and left at its size.
        let (html, _) = process_message_html(r#"<p><img itemscope="" itemtype="http://schema.skype.com/Emoji" itemid="crossedfingers" src="https://x/20_f.png" title="Crossed fingers" alt="🤞" style="width:20px; height:20px"></p>"#);
        assert!(!emoji_only(&html) && html.contains(r#"width="20""#), "{html}");
        // Direct plain-text emoji scanning matches `emoji_to_fluent`, skips
        // non-emoji symbols >= U+2000 (smart quotes, dashes, ellipsis), and
        // preserves longest-sequence and marked-glyph resolution.
        let sample = format!("Don’t wait — ready… 😁 🇺🇸 {marked} 🤞");
        let mut scanned = Vec::new();
        scan_text_emoji(&sample, |range, unicode, key| {
            scanned.push((sample[range].to_string(), unicode.to_string(), key.to_string()));
        });
        assert_eq!(
            scanned,
            vec![
                ("😁".into(), "😁".into(), "grinningface".into()),
                ("🇺🇸".into(), "🇺🇸".into(), "1f1fa_1f1f8_flagunitedstates".into()),
                (marked.clone(), "🤞".into(), "crossedfingers".into()),
                ("🤞".into(), "🤞".into(), "fingerscrossed".into()),
            ]
        );
        // Smart punctuation alone triggers no replacements.
        let prose = "<p>Clara’s note — “ship soon”…</p>";
        assert_eq!(emoji_to_fluent(prose), prose);
        let mut none = Vec::new();
        scan_text_emoji("Clara’s note — “ship soon”…", |r, _, k| none.push((r, k.to_string())));
        assert!(none.is_empty());
    }

    #[test]
    fn nbsp_normalization_preserves_blank_lines_and_breaks_in_one_pass() {
        let (html, _) = process_message_html("<p>one&nbsp;two<br>  &nbsp;after&nbsp;ok</p><p>&nbsp;</p><p><br>&nbsp;</p>");
        assert_eq!(html, "<p>one two<br>\u{a0}after ok</p><p>&nbsp;</p><p><br>\u{a0}</p>");
        let (html, _) = process_message_html("<p>plain</p><br><p>&nbsp;</p><p>end</p>");
        assert_eq!(html, "<p>plain</p><br><p>&nbsp;</p><p>end</p>");
        assert_eq!(escape_text("plain text"), "plain text");
        assert_eq!(escape_text("a & <b> > c"), "a &amp; &lt;b&gt; &gt; c");
        assert_eq!(attr(r#"<img srcx="no" src="yes">"#, "src").as_deref(), Some("yes"));
        assert_eq!(attr(r#"<img alt="hi">"#, "src"), None);
    }

    #[test]
    fn a_toned_emoji_keeps_its_tone() {
        let picture = r#"<img itemtype="http://schema.skype.com/Emoji" itemid="yes-tone2" alt="👍🏼">"#;
        let (html, _) = process_message_html(&format!(r#"<p>ok <span type="(yes-tone2)" class="animated-emoticon-20-yes-tone2">{picture}</span></p>"#));
        assert!(html.contains("/emoticons/yes/default/20_f_s3.png") && html.contains("alt=\"👍🏼\""), "{html}");
        let (html, _) = process_message_html(r#"<p>ok <span type="(yes-tone2)" class="animated-emoticon-20-yes-tone2">👍🏼</span></p>"#);
        assert!(html.contains("/emoticons/yes/default/20_f_s3.png"), "{html}");
    }

    #[test]
    fn a_linked_pictures_address_is_decoded_and_goes_back_as_it_came() {
        let sent = r#"<img src="https://media.example.com/a.gif?x=1&amp;y=2">"#;
        let (html, images) = process_message_html(sent);
        assert_eq!(images[0].url.as_deref(), Some("https://media.example.com/a.gif?x=1&y=2"));
        assert_eq!(lift_pictures(&html, &images).1, [sent]);
    }
}
