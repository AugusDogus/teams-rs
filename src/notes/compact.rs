//! ODSP's compact snapshot format (the driver's "zipIt" representation): a
//! stream of marker codes building a tree of sets and lists whose leaves
//! are strings (some declared once and referenced by id), integers,
//! booleans and byte blobs. A snapshot is the top set's pairs: versions,
//! the latest sequence number, the `snapshot` tree and the `blobs`.

use anyhow::{bail, Context, Result};

#[derive(Debug, Clone)]
enum Item {
    Node(Vec<Item>),
    Str(String),
    Int(i64),
    Bool,
    Bytes(Vec<u8>),
}

/// A tree node of the snapshot: its name, its children, and the blob it
/// points at (by id) when it is a leaf.
#[derive(Debug, Clone, Default)]
pub struct TreeNode {
    pub name: String,
    pub children: Vec<TreeNode>,
    pub blob: Option<String>,
}

impl TreeNode {
    pub fn child(&self, name: &str) -> Option<&TreeNode> {
        self.children.iter().find(|c| c.name == name)
    }
}

/// A decoded snapshot: its trees and blobs.
pub struct Snapshot {
    pub sequence: i64,
    pub trees: Vec<TreeNode>,
    blobs: Vec<(String, Vec<u8>)>,
}

impl Snapshot {
    pub fn tree(&self, name: &str) -> Option<&TreeNode> {
        self.trees.iter().find(|t| t.name == name)
    }

    pub fn blob(&self, id: &str) -> Option<&[u8]> {
        self.blobs.iter().find(|(i, _)| i == id).map(|(_, b)| b.as_slice())
    }

    pub fn blob_text(&self, id: &str) -> Option<String> {
        self.blob(id).and_then(|b| String::from_utf8(b.to_vec()).ok())
    }
}

/// Bytes each code's length or value field takes.
fn width(code: u8) -> Option<usize> {
    Some(match code {
        1 | 13 | 32 => 0,
        2 | 3 | 14 | 17 | 20 | 33 => 1,
        4 | 5 | 15 | 18 | 34 => 2,
        6 | 7 | 16 | 19 | 21 | 35 => 4,
        8 | 9 | 36 => 8,
        _ => return None,
    })
}

struct Reader<'a> {
    b: &'a [u8],
    pos: usize,
}

impl Reader<'_> {
    fn byte(&mut self) -> Result<u8> {
        let v = *self.b.get(self.pos).context("snapshot ends early")?;
        self.pos += 1;
        Ok(v)
    }
    fn uint(&mut self, n: usize) -> Result<u64> {
        let s = self.b.get(self.pos..self.pos + n).context("snapshot ends early")?;
        self.pos += n;
        Ok(s.iter().rev().fold(0u64, |acc, b| (acc << 8) | u64::from(*b)))
    }
    fn int(&mut self, n: usize) -> Result<i64> {
        let v = self.uint(n)?;
        let bits = (n * 8) as u32;
        Ok(if n < 8 && v & (1 << (bits - 1)) != 0 { (v as i64) - (1i64 << bits) } else { v as i64 })
    }
    fn take(&mut self, n: usize) -> Result<&[u8]> {
        let s = self.b.get(self.pos..self.pos + n).context("snapshot ends early")?;
        self.pos += n;
        Ok(s)
    }
}

fn parse_items(bytes: &[u8]) -> Result<Vec<Item>> {
    let mut r = Reader { b: bytes, pos: 0 };
    let mut root: Vec<Item> = Vec::new();
    let mut stack: Vec<Vec<Item>> = Vec::new();
    let mut dictionary: std::collections::HashMap<u64, String> = Default::default();
    while r.pos < bytes.len() {
        let code = r.byte()?;
        match code {
            49 | 51 => {
                stack.push(std::mem::take(&mut root));
            }
            50 | 52 => {
                let node = std::mem::take(&mut root);
                root = stack.pop().context("unbalanced snapshot")?;
                root.push(Item::Node(node));
            }
            20 | 21 => {
                let w = width(code).unwrap_or(1);
                let id = r.uint(w)?;
                let len = r.uint(w)? as usize;
                let s = String::from_utf8(r.take(len)?.to_vec()).context("snapshot string")?;
                dictionary.insert(id, s);
            }
            17..=19 => {
                let id = r.uint(width(code).unwrap_or(1))?;
                root.push(Item::Str(dictionary.get(&id).cloned().context("unknown const string")?));
            }
            13..=16 => {
                let len = r.uint(width(code).unwrap_or(0))? as usize;
                root.push(Item::Str(String::from_utf8(r.take(len)?.to_vec()).context("snapshot string")?));
            }
            32..=36 => {
                let len = r.uint(width(code).unwrap_or(0))? as usize;
                root.push(Item::Bytes(r.take(len)?.to_vec()));
            }
            1 => root.push(Item::Int(0)),
            3 | 5 | 7 | 9 => root.push(Item::Int(r.uint(width(code).unwrap_or(1))? as i64)),
            2 | 4 | 6 | 8 => root.push(Item::Int(r.int(width(code).unwrap_or(1))?)),
            11 | 12 => root.push(Item::Bool),
            other => bail!("unknown snapshot marker {other} at {}", r.pos - 1),
        }
    }
    if !stack.is_empty() {
        bail!("unbalanced snapshot");
    }
    Ok(root)
}

