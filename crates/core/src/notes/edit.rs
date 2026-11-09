//! An edit made in the page's text, as the ops the web client sends for
//! it (captured 2026-09-22): the characters removed as one remove, the
//! text typed as an insert carrying the writer's attribution, and each
//! line break typed as a new paragraph marker that keeps the list and
//! style of the paragraph it splits. The editor shows the page in a
//! display form ([`display`]): a paragraph a line, a bullet's line led by
//! `• ` at its level and a heading's by `# `s. Those leads map to nothing
//! in the tree; typing one at a line's start makes the paragraph a bullet
//! or heading (an annotation of its marker, as the web client sends it),
//! and deleting one unmakes it.

use serde_json::{json, Value};

use super::mergetree::{Doc, Span, Style};

/// Who is writing, as each inserted segment names them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attribution {
    pub id: String,
    pub name: String,
    pub email: String,
    pub oid: String,
}

impl Attribution {
    fn value(&self) -> Value {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
        // The web client stamps to the minute.
        let minute = now - now % 60_000;
        json!({"id": self.id, "name": self.name, "timestamp": minute, "email": self.email, "oid": self.oid, "dataSource": 0})
    }
}

/// The op for taking the text from `old` to `new`, applied to `doc` as it
/// is made (so positions are the tree's at each step); `None` when they
/// are the same. A single op, or a group of them.
pub fn edit_op(doc: &mut Doc, old: &str, new: &str, who: &Attribution) -> Option<Value> {
    let (o, n): (Vec<char>, Vec<char>) = (old.chars().collect(), new.chars().collect());
    let prefix = o.iter().zip(&n).take_while(|(a, b)| a == b).count();
    let max_suffix = o.len().min(n.len()) - prefix;
    let suffix = o.iter().rev().zip(n.iter().rev()).take(max_suffix).take_while(|(a, b)| a == b).count();
    let removed = o.len() - prefix - suffix;
    let inserted: String = n[prefix..n.len() - suffix].iter().collect();
    if removed == 0 && inserted.is_empty() {
        return None;
    }
    let mut ops = Vec::new();
    let mut push = |doc: &mut Doc, op: Value| {
        doc.apply(&op);
        ops.push(op);
    };
    if removed > 0 {
        push(doc, json!({"pos1": prefix, "pos2": prefix + removed, "type": 1}));
    }
    let mut pos = prefix;
    for (i, line) in inserted.split('\n').enumerate() {
        if i > 0 {
            // A paragraph break: the new marker takes the paragraph's list
            // and style, as the web client's Enter carries them on.
            let inherited = doc.paragraph_props_at(pos);
            let mut props = serde_json::Map::new();
            props.insert("markerId".into(), Value::String(uuid::Uuid::new_v4().to_string()));
            props.insert("attribution".into(), who.value());
            props.insert("nodeType".into(), Value::String("Paragraph".into()));
            for key in ["list!reference", "style!reference"] {
                if let Some(v) = inherited.get(key) {
                    props.insert(key.into(), v.clone());
                }
            }
            push(doc, json!({"pos1": pos, "seg": {"marker": {"refType": 1}, "props": props}, "type": 0}));
            pos += 1;
        }
        if !line.is_empty() {
            push(doc, json!({"pos1": pos, "seg": {"text": line, "props": {"attribution": who.value()}}, "type": 0}));
            pos += line.chars().count();
        }
    }
    Some(if ops.len() == 1 { ops.remove(0) } else { json!({"type": 3, "ops": ops}) })
}

/// A paragraph's line in the display form: where it starts, how long its
/// lead is (the bullet or heading marks, not in the tree), and its span.
#[derive(Debug, Clone)]
pub struct Line {
    pub display_start: usize,
    pub lead: usize,
    pub span: Span,
}

fn lead_for(span: &Span) -> String {
    match (span.style(), span.list_level()) {
        (Style::Heading(n), _) => format!("{} ", "#".repeat(n as usize)),
        (_, Some(level)) => format!("{}• ", "  ".repeat(level as usize)),
        _ => String::new(),
    }
}

