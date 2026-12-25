//! Meeting notes: the Loop page a meeting's notes live in, read from its
//! Fluid container on the organizer's OneDrive. Found through the meeting
//! collab service (the notes resource's sharing link), resolved to a drive
//! item through Graph, and read as the web client's driver reads it: the
//! latest snapshot in ODSP's compact form (`compact`), whose text channel
//! is a merge tree of text and paragraph markers (`mergetree`), brought
//! forward by the ops after the snapshot. Read-only here. Captured
//! 2026-09-17 (`notes tab.har`).

pub mod compact;
pub mod edit;
pub mod mergetree;
#[cfg(not(target_arch = "wasm32"))]
pub mod socket;

use anyhow::{Context, Result};

/// The text of a Loop page, as paragraphs.
pub use mergetree::{Doc, Paragraph, Style};

/// Where a Loop page's text lives in its container: the data store holding
/// the canvas and its `text` channel.
pub struct LoopText {
    pub store: String,
    pub doc: Doc,
    /// The last sequence number the snapshot covers; ops after it bring
    /// the text forward.
    pub sequence: i64,
}

/// The calendar uid of one occurrence of a recurring meeting: Outlook's
/// global object id carries the occurrence's date (year, month, day) in
/// its bytes 16 to 19, zero in the series master. A recurring meeting's
/// notes are kept under the occurrence's uid (captured 2026-09-23), the
/// chat carrying the master's.
pub fn occurrence_ical_uid(master: &str, day: chrono::NaiveDate) -> String {
    use chrono::Datelike as _;
    if master.len() < 40 {
        return master.to_string();
    }
    format!("{}{:04X}{:02X}{:02X}{}", &master[..32], day.year(), day.month(), day.day(), &master[40..])
}

/// The page's text from a compact snapshot: the canvas store (its package
/// names `LoopCanvasComponentSingleton`), its `text` channel's content
/// chunk and catch-up ops.
pub fn text_from_snapshot(bytes: &[u8]) -> Result<LoopText> {
    let snapshot = compact::parse(bytes).context("parsing the snapshot")?;
    let app = snapshot.tree(".app").context("snapshot without .app")?;
    let channels = app.child(".channels").context(".app without channels")?;
    let (store_name, store) = channels
        .children
        .iter()
        .find(|s| {
            s.child(".component")
                .and_then(|c| c.blob.as_deref())
                .and_then(|b| snapshot.blob_text(b))
                .is_some_and(|t| t.contains("LoopCanvasComponentSingleton"))
        })
        .map(|s| (s.name.clone(), s))
        .context("no canvas store in the snapshot")?;
    let text = store.child(".channels").and_then(|c| c.child("text")).context("canvas without a text channel")?;
    let content = text.child("content").context("text channel without content")?;
    let header = content
        .child("header")
        .and_then(|h| h.blob.as_deref())
        .and_then(|b| snapshot.blob_text(b))
        .context("text content without a header blob")?;
    let chunk: serde_json::Value = serde_json::from_str(&header).context("text chunk JSON")?;
    let mut doc = Doc::from_chunk(&chunk)?;
    if let Some(ops) = content.child("catchupOps").and_then(|h| h.blob.as_deref()).and_then(|b| snapshot.blob_text(b)) {
        let ops: Vec<serde_json::Value> = serde_json::from_str(&ops).context("catch-up ops JSON")?;
        for op in &ops {
            if let Some(contents) = op.get("contents") {
                doc.apply(contents);
            }
        }
    }
    Ok(LoopText { store: store_name, doc, sequence: snapshot.sequence })
}

/// Apply a sequenced container message to the page's text when it is
/// addressed to its canvas store's text channel; the message's `contents`
/// may be JSON text or an object.
pub fn apply_message(text: &mut LoopText, message: &serde_json::Value) {
    let sequence = message.get("sequenceNumber").and_then(|s| s.as_i64());
    if sequence.is_some_and(|at| at <= text.sequence) {
        return;
    }
    let contents = match message.get("contents") {
        Some(serde_json::Value::String(s)) => match serde_json::from_str::<serde_json::Value>(s) {
            Ok(v) => v,
            Err(_) => return,
        },
        Some(v) => v.clone(),
        None => return,
    };
    if contents.get("type").and_then(|t| t.as_str()) != Some("component") {
        return;
    }
    let Some(store) = contents.get("contents") else { return };
    if store.get("address").and_then(|a| a.as_str()) != Some(text.store.as_str()) {
        return;
    }
    let Some(inner) = store.pointer("/contents/content") else { return };
    if inner.get("address").and_then(|a| a.as_str()) != Some("text") {
        return;
    }
    if let Some(op) = inner.get("contents") {
        text.doc.apply(op);
    }
    if let Some(seq) = sequence {
        text.sequence = text.sequence.max(seq);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn occurrence_uid_stamps_the_day_into_the_master() {
        let master = "040000008200E00074C5B7101A82E0080000000090724A05B203DD01000000000000000010000000FCA544CCF85BF34897D0017CE959197D";
        let day = chrono::NaiveDate::from_ymd_opt(2026, 9, 23).unwrap();
        assert_eq!(
            super::occurrence_ical_uid(master, day),
            "040000008200E00074C5B7101A82E00807EA091790724A05B203DD01000000000000000010000000FCA544CCF85BF34897D0017CE959197D"
        );
        assert_eq!(super::occurrence_ical_uid("short", day), "short");
    }
}
