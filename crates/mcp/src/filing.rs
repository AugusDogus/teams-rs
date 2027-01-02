//! The tools that file mail already in the mailbox: move it (archiving it
//! among the moves), delete it to Deleted Items, mark it read or unread
//! (`teams_core::api::mail_filing`). Nothing is deleted for good, and none
//! sends anything.

use rmcp::{handler::server::wrapper::Parameters, model::CallToolResult, schemars, tool, tool_router, ErrorData as McpError};
use serde::{Deserialize, Serialize};

use super::{failed, json_result, TeamsMcp};
use crate::api::mail_filing::{Missed, Moved};

/// The most messages one call takes.
const MAX_MESSAGES: usize = 100;

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct MailMoveArgs {
    /// The messages, by their ids from mail_list or mail_search (at most 100).
    pub message_ids: Vec<String>,
    /// Where to: an id from mail_folders, a well-known name (archive, inbox, junkemail, deleteditems...) or a top-level folder's name.
    pub folder: String,
    /// Optional account id, org name, email, or tenant_id from list_accounts (default: the active account).
    #[serde(default)]
    pub account: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct MailDeleteArgs {
    /// The messages, by their ids from mail_list or mail_search (at most 100).
    pub message_ids: Vec<String>,
    /// Optional account id, org name, email, or tenant_id from list_accounts (default: the active account).
    #[serde(default)]
    pub account: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct MailMarkReadArgs {
    /// The messages, by their ids from mail_list or mail_search (at most 100).
    pub message_ids: Vec<String>,
    /// true marks them read (the default), false unread.
    pub read: Option<bool>,
    /// Optional account id, org name, email, or tenant_id from list_accounts (default: the active account).
    #[serde(default)]
    pub account: Option<String>,
}

#[derive(Debug, Serialize)]
struct FolderOut {
    id: String,
    name: String,
}

#[derive(Debug, Serialize)]
struct MovedOut {
    folder: FolderOut,
    /// Each message moved, with the new id it has in the folder.
    moved: Vec<Moved>,
    failed: Vec<Missed>,
}

#[derive(Debug, Serialize)]
struct MarkedOut {
    read: bool,
    marked: Vec<String>,
    failed: Vec<Missed>,
}

/// The ids given, trimmed and each once, in their order; an empty list,
/// an empty id or too many are refused.
fn message_ids(ids: Vec<String>, outcome: &str) -> Result<Vec<String>, McpError> {
    let invalid = |m: String| McpError::invalid_params(m, None);
    if ids.is_empty() {
        return Err(invalid(format!("message_ids is empty; {outcome}")));
    }
    let mut out: Vec<String> = Vec::with_capacity(ids.len());
    for id in ids {
        let id = id.trim();
        if id.is_empty() {
            return Err(invalid(format!("message_ids has an empty id; {outcome}")));
        }
        if !out.iter().any(|o| o == id) {
            out.push(id.to_string());
        }
    }
    if out.len() > MAX_MESSAGES {
        return Err(invalid(format!("{} messages given, more than the {MAX_MESSAGES} one call takes; split them across calls; {outcome}", out.len())));
    }
    Ok(out)
}

impl TeamsMcp {
    /// Move the messages to the folder named, found first: when it isn't
    /// found, nothing moves.
    async fn move_to(&self, account: Option<&str>, ids: Vec<String>, folder: &str) -> Result<CallToolResult, McpError> {
        let client = self.client_for(account)?;
        let folder = folder.trim();
        if folder.is_empty() {
            return Err(McpError::invalid_params("folder is empty; nothing was moved", None));
        }
        let folder_id = client.mail_folder_id(folder).await.map_err(|e| failed(&format!("finding the folder \"{folder}\" (nothing was moved)"), e))?;
        let name = client.mail_folder_name(&folder_id).await.unwrap_or_else(|_| folder.to_string());
        let filed = client.mail_move(&ids, &folder_id).await;
        json_result(&MovedOut { folder: FolderOut { id: folder_id, name }, moved: filed.done, failed: filed.failed })
    }
}

#[tool_router(router = filing_router, vis = "pub(super)")]
impl TeamsMcp {
    #[tool(description = "Move messages to a folder: archive them with folder \"archive\", or file them anywhere (a folder id from mail_folders, a well-known name or a top-level folder's name). A moved message gets a new id, given back beside the old one. Each message that can't be moved is listed with why, and the others still move; when the folder isn't found nothing moves. Nothing is sent.")]
    async fn mail_move(&self, Parameters(args): Parameters<MailMoveArgs>) -> Result<CallToolResult, McpError> {
        let ids = message_ids(args.message_ids, "nothing was moved")?;
        self.move_to(args.account.as_deref(), ids, &args.folder).await
    }

    #[tool(description = "Delete messages to Deleted Items, as Outlook's Delete does: they can be moved back from there (mail_list with folder deleteditems lists them), and nothing is deleted for good. Returns each one's new id in Deleted Items, and any that couldn't be moved with why.")]
    async fn mail_delete(&self, Parameters(args): Parameters<MailDeleteArgs>) -> Result<CallToolResult, McpError> {
        let ids = message_ids(args.message_ids, "nothing was deleted")?;
        self.move_to(args.account.as_deref(), ids, "deleteditems").await
    }

    #[tool(description = "Mark messages read, or unread with read false. Each one that can't be marked is listed with why; the others are still marked.")]
    async fn mail_mark_read(&self, Parameters(args): Parameters<MailMarkReadArgs>) -> Result<CallToolResult, McpError> {
        let client = self.client_for(args.account.as_deref())?;
        let ids = message_ids(args.message_ids, "nothing was marked")?;
        let read = args.read.unwrap_or(true);
        let filed = client.mail_mark_read(&ids, read).await;
        json_result(&MarkedOut { read, marked: filed.done, failed: filed.failed })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ids_are_checked_before_anything_moves() {
        let refused = |ids: Vec<&str>| message_ids(ids.into_iter().map(String::from).collect(), "nothing was moved").expect_err("refused").message.to_string();
        assert!(refused(vec![]).contains("message_ids is empty; nothing was moved"));
        assert!(refused(vec!["AAMk1", " "]).contains("an empty id"));
        let many: Vec<String> = (0..=MAX_MESSAGES).map(|i| format!("AAMk{i}")).collect();
        assert!(message_ids(many, "nothing was moved").expect_err("refused").message.contains("split them across calls"));

        let ids = message_ids(vec![" AAMk1 ".into(), "AAMk2".into(), "AAMk1".into()], "nothing was moved").expect("ids");
        assert_eq!(ids, vec!["AAMk1".to_string(), "AAMk2".to_string()]);
    }

    #[test]
    fn the_filing_tools_are_served_with_their_inputs() {
        let tools = TeamsMcp::filing_router().list_all();
        let schema_of = |name: &str| {
            let tool = tools.iter().find(|t| t.name == name).unwrap_or_else(|| panic!("{name} is listed"));
            serde_json::to_string(&tool.input_schema).expect("schema")
        };
        assert!(schema_of("mail_move").contains("\"message_ids\"") && schema_of("mail_move").contains("\"folder\""));
        assert!(schema_of("mail_delete").contains("\"message_ids\""));
        assert!(schema_of("mail_mark_read").contains("\"read\""));
        let delete = tools.iter().find(|t| t.name == "mail_delete").and_then(|t| t.description.as_deref()).unwrap_or_default();
        assert!(delete.contains("Deleted Items") && delete.contains("nothing is deleted for good"));
    }
}
