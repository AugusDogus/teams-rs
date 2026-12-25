//! A Loop page's text as its merge tree holds it: a sequence of text runs
//! and markers. A paragraph's text comes first, then the marker that ends
//! it, which carries the paragraph's properties (its style, its list). Ops
//! insert a segment at a position, remove a range, or annotate a range;
//! positions count UTF-16 units, as the web client's strings do (an emoji
//! is two), a marker counting as one.

use std::collections::BTreeMap;

use anyhow::{Context, Result};

#[derive(Debug, Clone)]
pub enum Segment {
    Text { text: String, props: BTreeMap<String, serde_json::Value> },
    Marker { props: BTreeMap<String, serde_json::Value> },
}

impl Segment {
    fn len(&self) -> usize {
        match self {
            Segment::Text { text, .. } => text.encode_utf16().count(),
            Segment::Marker { .. } => 1,
        }
    }

    fn props_mut(&mut self) -> &mut BTreeMap<String, serde_json::Value> {
        match self {
            Segment::Text { props, .. } | Segment::Marker { props } => props,
        }
    }

    fn from_json(v: &serde_json::Value) -> Option<Segment> {
        let props = v
            .get("props")
            .and_then(|p| p.as_object())
            .map(|o| o.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
            .unwrap_or_default();
        if let Some(s) = v.as_str() {
            return Some(Segment::Text { text: s.to_string(), props: BTreeMap::new() });
        }
        if let Some(t) = v.get("text").and_then(|t| t.as_str()) {
            return Some(Segment::Text { text: t.to_string(), props });
        }
        if v.get("marker").is_some() {
            return Some(Segment::Marker { props });
        }
        None
    }
}

/// A paragraph's place in the tree (see [`Doc::spans`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub doc_start: usize,
    pub text_len: usize,
    /// Whether a marker ends it (the last text may have none).
    pub marker: bool,
    pub props: BTreeMap<String, serde_json::Value>,
}

impl Span {
    pub fn style(&self) -> Style {
        match self.props.get("style!reference").and_then(|s| s.as_str()) {
            Some("Heading 1") => Style::Heading(1),
            Some("Heading 2") => Style::Heading(2),
            Some("Heading 3") => Style::Heading(3),
            Some("Heading 4") => Style::Heading(4),
            _ => Style::Body,
        }
    }

    pub fn list_level(&self) -> Option<u32> {
        self.props.get("list!reference").and_then(|l| l.as_str()).and_then(|l| l.split(';').next()).and_then(|n| n.parse().ok())
    }
}

/// How a paragraph is set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Style {
    Body,
    Heading(u8),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paragraph {
    pub text: String,
    pub style: Style,
    /// A list item's nesting level (0 the outermost).
    pub list_level: Option<u32>,
}

/// The page's text.
#[derive(Debug, Clone, Default)]
pub struct Doc {
    segments: Vec<Segment>,
}

impl Doc {
    /// From a snapshot's text chunk (`segmentTexts`).
    pub fn from_chunk(chunk: &serde_json::Value) -> Result<Doc> {
        let segs = chunk.get("segmentTexts").and_then(|s| s.as_array()).context("chunk without segmentTexts")?;
        Ok(Doc { segments: segs.iter().filter_map(Segment::from_json).collect() })
    }

    /// Apply a merge-tree op: insert (0), remove (1), annotate (2), or a
    /// group of them (3).
    pub fn apply(&mut self, op: &serde_json::Value) {
        match op.get("type").and_then(|t| t.as_i64()) {
            Some(0) => {
                if let (Some(pos), Some(seg)) = (op.get("pos1").and_then(|p| p.as_u64()), op.get("seg").and_then(Segment::from_json)) {
                    self.insert(pos as usize, seg);
                }
            }
            Some(1) => {
                if let (Some(a), Some(b)) = (op.get("pos1").and_then(|p| p.as_u64()), op.get("pos2").and_then(|p| p.as_u64())) {
                    self.remove(a as usize, b as usize);
                }
            }
            Some(2) => {
                if let (Some(a), Some(b), Some(props)) =
                    (op.get("pos1").and_then(|p| p.as_u64()), op.get("pos2").and_then(|p| p.as_u64()), op.get("props").and_then(|p| p.as_object()))
                {
                    self.annotate(a as usize, b as usize, props);
                }
            }
            Some(3) => {
                if let Some(ops) = op.get("ops").and_then(|o| o.as_array()) {
                    for o in ops {
                        self.apply(o);
                    }
                }
            }
            _ => {}
        }
    }