/// A set's items as key/value pairs.
fn pairs(items: &[Item]) -> Vec<(String, &Item)> {
    items
        .chunks(2)
        .filter_map(|c| match c {
            [Item::Str(k), v] => Some((k.clone(), v)),
            _ => None,
        })
        .collect()
}

fn tree_node(items: &[Item]) -> TreeNode {
    let mut node = TreeNode::default();
    for (k, v) in pairs(items) {
        match (k.as_str(), v) {
            ("name", Item::Str(s)) => node.name = s.clone(),
            ("value", Item::Str(s)) => node.blob = Some(s.clone()),
            ("children", Item::Node(kids)) => {
                node.children = kids
                    .iter()
                    .filter_map(|k| match k {
                        Item::Node(n) => Some(tree_node(n)),
                        _ => None,
                    })
                    .collect();
            }
            _ => {}
        }
    }
    node
}

/// Decode a compact snapshot.
pub fn parse(bytes: &[u8]) -> Result<Snapshot> {
    let items = parse_items(bytes)?;
    let top = match items.first() {
        Some(Item::Node(n)) => n,
        _ => bail!("snapshot without a top set"),
    };
    let mut sequence = 0;
    let mut trees = Vec::new();
    let mut blobs = Vec::new();
    for (k, v) in pairs(top) {
        match (k.as_str(), v) {
            ("lsn", Item::Int(n)) => sequence = *n,
            ("snapshot", Item::Node(s)) => {
                for (sk, sv) in pairs(s) {
                    match (sk.as_str(), sv) {
                        ("sequenceNumber", Item::Int(n)) if sequence == 0 => sequence = *n,
                        ("treeNodes", Item::Node(nodes)) => {
                            trees = nodes
                                .iter()
                                .filter_map(|n| match n {
                                    Item::Node(t) => Some(tree_node(t)),
                                    _ => None,
                                })
                                .collect();
                        }
                        _ => {}
                    }
                }
            }
            ("blobs", Item::Node(list)) => {
                for b in list {
                    if let Item::Node(b) = b {
                        let mut id = None;
                        let mut data = None;
                        for (bk, bv) in pairs(b) {
                            match (bk.as_str(), bv) {
                                ("id", Item::Str(s)) => id = Some(s.clone()),
                                ("data", Item::Bytes(d)) => data = Some(d.clone()),
                                ("data", Item::Str(s)) => data = Some(s.clone().into_bytes()),
                                _ => {}
                            }
                        }
                        if let (Some(id), Some(data)) = (id, data) {
                            blobs.push((id, data));
                        }
                    }
                }
            }
            _ => {}
        }
    }
    Ok(Snapshot { sequence, trees, blobs })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tiny snapshot in the format: the top set with a declared string,
    /// a version, a sequence number, one tree node with a blob, and the blob.
    fn sample() -> Vec<u8> {
        let mut b = vec![51u8]; // set start
        b.extend([20, 1, 3]); b.extend(b"lsn"); // declare "lsn" as const 1
        b.extend([17, 1, 3, 7]); // "lsn", uint8 7
        b.extend([14, 8]); b.extend(b"snapshot"); // "snapshot"
        b.extend([51]);
        b.extend([14, 9]); b.extend(b"treeNodes");
        b.extend([49]); // list
        b.extend([51]); b.extend([14, 4]); b.extend(b"name"); b.extend([14, 4]); b.extend(b".app");
        b.extend([14, 5]); b.extend(b"value"); b.extend([14, 2]); b.extend(b"b1"); b.extend([52]);
        b.extend([50]);
        b.extend([52]);
        b.extend([14, 5]); b.extend(b"blobs");
        b.extend([49]); b.extend([51]); b.extend([14, 2]); b.extend(b"id"); b.extend([14, 2]); b.extend(b"b1");
        b.extend([14, 4]); b.extend(b"data"); b.extend([33, 5]); b.extend(b"hello"); b.extend([52]); b.extend([50]);
        b.push(52);
        b
    }

    #[test]
    fn a_compact_snapshot_decodes_to_trees_and_blobs() {
        let s = parse(&sample()).expect("parses");
        assert_eq!(s.sequence, 7);
        let app = s.tree(".app").expect("the tree");
        assert_eq!(app.blob.as_deref(), Some("b1"));
        assert_eq!(s.blob_text("b1").as_deref(), Some("hello"));
    }
}