/// The display form of the page and its lines, one per paragraph, each
/// ended by a line break where the paragraph has a marker.
pub fn display(doc: &Doc) -> (String, Vec<Line>) {
    let text = doc.plain_text();
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut lines = Vec::new();
    let mut display_at = 0;
    for span in doc.spans() {
        let lead = lead_for(&span);
        let body: String = chars[span.doc_start..span.doc_start + span.text_len].iter().collect();
        let len = lead.chars().count() + span.text_len + usize::from(span.marker);
        lines.push(Line { display_start: display_at, lead: lead.chars().count(), span: span.clone() });
        out.push_str(&lead);
        out.push_str(&body);
        if span.marker {
            out.push('\n');
        }
        display_at += len;
    }
    (out, lines)
}

/// The tree position a display offset stands for: within a line's lead
/// it is the paragraph's start; at the line break it is the marker.
pub fn display_to_doc(lines: &[Line], d: usize) -> usize {
    let mut last_end = 0;
    for line in lines {
        let end = line.display_start + line.lead + line.span.text_len;
        if d <= end {
            return line.span.doc_start + d.saturating_sub(line.display_start + line.lead).min(line.span.text_len);
        }
        last_end = line.span.doc_start + line.span.text_len + usize::from(line.span.marker);
        if d == end + 1 && line.span.marker {
            // The break after this line: the start of the next paragraph.
            return last_end;
        }
    }
    last_end
}

/// The display offset of a tree position, past the lead of its line.
pub fn doc_to_display(lines: &[Line], pos: usize) -> usize {
    for line in lines {
        let end = line.span.doc_start + line.span.text_len;
        if pos <= end {
            return line.display_start + line.lead + (pos - line.span.doc_start);
        }
        // Past the marker: the next line, past its lead.
    }
    lines.last().map(|l| l.display_start + l.lead + l.span.text_len + usize::from(l.span.marker)).unwrap_or(0)
}

/// A lead typed at a line's start: what it makes the paragraph.
fn typed_lead(text: &str) -> Option<(usize, Value)> {
    let hashes = text.chars().take_while(|c| *c == '#').count();
    if (1..=4).contains(&hashes) && text[hashes..].starts_with(' ') {
        return Some((hashes + 1, json!({"style!reference": format!("Heading {hashes}")})));
    }
    for lead in ["- ", "* ", "• "] {
        if text.starts_with(lead) {
            return Some((lead.chars().count(), json!({"list!reference": format!("0;list!list-{}0;0", uuid::Uuid::new_v4())})));
        }
    }
    None
}

/// Where an edit made in the display form is, in characters: how much of
/// the text before it stays in front of it, how much it took out and how
/// much it put in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Change {
    pub prefix: usize,
    pub removed: usize,
    pub inserted: usize,
}

/// The edit taking `shown` to `new`, as near their ends as the texts
/// allow; `caret` (characters into `new`), when known, ends what was put
/// in, and so places an insertion the texts alone can't: a line break
/// typed at a line's end reads the same as one typed at the next line's
/// start, but splits the paragraph before it (keeping its list) rather
/// than the one after. A deletion stays where the texts put it, as the
/// GPUI app places it: the empty line after a bullet taken out by
/// Backspace at its start is that line's marker, not the bullet's.
pub fn change(shown: &str, new: &str, caret: Option<usize>) -> Change {
    let (o, n): (Vec<char>, Vec<char>) = (shown.chars().collect(), new.chars().collect());
    let prefix = o.iter().zip(&n).take_while(|(a, b)| a == b).count();
    let max_suffix = o.len().min(n.len()) - prefix;
    let suffix = o.iter().rev().zip(n.iter().rev()).take(max_suffix).take_while(|(a, b)| a == b).count();
    // Moved back to end at the caret, where what follows it still reads
    // the same; only when something was put in.
    let inserts = n.len() > prefix + suffix;
    let shift = caret.filter(|_| inserts).map_or(0, |c| (n.len() - suffix).saturating_sub(c).min(prefix));
    let (prefix, suffix) = match suffix + shift {
        s if shift > 0 && s <= o.len() && s <= n.len() && o[o.len() - s..] == n[n.len() - s..] => (prefix - shift, s),
        _ => (prefix, suffix),
    };
    Change { prefix, removed: o.len() - prefix - suffix, inserted: n.len() - prefix - suffix }
}

