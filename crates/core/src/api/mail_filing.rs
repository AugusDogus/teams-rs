//! Filing mail already in the mailbox through Graph (under Mail.ReadWrite):
//! messages moved to a folder (Deleted Items, for a delete, so nothing is
//! deleted for good) and marked read or unread. Nothing here sends any.

use anyhow::{Context, Result};
use futures::StreamExt as _;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::client::{GraphBody, TeamsClient};
use super::gate::Change;
use super::mail::urlencode;

/// Requests in flight at once: Outlook's limit per mailbox.
const AT_ONCE: usize = 4;

/// A message moved: Graph gives it a new id in its new folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Moved {
    pub id: String,
    pub new_id: String,
}

/// A message left as it was, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Missed {
    pub id: String,
    pub error: String,
}

/// What a batch did: each message is in one list or the other, in the
/// order given.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Filed<T> {
    pub done: Vec<T>,
    pub failed: Vec<Missed>,
}

impl<T> Filed<T> {
    fn sorted(results: Vec<(String, Result<T>)>) -> Self {
        let mut filed = Filed { done: Vec::new(), failed: Vec::new() };
        for (id, result) in results {
            match result {
                Ok(t) => filed.done.push(t),
                Err(e) => filed.failed.push(Missed { id, error: format!("{e:#}") }),
            }
        }
        filed
    }
}

impl TeamsClient {
    /// Move messages to `folder_id` (a folder's id, as
    /// [`Self::mail_folder_id`] finds one), a few at a time; one that
    /// fails is reported and the rest still move.
    pub async fn mail_move(&self, ids: &[String], folder_id: &str) -> Filed<Moved> {
        // The futures made first: a stream mapping through a closure isn't
        // Send for every lifetime, which the tool handlers need.
        let moves: Vec<_> = ids.iter().map(|id| self.move_one(id, folder_id)).collect();
        let results = futures::stream::iter(moves).buffered(AT_ONCE).collect().await;
        Filed::sorted(results)
    }

    /// Mark messages read (or unread, `read` false), a few at a time.
    pub async fn mail_mark_read(&self, ids: &[String], read: bool) -> Filed<String> {
        let marks: Vec<_> = ids.iter().map(|id| self.mark_one(id, read)).collect();
        let results = futures::stream::iter(marks).buffered(AT_ONCE).collect().await;
        Filed::sorted(results)
    }

    async fn move_one(&self, id: &str, folder_id: &str) -> (String, Result<Moved>) {
        #[derive(Deserialize)]
        struct Id {
            id: String,
        }
        if let Err(refused) = self.write_guard("moving mail", Change::Other) {
            return (id.to_string(), Err(refused));
        }
        let path = format!("me/messages/{}/move", urlencode(id));
        let moved = match self.graph_send(reqwest::Method::POST, &path, GraphBody::Json(json!({ "destinationId": folder_id }))).await {
            Ok(text) => serde_json::from_str::<Id>(&text).context("parsing the moved message").map(|m| Moved { id: id.to_string(), new_id: m.id }),
            Err(e) => Err(e),
        };
        (id.to_string(), moved)
    }

    async fn mark_one(&self, id: &str, read: bool) -> (String, Result<String>) {
        if let Err(refused) = self.write_guard("marking mail read", Change::Other) {
            return (id.to_string(), Err(refused));
        }
        let path = format!("me/messages/{}", urlencode(id));
        let marked = self.graph_send(reqwest::Method::PATCH, &path, GraphBody::Json(json!({ "isRead": read }))).await.map(|_| id.to_string());
        (id.to_string(), marked)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_batch_reports_each_message_in_order() {
        let results = vec![
            ("a".to_string(), Ok("a".to_string())),
            ("b".to_string(), Err(anyhow::anyhow!("graph returned 404 Not Found"))),
            ("c".to_string(), Ok("c".to_string())),
        ];
        let filed = Filed::sorted(results);
        assert_eq!(filed.done, vec!["a".to_string(), "c".to_string()]);
        assert_eq!(filed.failed, vec![Missed { id: "b".into(), error: "graph returned 404 Not Found".into() }]);
    }
}
