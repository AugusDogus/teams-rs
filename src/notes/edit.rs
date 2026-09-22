//! An edit made in the page's plain text, as the ops the web client sends
//! for it (captured 2026-09-22): the characters removed as one remove, the
//! text typed as an insert carrying the writer's attribution, and each
//! line break typed as a new paragraph marker that keeps the list and
//! style of the paragraph it splits.

use serde_json::{json, Value};

use super::mergetree::Doc;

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