/// The ops for an edit made in the display form, taking it from `shown`
/// (the display of `doc` as it is) to `new`; applied to `doc` as made.
/// `None` when nothing changed.
pub fn display_edit(doc: &mut Doc, shown: &str, new: &str, who: &Attribution) -> Option<Value> {
    display_edit_at(doc, shown, new, None, who)
}

/// [`display_edit`], the edit placed by the editor's caret after it
/// (`caret`, characters into `new`) where the texts alone can't place it
/// ([`change`]).
pub fn display_edit_at(doc: &mut Doc, shown: &str, new: &str, caret: Option<usize>, who: &Attribution) -> Option<Value> {
    let (_, lines) = display(doc);
    let Change { prefix, removed, inserted } = change(shown, new, caret);
    let inserted: String = new.chars().skip(prefix).take(inserted).collect();
    if removed == 0 && inserted.is_empty() {
        return None;
    }
    let line_ix = lines.iter().rposition(|l| l.display_start <= prefix).unwrap_or(0);
    let line = lines.get(line_ix).cloned();
    let doc_p = display_to_doc(&lines, prefix);
    let doc_e = display_to_doc(&lines, prefix + removed);
    let mut ops = Vec::new();
    let mut push = |doc: &mut Doc, op: Value| {
        doc.apply(&op);
        ops.push(op);
    };
    // A lead deleted (nothing of the tree removed, but display characters
    // were): the paragraph loses its bullet or heading.
    if doc_e == doc_p && removed > 0 && inserted.is_empty() {
        if let Some(line) = &line {
            if line.span.marker && line.lead > 0 {
                let marker = line.span.doc_start + line.span.text_len;
                let key = if matches!(line.span.style(), Style::Heading(_)) { "style!reference" } else { "list!reference" };
                push(doc, json!({"pos1": marker, "pos2": marker + 1, "props": {key: null}, "type": 2}));
            }
        }
        return Some(if ops.len() == 1 { ops.remove(0) } else { json!({"type": 3, "ops": ops}) });
    }
    if doc_e > doc_p {
        push(doc, json!({"pos1": doc_p, "pos2": doc_e, "type": 1}));
    }
    // A lead typed at the paragraph's start: the paragraph becomes that,
    // and the lead itself is not text.
    let mut inserted = inserted;
    let mut make = None;
    if let Some(line) = &line {
        if doc_p == line.span.doc_start && line.span.marker {
            if let Some((skip, props)) = typed_lead(&inserted) {
                inserted = inserted.chars().skip(skip).collect();
                make = Some((line.span.doc_start, props));
            }
        }
    }
    let mut pos = doc_p;
    for (i, part) in inserted.split('\n').enumerate() {
        if i > 0 {
            let inherited = doc.paragraph_props_at(pos);
            let mut props = serde_json::Map::new();
            props.insert("markerId".into(), Value::String(uuid::Uuid::new_v4().to_string()));
            props.insert("attribution".into(), who.value());
            props.insert("nodeType".into(), Value::String("Paragraph".into()));
            for key in ["list!reference", "style!reference"] {
                if let Some(v) = inherited.get(key) {
                    props.insert(key.into(), v.clone());
                }
            }
            push(doc, json!({"pos1": pos, "seg": {"marker": {"refType": 1}, "props": props}, "type": 0}));
            pos += 1;
        }
        if !part.is_empty() {
            push(doc, json!({"pos1": pos, "seg": {"text": part, "props": {"attribution": who.value()}}, "type": 0}));
            pos += part.chars().count();
        }
    }
    if let Some((start, props)) = make {
        // The marker now ending the paragraph that starts at `start`.
        let marker = doc.spans().iter().find(|s| s.doc_start == start && s.marker).map(|s| s.doc_start + s.text_len);
        if let Some(marker) = marker {
            let mut props = props;
            if let Some(obj) = props.as_object_mut() {
                if obj.contains_key("list!reference") {
                    obj.insert("@list!reference".into(), who.value());
                }
            }
            push(doc, json!({"pos1": marker, "pos2": marker + 1, "props": props, "type": 2}));
        }
    }
    if ops.is_empty() {
        return None;
    }
    Some(if ops.len() == 1 { ops.remove(0) } else { json!({"type": 3, "ops": ops}) })
}