    /// Split the text segment covering `pos` so a segment boundary falls
    /// there; returns the index of the segment starting at `pos`.
    fn split_at(&mut self, pos: usize) -> usize {
        let mut at = 0;
        for i in 0..self.segments.len() {
            let len = self.segments[i].len();
            if at == pos {
                return i;
            }
            if pos < at + len {
                if let Segment::Text { text, props } = &self.segments[i] {
                    let mut units = 0;
                    let head = text.chars().take_while(|c| {
                        units += c.len_utf16();
                        units <= pos - at
                    });
                    let (head, tail) = text.split_at(head.map(char::len_utf8).sum());
                    let (head, tail, props) = (head.to_owned(), tail.to_owned(), props.clone());
                    self.segments[i] = Segment::Text { text: head, props: props.clone() };
                    self.segments.insert(i + 1, Segment::Text { text: tail, props });
                }
                return i + 1;
            }
            at += len;
        }
        self.segments.len()
    }

    fn insert(&mut self, pos: usize, seg: Segment) {
        let i = self.split_at(pos);
        self.segments.insert(i, seg);
    }

    fn remove(&mut self, a: usize, b: usize) {
        if b <= a {
            return;
        }
        let i = self.split_at(a);
        let j = self.split_at(b);
        self.segments.drain(i..j.min(self.segments.len()));
    }

    fn annotate(&mut self, a: usize, b: usize, props: &serde_json::Map<String, serde_json::Value>) {
        if b <= a {
            return;
        }
        let i = self.split_at(a);
        let j = self.split_at(b).min(self.segments.len());
        for seg in &mut self.segments[i..j] {
            let p = seg.props_mut();
            for (k, v) in props {
                if v.is_null() {
                    p.remove(k);
                } else {
                    p.insert(k.clone(), v.clone());
                }
            }
        }
    }

    /// The text with each marker as a line break: a position in it, in
    /// UTF-16 units, is the merge tree's position.
    pub fn plain_text(&self) -> String {
        let mut out = String::new();
        for seg in &self.segments {
            match seg {
                Segment::Text { text, .. } => out.push_str(text),
                Segment::Marker { .. } => out.push('\n'),
            }
        }
        out
    }

    /// How long it is, as positions count.
    pub fn length(&self) -> usize {
        self.segments.iter().map(Segment::len).sum()
    }

    /// The properties of the marker ending the paragraph `pos` is in (the
    /// first marker at or after it): what a paragraph split there carries
    /// over, its list and style.
    pub fn paragraph_props_at(&self, pos: usize) -> BTreeMap<String, serde_json::Value> {
        let mut at = 0;
        for seg in &self.segments {
            let len = seg.len();
            if let Segment::Marker { props } = seg {
                if at + len > pos {
                    return props.clone();
                }
            }
            at += len;
        }
        BTreeMap::new()
    }

    /// Every paragraph as it sits in the tree: where its text starts, how
    /// long it is (its marker follows), and the marker's properties. Text
    /// after the last marker is a paragraph with no marker.
    pub fn spans(&self) -> Vec<Span> {
        let mut out = Vec::new();
        let mut at = 0;
        let mut start = 0;
        for seg in &self.segments {
            match seg {
                Segment::Text { text, .. } => at += text.encode_utf16().count(),
                Segment::Marker { props } => {
                    out.push(Span { doc_start: start, text_len: at - start, marker: true, props: props.clone() });
                    at += 1;
                    start = at;
                }
            }
        }
        if at > start {
            out.push(Span { doc_start: start, text_len: at - start, marker: false, props: BTreeMap::new() });
        }
        out
    }

