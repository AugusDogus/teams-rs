//! The file tools: what a channel's Files tab holds, and a file in
//! SharePoint or OneDrive, by its link, read here or given as a download
//! link the agent fetches itself (resolved through the shares API, so the
//! link's own permissions apply). A spreadsheet reads as its cells.
//! Nothing in SharePoint is ever changed.

use rmcp::{handler::server::wrapper::Parameters, model::CallToolResult, model::ContentBlock, schemars, tool, tool_router, ErrorData as McpError};
use serde::{Deserialize, Serialize};
use tokio::sync::oneshot;

use super::{failed, image_mime, json_result, AppQuery, TeamsMcp};
use crate::sheet::{column_letters, Workbook};

/// The largest file read here; a bigger one is fetched through file_link.
const READ_CAP: u64 = 25 * 1024 * 1024;
/// The most text one read gives back.
const TEXT_CAP: usize = 200_000;

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ChannelFilesArgs {
    /// The channel's id from list_teams.
    pub channel_id: String,
    /// A folder's id from an earlier channel_files listing, to list what it holds; left out, the channel's own folder.
    pub folder_id: Option<String>,
    /// Optional account id, org name, email, or tenant_id from list_accounts (default: the active account).
    #[serde(default)]
    pub account: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct FileArgs {
    /// The file's SharePoint or OneDrive link: one a message holds (in read_messages' text or files) or a url from channel_files.
    pub url: String,
    /// Optional account id, org name, email, or tenant_id from list_accounts (default: the active account).
    #[serde(default)]
    pub account: Option<String>,
}

#[derive(Debug, Serialize)]
struct EntryOut {
    id: String,
    name: String,
    folder: bool,
    /// Bytes, on a file.
    #[serde(skip_serializing_if = "Option::is_none")]
    size: Option<u64>,
    /// What a folder holds.
    #[serde(skip_serializing_if = "Option::is_none")]
    items: Option<u64>,
    modified: String,
    /// The link read_file and file_link take.
    url: String,
}

#[derive(Debug, Serialize)]
struct FolderOut {
    folder_id: String,
    entries: Vec<EntryOut>,
}

#[derive(Debug, Serialize)]
struct LinkOut {
    name: String,
    size: u64,
    /// Fetches the file with no sign-in, for about an hour.
    download_url: String,
}

fn link(url: &str) -> Result<&str, McpError> {
    let url = url.trim();
    crate::api::client::sharepoint_host(url).map_err(|e| McpError::invalid_params(format!("{e:#}; nothing was fetched"), None))?;
    Ok(url)
}

/// Every sheet's cells as text: a heading per sheet, the column letters,
/// then each row that holds anything, numbered as Excel numbers it.
fn workbook_text(book: &Workbook) -> String {
    let mut out = String::new();
    for sheet in &book.sheets {
        out.push_str(&format!("## {}\n", sheet.name));
        if sheet.rows.is_empty() {
            out.push_str("(empty)\n\n");
            continue;
        }
        let letters: Vec<String> = (0..sheet.width as u32).map(|i| column_letters(sheet.first_col + i)).collect();
        out.push_str(&format!("row\t{}\n", letters.join("\t")));
        for (i, row) in sheet.rows.iter().enumerate() {
            let last = row.iter().rposition(|c| !c.trim().is_empty());
            let Some(last) = last else { continue };
            let cells: Vec<String> = row[..=last].iter().map(|c| c.replace(['\t', '\r', '\n'], " ")).collect();
            out.push_str(&format!("{}\t{}\n", sheet.first_row as usize + 1 + i, cells.join("\t")));
        }
        out.push('\n');
    }
    if book.truncated() {
        out.push_str(&format!("(a sheet was cut at {} rows or {} columns)\n", crate::sheet::ROW_CAP, crate::sheet::COL_CAP));
    }
    out
}

/// `text` within the cap, saying where it was cut.
fn capped(mut text: String) -> String {
    if text.len() > TEXT_CAP {
        let mut at = TEXT_CAP;
        while !text.is_char_boundary(at) {
            at -= 1;
        }
        text.truncate(at);
        text.push_str(&format!("\n…cut here at {TEXT_CAP} bytes; file_link fetches the whole file"));
    }
    text
}

/// A file as an agent can take it in: a spreadsheet's cells, a picture,
/// or text; `None` for anything else.
pub(super) fn file_content(name: &str, bytes: Vec<u8>) -> Result<Option<ContentBlock>, McpError> {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    if matches!(ext.as_str(), "xlsx" | "xlsm" | "xlsb" | "xls" | "ods") {
        let book = Workbook::parse(bytes).map_err(|e| failed(&format!("reading the spreadsheet {name}"), e))?;
        return Ok(Some(ContentBlock::text(capped(workbook_text(&book)))));
    }
    let mime = image_mime(&bytes);
    if mime != "application/octet-stream" {
        use base64::Engine as _;
        return Ok(Some(ContentBlock::image(base64::engine::general_purpose::STANDARD.encode(&bytes), mime)));
    }
    match String::from_utf8(bytes) {
        Ok(text) if !text.contains('\0') => Ok(Some(ContentBlock::text(capped(text)))),
        _ => Ok(None),
    }
}

impl TeamsMcp {
    async fn channel_group(&self, account: Option<String>, channel_id: &str) -> Result<String, McpError> {
        let (reply, rx) = oneshot::channel();
        self.app
            .send(AppQuery::ChannelGroup { account, channel_id: channel_id.to_string(), reply })
            .map_err(|_| McpError::internal_error("the app is closing", None))?;
        let group = rx.await.map_err(|_| McpError::internal_error("the app did not answer", None))?;
        group.ok_or_else(|| McpError::invalid_params(format!("{channel_id} is not a channel of a team list_teams lists"), None))
    }
}

#[tool_router(router = files_router, vis = "pub(super)")]
impl TeamsMcp {
    #[tool(description = "What a channel's Files tab holds: its folders and files, folders first, each with its id, size or item count, when it was changed, and the url read_file and file_link take. folder_id lists a folder from an earlier listing. A team's shared files are mostly in its General channel's folder.")]
    async fn channel_files(&self, Parameters(args): Parameters<ChannelFilesArgs>) -> Result<CallToolResult, McpError> {
        let account = self.resolve_account_id(args.account.as_deref())?;
        let client = self.client_for(args.account.as_deref())?;
        let channel_id = args.channel_id.trim();
        let group = self.channel_group(account, channel_id).await?;
        let (drive, root) = client.channel_files_folder(&group, channel_id).await.map_err(|e| failed("finding the channel's files folder", e))?;
        let folder = args.folder_id.map(|f| f.trim().to_string()).filter(|f| !f.is_empty()).unwrap_or(root);
        let entries = client.drive_children(&drive, &folder).await.map_err(|e| failed("listing the folder", e))?;
        let entries = entries
            .into_iter()
            .map(|e| EntryOut {
                id: e.id,
                name: e.name,
                folder: e.is_folder,
                size: (!e.is_folder).then_some(e.size),
                items: e.is_folder.then_some(e.child_count),
                modified: e.modified,
                url: e.web_url,
            })
            .collect();
        json_result(&FolderOut { folder_id: folder, entries })
    }

    #[tool(description = "A file in SharePoint or OneDrive, by its link: a spreadsheet (xlsx, xls, ods) comes as each sheet's cells, rows numbered as Excel numbers them; a picture as an image; a text file as its text. Anything else (a PDF, a Word document), or a file over 25 MB, is named with its size, for file_link. Nothing is changed.")]
    async fn read_file(&self, Parameters(args): Parameters<FileArgs>) -> Result<CallToolResult, McpError> {
        let client = self.client_for(args.account.as_deref())?;
        let url = link(&args.url)?;
        let (info, bytes) = client.share_file(url, READ_CAP).await.map_err(|e| failed("fetching the file", e))?;
        let content = match bytes {
            Some(bytes) => file_content(&info.name, bytes)?,
            None => None,
        };
        let content = content.unwrap_or_else(|| {
            let why = if info.size > READ_CAP { "more than the 25 MB read here" } else { "not a spreadsheet, picture or text" };
            ContentBlock::text(format!("{} ({} bytes): {why}, so not shown here; file_link gives a link to fetch it", info.name, info.size))
        });
        Ok(CallToolResult::success(vec![content]))
    }

    #[tool(description = "A download link for a file in SharePoint or OneDrive, by its link: the file's name, size, and a download_url that fetches it (curl -o, say) with no sign-in, for about an hour. The link is a credential while it lasts: fetch it here, don't pass it on. Nothing is changed in SharePoint.")]
    async fn file_link(&self, Parameters(args): Parameters<FileArgs>) -> Result<CallToolResult, McpError> {
        let client = self.client_for(args.account.as_deref())?;
        let url = link(&args.url)?;
        let (_, _, info) = client.share_link_item(url).await.map_err(|e| failed("finding the file", e))?;
        json_result(&LinkOut { name: info.name, size: info.size, download_url: info.download_url })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sheet::Sheet;

    #[test]
    fn a_sheet_reads_as_numbered_rows_under_its_column_letters() {
        let sheet = Sheet {
            name: "Priorities".into(),
            rows: vec![
                vec!["Request#".into(), "Item".into(), String::new()],
                vec![String::new(), String::new(), String::new()],
                vec!["28".into(), "POS details\nline two".into(), String::new()],
            ],
            width: 3,
            first_col: 1,
            first_row: 2,
            col_widths: vec![None; 3],
        };
        let text = workbook_text(&Workbook { sheets: vec![sheet] });
        assert_eq!(text, "## Priorities\nrow\tB\tC\tD\n3\tRequest#\tItem\n5\t28\tPOS details line two\n\n");
    }

    #[test]
    fn only_sharepoint_links_are_fetched() {
        assert!(link(" https://x.sharepoint.com/:x:/s/Site/IQB1?e=a ").is_ok());
        assert!(link("https://example.com/a.xlsx").expect_err("refused").message.contains("nothing was fetched"));
    }

    #[test]
    fn text_and_pictures_read_and_other_files_do_not() {
        let text = file_content("notes.csv", b"a,b\n1,2\n".to_vec()).expect("read").expect("text");
        assert_eq!(text.as_text().map(|t| t.text.as_str()), Some("a,b\n1,2\n"));
        assert!(file_content("x.png", b"\x89PNG\r\n\x1a\n....".to_vec()).expect("read").expect("picture").as_image().is_some());
        assert!(file_content("x.pdf", vec![0x25, 0x50, 0x44, 0x46, 0, 0xff]).expect("read").is_none());
    }

    #[test]
    fn the_file_tools_are_served_with_their_inputs() {
        let tools = TeamsMcp::files_router().list_all();
        for (name, field) in [("channel_files", "channel_id"), ("channel_files", "folder_id"), ("read_file", "url"), ("file_link", "url")] {
            let tool = tools.iter().find(|t| t.name == name).unwrap_or_else(|| panic!("{name} is listed"));
            assert!(serde_json::to_string(&tool.input_schema).expect("schema").contains(&format!("\"{field}\"")), "{name} lacks {field}");
        }
    }
}