/// A text op wrapped as the container carries it: to the canvas store,
/// its `text` channel.
pub fn wrap_op(store: &str, op: Value) -> Value {
    json!({"type": "component", "contents": {"address": store, "contents": {"content": {"address": "text", "contents": op}, "type": "op"}}})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn who() -> Attribution {
        Attribution { id: "a@x".into(), name: "A".into(), email: "a@x".into(), oid: "o".into() }
    }

    fn doc() -> Doc {
        Doc::from_chunk(&json!({"segmentTexts": [
            "Agenda",
            {"marker": {"refType": 1}, "props": {"nodeType": "Paragraph", "style!reference": "Heading 1"}},
            "APEX",
            {"marker": {"refType": 1}, "props": {"nodeType": "Paragraph", "list!reference": "0;list!a;0"}}
        ]}))
        .unwrap()
    }

    #[test]
    fn typing_in_a_paragraph_is_one_insert_with_attribution() {
        let mut d = doc();
        let old = d.plain_text();
        let op = edit_op(&mut d, &old, "Agenda\nAPEX 2\n", &who()).unwrap();
        assert_eq!(op["type"], 0);
        assert_eq!(op["pos1"], 11);
        assert_eq!(op["seg"]["text"], " 2");
        assert_eq!(op["seg"]["props"]["attribution"]["name"], "A");
        assert_eq!(d.plain_text(), "Agenda\nAPEX 2\n");
    }

    #[test]
    fn a_line_break_splits_the_paragraph_and_keeps_its_list() {
        let mut d = doc();
        let old = d.plain_text();
        let op = edit_op(&mut d, &old, "Agenda\nAP\nEX\n", &who()).unwrap();
        assert_eq!(op["type"], 0);
        assert_eq!(op["seg"]["marker"]["refType"], 1);
        assert_eq!(op["seg"]["props"]["list!reference"], "0;list!a;0");
        assert_eq!(op["seg"]["props"]["nodeType"], "Paragraph");
        let p = d.paragraphs();
        assert_eq!(p.len(), 3);
        assert_eq!((p[1].text.as_str(), p[1].list_level), ("AP", Some(0)));
        assert_eq!((p[2].text.as_str(), p[2].list_level), ("EX", Some(0)));
    }

    #[test]
    fn a_deletion_across_paragraphs_is_one_remove_then_the_insert() {
        let mut d = doc();
        let old = d.plain_text();
        let op = edit_op(&mut d, &old, "AgEX\n", &who()).unwrap();
        assert_eq!(op["type"], 1);
        assert_eq!((op["pos1"].as_u64(), op["pos2"].as_u64()), (Some(2), Some(9)));
        assert_eq!(d.plain_text(), "AgEX\n");
        let op = edit_op(&mut d, "AgEX\n", "AgenEX\n", &who()).unwrap();
        assert_eq!(op["seg"]["text"], "en");
        assert!(edit_op(&mut d, "AgenEX\n", "AgenEX\n", &who()).is_none());
    }
}

#[cfg(test)]
mod display_tests {
    use super::*;

    fn who() -> Attribution {
        Attribution { id: "a@x".into(), name: "A".into(), email: "a@x".into(), oid: "o".into() }
    }

    fn doc() -> Doc {
        Doc::from_chunk(&json!({"segmentTexts": [
            "Agenda",
            {"marker": {"refType": 1}, "props": {"nodeType": "Paragraph", "style!reference": "Heading 1"}},
            "APEX",
            {"marker": {"refType": 1}, "props": {"nodeType": "Paragraph", "list!reference": "0;list!a;0"}},
            "Deep",
            {"marker": {"refType": 1}, "props": {"nodeType": "Paragraph", "list!reference": "1;list!a;0"}},
            "Plain",
            {"marker": {"refType": 1}, "props": {"nodeType": "Paragraph"}}
        ]}))
        .unwrap()
    }