    /// The paragraphs, in order. A placeholder paragraph (no text, a
    /// prompt to add something) is left out.
    pub fn paragraphs(&self) -> Vec<Paragraph> {
        let mut out = Vec::new();
        let mut text = String::new();
        for seg in &self.segments {
            match seg {
                Segment::Text { text: t, .. } => text.push_str(t),
                Segment::Marker { props } => {
                    let node = props.get("nodeType").and_then(|n| n.as_str()).unwrap_or("");
                    if node != "Paragraph" {
                        continue;
                    }
                    let style = match props.get("style!reference").and_then(|s| s.as_str()) {
                        Some("Heading 1") => Style::Heading(1),
                        Some("Heading 2") => Style::Heading(2),
                        Some("Heading 3") => Style::Heading(3),
                        _ => Style::Body,
                    };
                    let list_level = props
                        .get("list!reference")
                        .and_then(|l| l.as_str())
                        .and_then(|l| l.split(';').next())
                        .and_then(|n| n.parse().ok());
                    let placeholder = text.trim().is_empty() && props.contains_key("placeholder!attributeText");
                    if !placeholder {
                        out.push(Paragraph { text: std::mem::take(&mut text), style, list_level });
                    } else {
                        text.clear();
                    }
                }
            }
        }
        if !text.trim().is_empty() {
            out.push(Paragraph { text, style: Style::Body, list_level: None });
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc() -> Doc {
        Doc::from_chunk(&serde_json::json!({"segmentTexts": [
            "Agenda",
            {"marker": {"refType": 1}, "props": {"nodeType": "Paragraph", "style!reference": "Heading 1"}},
            "APEX",
            {"marker": {"refType": 1}, "props": {"nodeType": "Paragraph", "list!reference": "0;list!a;0"}},
            {"text": "Needs firewall", "props": {"attribution": {"name": "Julian"}}},
            {"marker": {"refType": 1}, "props": {"nodeType": "Paragraph", "list!reference": "1;list!a;0"}},
            {"marker": {"refType": 1}, "props": {"nodeType": "Paragraph", "placeholder!attributeText": "placeholder!addItem"}}
        ]}))
        .unwrap()
    }

    #[test]
    fn a_chunk_reads_as_paragraphs_with_styles_and_lists() {
        let p = doc().paragraphs();
        assert_eq!(p.len(), 3);
        assert_eq!(p[0], Paragraph { text: "Agenda".into(), style: Style::Heading(1), list_level: None });
        assert_eq!(p[1], Paragraph { text: "APEX".into(), style: Style::Body, list_level: Some(0) });
        assert_eq!(p[2].text, "Needs firewall");
        assert_eq!(p[2].list_level, Some(1));
    }

    #[test]
    fn ops_insert_remove_and_annotate_by_position() {
        let mut d = doc();
        // "Agenda" is 0..6, its marker at 6, "APEX" 7..11.
        d.apply(&serde_json::json!({"type": 0, "pos1": 11, "seg": {"text": " 2", "props": {}}}));
        assert_eq!(d.paragraphs()[1].text, "APEX 2");
        d.apply(&serde_json::json!({"type": 1, "pos1": 7, "pos2": 9}));
        assert_eq!(d.paragraphs()[1].text, "EX 2");
        d.apply(&serde_json::json!({"type": 2, "pos1": 6, "pos2": 7, "props": {"style!reference": "Heading 2"}}));
        assert_eq!(d.paragraphs()[0].style, Style::Heading(2));
        d.apply(&serde_json::json!({"type": 3, "ops": [{"type": 0, "pos1": 0, "seg": "My "}]}));
        assert_eq!(d.paragraphs()[0].text, "My Agenda");
    }

    #[test]
    fn positions_count_utf16_units_as_the_web_client_does() {
        let marker = || serde_json::json!({"marker": {"refType": 1}, "props": {"nodeType": "Paragraph"}});
        let mut d = Doc::from_chunk(&serde_json::json!({"segmentTexts": ["😀 Agenda", marker(), "APEX", marker()]})).unwrap();
        // The web client's "!" at the end of the first line: 2 + 1 + 6.
        d.apply(&serde_json::json!({"type": 0, "pos1": 9, "seg": {"text": "!"}}));
        assert_eq!(d.plain_text(), "😀 Agenda!\nAPEX\n");
        d.apply(&serde_json::json!({"type": 1, "pos1": 11, "pos2": 13}));
        assert_eq!(d.plain_text(), "😀 Agenda!\nEX\n");
    }
}