    #[test]
    fn the_display_leads_bullets_and_headings_and_maps_both_ways() {
        let d = doc();
        let (text, lines) = display(&d);
        assert_eq!(text, "# Agenda\n• APEX\n  • Deep\n\nPlain\n".replace("\n\nPlain", "\nPlain"));
        // "• APEX" starts at display 9; its A is tree position 7.
        assert_eq!(display_to_doc(&lines, 11), 7);
        assert_eq!(display_to_doc(&lines, 9), 7, "inside the lead is the paragraph's start");
        assert_eq!(doc_to_display(&lines, 7), 11);
        assert_eq!(doc_to_display(&lines, 11), 15, "the marker is the line break");
    }

    #[test]
    fn typing_inside_a_bullet_lands_in_the_tree_past_the_lead() {
        let mut d = doc();
        let (shown, _) = display(&d);
        let new = shown.replacen("• APEX", "• APEX 2", 1);
        let op = display_edit(&mut d, &shown, &new, &who()).unwrap();
        assert_eq!((op["type"].as_i64(), op["pos1"].as_u64()), (Some(0), Some(11)));
        assert_eq!(d.paragraphs()[1].text, "APEX 2");
    }

    #[test]
    fn a_lead_typed_at_a_line_start_makes_a_bullet_and_deleting_it_unmakes_it() {
        let mut d = doc();
        let (shown, _) = display(&d);
        let new = shown.replacen("\nPlain", "\n- Plain", 1);
        let op = display_edit(&mut d, &shown, &new, &who()).unwrap();
        assert_eq!(op["type"], 2);
        assert!(op["props"]["list!reference"].as_str().unwrap().starts_with("0;list!list-"));
        assert_eq!(d.paragraphs()[3].list_level, Some(0));
        let (shown, _) = display(&d);
        assert!(shown.ends_with("• Plain\n"), "{shown}");
        let new = shown.replacen("• Plain", "Plain", 1);
        let op = display_edit(&mut d, &shown, &new, &who()).unwrap();
        assert_eq!(op["type"], 2);
        assert!(op["props"]["list!reference"].is_null());
        assert_eq!(d.paragraphs()[3].list_level, None);
    }

    #[test]
    fn a_line_break_at_a_bullets_end_placed_by_the_caret_continues_the_list() {
        let mut d = doc();
        let (shown, _) = display(&d);
        let at = shown.find("• APEX").map(|i| shown[..i].chars().count() + "• APEX".chars().count()).unwrap_or_default();
        let new = shown.replacen("• APEX\n", "• APEX\n\n", 1);
        // By the texts alone it is the next line's start, splitting the
        // paragraph after: a plain line, as `display_edit` has it.
        assert_eq!(change(&shown, &new, None), Change { prefix: at + 1, removed: 0, inserted: 1 });
        assert_eq!(change(&shown, &new, Some(at + 1)), Change { prefix: at, removed: 0, inserted: 1 });
        let op = display_edit_at(&mut d, &shown, &new, Some(at + 1), &who()).unwrap();
        assert_eq!((op["pos1"].as_u64(), op["seg"]["props"]["list!reference"].as_str()), (Some(11), Some("0;list!a;0")));
        let (shown, _) = display(&d);
        assert!(shown.contains("• APEX\n• \n"), "{shown}");
        // A caret that can't end the change leaves it as the texts say.
        assert_eq!(change("abc", "abXc", Some(0)), Change { prefix: 2, removed: 0, inserted: 1 });
    }

    /// The paragraphs as (text, list level, style).
    fn shape(d: &Doc) -> Vec<(String, Option<u32>, Style)> {
        d.paragraphs().into_iter().map(|p| (p.text, p.list_level, p.style)).collect()
    }

    /// `shown` with the character before char index `at` taken out (a
    /// Backspace there), the caret left at `at - 1`.
    fn backspace(shown: &str, at: usize) -> (String, usize) {
        let mut chars: Vec<char> = shown.chars().collect();
        chars.remove(at - 1);
        (chars.into_iter().collect(), at - 1)
    }

    #[test]
    fn backspace_at_an_empty_lines_start_after_a_bullet_or_heading_keeps_it() {
        // A bullet, then an empty plain line, then a plain one.
        let mut d = Doc::from_chunk(&json!({"segmentTexts": [
            "A",
            {"marker": {"refType": 1}, "props": {"nodeType": "Paragraph", "list!reference": "0;list!a;0"}},
            {"marker": {"refType": 1}, "props": {"nodeType": "Paragraph"}},
            "B",
            {"marker": {"refType": 1}, "props": {"nodeType": "Paragraph"}}
        ]}))
        .unwrap();
        let (shown, _) = display(&d);
        assert_eq!(shown, "• A\n\nB\n");
        // Backspace at the empty line's start, the caret then at the
        // bullet's end: the empty line goes, the bullet stays one.
        let (new, caret) = backspace(&shown, 4);
        assert_eq!(change(&shown, &new, Some(caret)), change(&shown, &new, None), "placed as the texts place it");
        display_edit_at(&mut d, &shown, &new, Some(caret), &who()).unwrap();
        assert_eq!(shape(&d), vec![("A".into(), Some(0), Style::Body), ("B".into(), None, Style::Body)]);
        assert_eq!(display(&d).0, "• A\nB\n");

        // The same after a heading.
        let mut d = Doc::from_chunk(&json!({"segmentTexts": [
            "Agenda",
            {"marker": {"refType": 1}, "props": {"nodeType": "Paragraph", "style!reference": "Heading 1"}},
            {"marker": {"refType": 1}, "props": {"nodeType": "Paragraph"}},
            "Next",
            {"marker": {"refType": 1}, "props": {"nodeType": "Paragraph"}}
        ]}))
        .unwrap();
        let (shown, _) = display(&d);
        assert_eq!(shown, "# Agenda\n\nNext\n");
        let (new, caret) = backspace(&shown, "# Agenda\n".chars().count());
        display_edit_at(&mut d, &shown, &new, Some(caret), &who()).unwrap();
        assert_eq!(shape(&d), vec![("Agenda".into(), None, Style::Heading(1)), ("Next".into(), None, Style::Body)]);
    }

    #[test]
    fn return_at_a_bullets_end_then_backspace_twice_leaves_the_bullet_a_bullet() {
        let mut d = doc();
        let (shown, _) = display(&d);
        let end = shown.find("• APEX").map(|i| shown[..i].chars().count() + "• APEX".chars().count()).unwrap_or_default();
        // Return at the bullet's end: a new bullet after it, the caret past
        // its lead.
        let new = shown.replacen("• APEX\n", "• APEX\n\n", 1);
        display_edit_at(&mut d, &shown, &new, Some(end + 1), &who()).unwrap();
        let (shown, _) = display(&d);
        assert!(shown.contains("• APEX\n• \n"), "{shown}");
        // Backspace: the new line's lead goes (its list with it).
        let (new, caret) = backspace(&shown, end + 3);
        display_edit_at(&mut d, &shown, &new, Some(caret), &who()).unwrap();
        let (shown, _) = display(&d);
        assert!(shown.contains("• APEX\n\n"), "{shown}");
        // Backspace again, at the empty line's start: it goes, and APEX
        // is still a bullet.
        let (new, caret) = backspace(&shown, end + 1);
        display_edit_at(&mut d, &shown, &new, Some(caret), &who()).unwrap();
        let (shown, _) = display(&d);
        assert!(shown.contains("# Agenda\n• APEX\n  • Deep\n"), "{shown}");
        assert_eq!(d.paragraphs()[1].text, "APEX");
        assert_eq!(d.paragraphs()[1].list_level, Some(0), "still a bullet");
    }

    #[test]
    fn a_line_break_in_a_bullet_continues_the_list() {
        let mut d = doc();
        let (shown, _) = display(&d);
        let new = shown.replacen("• APEX", "• AP\nEX", 1);
        display_edit(&mut d, &shown, &new, &who()).unwrap();
        let (shown, _) = display(&d);
        assert!(shown.contains("• AP\n• EX\n"), "{shown}");
    }
}
