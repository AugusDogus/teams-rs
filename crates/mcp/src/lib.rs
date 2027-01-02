//! The app's MCP server: an agent's way into the signed-in account while
//! the app runs. Streamable HTTP on loopback, served by hyper on the
//! app's own tokio runtime, so it lives and dies with the window and
//! shares the session (one token owner, no second login). A client signs
//! in once through the app's own OAuth server (`auth`): the app asks the
//! user to let it in, and the token it gets then outlives restarts.
//!
//! Reads, and writes that send nothing: the chats and teams the sidebar
//! holds, a chat's messages, message search, an inline picture, the
//! calendar, and mail (folders, a folder's messages, a search, one
//! message, an attachment); a channel's files and a SharePoint or
//! OneDrive file read, or a short-lived link to download it, by its
//! link (`files`); mail drafts made and edited in Drafts for the
//! user to send; mail already in the mailbox moved, archived, deleted to
//! Deleted Items and marked read (`filing`); and the inbox rules that file
//! arriving mail, with the folders they file into (`rules`).

use std::{
    convert::Infallible,
    sync::{Arc, Mutex},
};

use anyhow::Result;
use base64::Engine as _;
use hyper::{body::Bytes, Request, Response, StatusCode};
use http_body_util::{combinators::BoxBody, BodyExt, Full};
use rmcp::{
    handler::server::wrapper::Parameters,
    model::{CallToolResult, ContentBlock, ServerCapabilities, ServerConfig},
    schemars, tool, tool_handler, tool_router,
    transport::streamable_http_server::{session::local::LocalSessionManager, StreamableHttpServerConfig, StreamableHttpService},
    ErrorData as McpError, ServerHandler,
};
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, oneshot};

// The backend's and the model's modules under the names this code has
// always used (`crate::api`, `crate::sheet`), as the app's crate root
// names them.
use teams_core::{api, recordings, util};
use teams_model::sheet;

use crate::api::client::TeamsClient;

pub mod accounts;
pub mod answers;
pub mod auth;
mod files;
mod filing;
mod rules;
pub use accounts::{AccountClients, AccountEntry, AccountInfo};
pub use auth::{ApprovalRequest, AuthStore, LinkedAgent};

/// The port the server listens on, unless `TEAMS_MCP_PORT` says otherwise.
pub const DEFAULT_PORT: u16 = 7325;

/// A chat or channel as the sidebar lists it.
#[derive(Debug, Clone, Serialize)]
pub struct ChatInfo {
    pub id: String,
    pub title: String,
    /// `chat`, `meeting` or `channel`.
    pub kind: &'static str,
    pub preview: String,
    pub unread: bool,
    pub muted: bool,
    /// RFC 3339 time of the last message, when known.
    pub last_time: Option<String>,
}

/// A team and its channels.
#[derive(Debug, Clone, Serialize)]
pub struct TeamInfo {
    pub id: String,
    pub name: String,
    pub channels: Vec<ChatInfo>,
}

/// A question for the app's own state, answered on the UI thread.
pub enum AppQuery {
    ListAccounts { reply: oneshot::Sender<Vec<AccountInfo>> },
    ListChats { account: Option<String>, reply: oneshot::Sender<Vec<ChatInfo>> },
    ListTeams { account: Option<String>, reply: oneshot::Sender<Vec<TeamInfo>> },
    /// The Microsoft 365 group (the team) a channel belongs to, which its
    /// files are found by; `None` for an id that isn't a known channel.
    ChannelGroup { account: Option<String>, channel_id: String, reply: oneshot::Sender<Option<String>> },
}

#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
pub struct AccountArgs {
    /// Optional account id, org name, email, or tenant_id from list_accounts (default: the active account).
    #[serde(default)]
    pub account: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ListChatsArgs {
    /// How many chats, newest first (default 50, at most 500).
    pub limit: Option<usize>,
    /// Only chats with unread messages.
    pub unread_only: Option<bool>,
    /// Optional account id, org name, email, or tenant_id from list_accounts (default: the active account).
    #[serde(default)]
    pub account: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ReadMessagesArgs {
    /// The chat or channel id from list_chats or list_teams.
    pub conversation_id: String,
    /// How many messages, newest first (default 30, at most 100).
    pub limit: Option<u32>,
    /// Optional account id, org name, email, or tenant_id from list_accounts (default: the active account).
    #[serde(default)]
    pub account: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct SearchArgs {
    /// Words to look for across every chat and channel.
    pub query: String,
    /// Optional account id, org name, email, or tenant_id from list_accounts (default: the active account).
    #[serde(default)]
    pub account: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ImageArgs {
    /// An image id from a message's `images`.
    pub object_id: String,
    /// Optional account id, org name, email, or tenant_id from list_accounts (default: the active account).
    #[serde(default)]
    pub account: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct RecordingArgs {
    /// A recording's id from list_recordings.
    pub id: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct RecordingFrameArgs {
    /// A recording's id from list_recordings.
    pub id: String,
    /// Seconds into the recording.
    pub seconds: f64,
}

/// One line of a recording's transcript, for an agent.
#[derive(Debug, Serialize)]
struct CueOut {
    /// "h:mm:ss" from the start of the recording.
    start: String,
    speaker: Option<String>,
    text: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct CalendarArgs {
    /// Start of the range, RFC 3339 (default: now).
    pub start: Option<String>,
    /// End of the range, RFC 3339 (default: a week from the start).
    pub end: Option<String>,
    /// Optional account id, org name, email, or tenant_id from list_accounts (default: the active account).
    #[serde(default)]
    pub account: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct MailListArgs {
    /// A folder id from mail_folders, or a well-known name: inbox (default), sentitems, drafts, archive, junkemail, deleteditems.
    pub folder: Option<String>,
    /// How many messages, newest first (default 25, at most 100).
    pub limit: Option<u32>,
    /// Only unread messages.
    pub unread_only: Option<bool>,
    /// Optional account id, org name, email, or tenant_id from list_accounts (default: the active account).
    #[serde(default)]
    pub account: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct MailSearchArgs {
    /// Words to look for in subjects, bodies and senders across the mailbox.
    pub query: String,
    /// How many hits (default 25, at most 100).
    pub limit: Option<u32>,
    /// Optional account id, org name, email, or tenant_id from list_accounts (default: the active account).
    #[serde(default)]
    pub account: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct MailReadArgs {
    /// A message id from mail_list or mail_search.
    pub message_id: String,
    /// Optional account id, org name, email, or tenant_id from list_accounts (default: the active account).
    #[serde(default)]
    pub account: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct MailAttachmentArgs {
    /// The message's id.
    pub message_id: String,
    /// The attachment's id from mail_read.
    pub attachment_id: String,
    /// Optional account id, org name, email, or tenant_id from list_accounts (default: the active account).
    #[serde(default)]
    pub account: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct MailDraftArgs {
    /// Make the draft a reply to this message (an id from mail_list or mail_search): threaded with it and quoting it below the body, as Outlook replies. Leave out for a new message.
    pub reply_to: Option<String>,
    /// With reply_to: reply to everyone on the message, not only its sender.
    pub reply_all: Option<bool>,
    /// Recipients, each "Name <address>" or a bare address. Required for a new message; on a reply, given ones replace the reply's own (its sender, or everyone for reply_all).
    pub to: Option<Vec<String>>,
    /// Cc recipients, written as for to; on a reply, given ones replace the reply's own.
    pub cc: Option<Vec<String>>,
    /// The subject. Required for a new message; a reply keeps "RE: " and the original's unless this is given.
    pub subject: Option<String>,
    /// The message's text, written above the quoted original on a reply.
    pub body: String,
    /// What body is: "text" (the default; lines kept) or "html".
    pub body_format: Option<BodyFormat>,
    /// Files to attach, as absolute paths on this computer (a PDF, say).
    pub attachments: Option<Vec<String>>,
    /// Pictures shown in the body rather than listed as attachments (a screenshot, say): each a local image and the content id the HTML body shows it by, as <img src="cid:CONTENT_ID">. Needs body_format "html"; every one must be shown in the body, and every cid: in the body must be one of these.
    pub inline_images: Option<Vec<InlineImageArg>>,
    /// Optional account id, org name, email, or tenant_id from list_accounts (default: the active account).
    #[serde(default)]
    pub account: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct MailUpdateDraftArgs {
    /// The draft to change: its id from mail_create_draft, or from mail_list or mail_search where draft is true. Sent and received mail is refused.
    pub draft_id: String,
    /// Replaces the draft's recipients, each "Name <address>" or a bare address; [] clears them. Left out, they stay.
    pub to: Option<Vec<String>>,
    /// Replaces the draft's cc recipients, written as for to; [] clears them. Left out, they stay.
    pub cc: Option<Vec<String>>,
    /// Replaces the subject. Left out, it stays.
    pub subject: Option<String>,
    /// Replaces the message's text; on a reply, only the text above the quoted original, which stays. Left out, the body stays. A new body must still show the draft's pictures (their content_id is in mail_read) unless they are taken off.
    pub body: Option<String>,
    /// What body is: "text" (the default; lines kept) or "html".
    pub body_format: Option<BodyFormat>,
    /// Files to attach, as absolute paths on this computer.
    pub attachments: Option<Vec<String>>,
    /// Pictures to add to the body, as for mail_create_draft: each shown by <img src="cid:CONTENT_ID"> in the body (the one given, else the draft's own). A body given with them needs body_format "html".
    pub inline_images: Option<Vec<InlineImageArg>>,
    /// Attachments to take off, by their id from mail_read (the pictures in the body among them; one the body still shows can't be taken off unless an inline image with its content_id replaces it).
    pub remove_attachments: Option<Vec<String>>,
    /// Optional account id, org name, email, or tenant_id from list_accounts (default: the active account).
    #[serde(default)]
    pub account: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct InlineImageArg {
    /// The image, as an absolute path on this computer (PNG, JPEG, GIF or WebP).
    pub path: String,
    /// The id the body's <img src="cid:..."> names it by: letters, digits and . _ - @ only, e.g. "screenshot-1".
    pub content_id: String,
}

#[derive(Debug, Clone, Copy, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum BodyFormat {
    Text,
    Html,
}

/// The largest file a draft takes (Outlook's own limit for an attachment
/// uploaded to a message).
const ATTACHMENT_MAX: u64 = 150 * 1024 * 1024;

/// A file's type from its extension, for the attachment's content type.
fn content_type_of(name: &str) -> &'static str {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "pdf" => "application/pdf",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "txt" => "text/plain",
        "csv" => "text/csv",
        "html" | "htm" => "text/html",
        "zip" => "application/zip",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        _ => "application/octet-stream",
    }
}

/// The draft the arguments describe, checked: its kind, people, subject
/// and body, and every file read, all before anything is saved.
async fn draft_request(args: MailDraftArgs) -> Result<crate::api::mail::DraftRequest, McpError> {
    use crate::api::mail::{cid_references, DraftBody, DraftKind, DraftRequest};
    let invalid = |m: String| McpError::invalid_params(m, None);
    let kind = match (args.reply_to.filter(|id| !id.trim().is_empty()), args.reply_all.unwrap_or(false)) {
        (None, true) => return Err(invalid("reply_all needs reply_to, the message being answered".into())),
        (None, false) => DraftKind::New,
        (Some(message_id), false) => DraftKind::Reply { message_id },
        (Some(message_id), true) => DraftKind::ReplyAll { message_id },
    };
    let to = addresses("to", args.to.unwrap_or_default(), NOT_SAVED)?;
    let cc = addresses("cc", args.cc.unwrap_or_default(), NOT_SAVED)?;
    let subject = args.subject.filter(|s| !s.trim().is_empty());
    if kind == DraftKind::New {
        if to.is_empty() {
            return Err(invalid("a new message needs at least one recipient in to (or give reply_to to answer a message); no draft was saved".into()));
        }
        if subject.is_none() {
            return Err(invalid("a new message needs a subject; no draft was saved".into()));
        }
    }
    let body = match args.body_format.unwrap_or(BodyFormat::Text) {
        BodyFormat::Text => DraftBody::Text(args.body),
        BodyFormat::Html => DraftBody::Html(args.body),
    };
    let mut files = Vec::new();
    for path in args.attachments.unwrap_or_default() {
        files.push(attached_file(&path, NOT_SAVED).await?);
    }
    let inline = args.inline_images.unwrap_or_default();
    if !inline.is_empty() || matches!(&body, DraftBody::Html(h) if !cid_references(h).is_empty()) {
        let DraftBody::Html(html) = &body else {
            return Err(invalid("inline_images need body_format \"html\", whose <img src=\"cid:...\"> shows them; no draft was saved".into()));
        };
        let shown = cid_references(html);
        let mut given: Vec<&str> = Vec::new();
        for image in &inline {
            let id = image.content_id.as_str();
            check_content_id(id, NOT_SAVED)?;
            if given.contains(&id) {
                return Err(invalid(format!("content_id {id:?} is given twice; no draft was saved")));
            }
            if !shown.iter().any(|s| s == id) {
                let body_shows = if shown.is_empty() { "no cid: pictures".to_string() } else { shown.iter().map(|s| format!("cid:{s}")).collect::<Vec<_>>().join(", ") };
                return Err(invalid(format!("inline image {} (content_id {id:?}) is not shown in the body, which shows {body_shows}; add <img src=\"cid:{id}\"> where it goes; no draft was saved", image.path)));
            }
            given.push(id);
        }
        if let Some(missing) = shown.iter().find(|s| !given.contains(&s.as_str())) {
            return Err(invalid(format!("the body shows cid:{missing}, but no inline image has that content_id; no draft was saved")));
        }
        for image in inline {
            files.push(inline_file(image, NOT_SAVED).await?);
        }
    }
    Ok(DraftRequest { kind, to, cc, subject, body, files })
}

/// The edit the arguments describe, its own parts checked and every file
/// read; what it changes is checked against the draft afterwards.
async fn draft_edit(args: MailUpdateDraftArgs) -> Result<(String, crate::api::mail::DraftEdit), McpError> {
    use crate::api::mail::{DraftBody, DraftEdit};
    let invalid = |m: String| McpError::invalid_params(m, None);
    let draft_id = args.draft_id.trim().to_string();
    if draft_id.is_empty() {
        return Err(invalid(format!("draft_id is empty; {NOT_CHANGED}")));
    }
    let to = args.to.map(|l| addresses("to", l, NOT_CHANGED)).transpose()?;
    let cc = args.cc.map(|l| addresses("cc", l, NOT_CHANGED)).transpose()?;
    let body = args.body.map(|b| match args.body_format.unwrap_or(BodyFormat::Text) {
        BodyFormat::Text => DraftBody::Text(b),
        BodyFormat::Html => DraftBody::Html(b),
    });
    let inline = args.inline_images.unwrap_or_default();
    if !inline.is_empty() && matches!(body, Some(DraftBody::Text(_))) {
        return Err(invalid(format!("inline_images with a body need body_format \"html\", whose <img src=\"cid:...\"> shows them; {NOT_CHANGED}")));
    }
    let mut add = Vec::new();
    for path in args.attachments.unwrap_or_default() {
        add.push(attached_file(&path, NOT_CHANGED).await?);
    }
    for image in inline {
        check_content_id(&image.content_id, NOT_CHANGED)?;
        add.push(inline_file(image, NOT_CHANGED).await?);
    }
    let remove = args.remove_attachments.unwrap_or_default().into_iter().map(|id| id.trim().to_string()).filter(|id| !id.is_empty()).collect();
    Ok((draft_id, DraftEdit { to, cc, subject: args.subject, body, remove, add }))
}

/// What a refused draft tool call says it left: a new draft unsaved, or
/// an existing one unchanged.
const NOT_SAVED: &str = "no draft was saved";
const NOT_CHANGED: &str = "nothing was changed";

/// People as an agent writes them, each checked.
fn addresses(field: &str, list: Vec<String>, outcome: &str) -> Result<Vec<crate::api::mail::MailAddress>, McpError> {
    list.iter()
        .filter(|s| !s.trim().is_empty())
        .map(|s| {
            crate::api::mail::parse_address(s)
                .ok_or_else(|| McpError::invalid_params(format!("{field}: {s:?} is not an email address (write \"Name <address>\" or the address); {outcome}"), None))
        })
        .collect()
}

/// A content id plain enough for a `cid:` reference.
fn check_content_id(id: &str, outcome: &str) -> Result<(), McpError> {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '@')) {
        return Err(McpError::invalid_params(format!("content_id {id:?} may hold only letters, digits and . _ - @; {outcome}"), None));
    }
    Ok(())
}

/// A local file for the attachment list, read and typed by its name.
async fn attached_file(path: &str, outcome: &str) -> Result<crate::api::mail::DraftFile, McpError> {
    let (name, bytes) = read_draft_file(path, outcome).await?;
    Ok(crate::api::mail::DraftFile { content_type: content_type_of(&name).to_string(), name, bytes, placement: crate::api::mail::Placement::Attached })
}

/// A local picture for the body, read; anything not a picture refused.
async fn inline_file(image: InlineImageArg, outcome: &str) -> Result<crate::api::mail::DraftFile, McpError> {
    let (name, bytes) = read_draft_file(&image.path, outcome).await?;
    let content_type = content_type_of(&name);
    if !content_type.starts_with("image/") {
        return Err(McpError::invalid_params(format!("inline image {} is not a PNG, JPEG, GIF or WebP picture; attach it with attachments instead; {outcome}", image.path), None));
    }
    let placement = crate::api::mail::Placement::Inline { content_id: image.content_id };
    Ok(crate::api::mail::DraftFile { content_type: content_type.to_string(), name, bytes, placement })
}

/// A local file for a draft, checked (an absolute path to a file Outlook
/// takes) and read: its name and bytes.
async fn read_draft_file(path: &str, outcome: &str) -> Result<(String, Vec<u8>), McpError> {
    let invalid = |m: String| McpError::invalid_params(m, None);
    let p = std::path::Path::new(path);
    if !p.is_absolute() {
        return Err(invalid(format!("{path:?} is not an absolute path; {outcome}")));
    }
    let meta = tokio::fs::metadata(p).await.map_err(|e| invalid(format!("{path}: {e}; {outcome}")))?;
    if !meta.is_file() {
        return Err(invalid(format!("{path} is not a file; {outcome}")));
    }
    if meta.len() > ATTACHMENT_MAX {
        return Err(invalid(format!("{path} is {} MB, over the 150 MB Outlook takes; {outcome}", meta.len() / (1024 * 1024))));
    }
    let bytes = tokio::fs::read(p).await.map_err(|e| invalid(format!("reading {path}: {e}; {outcome}")))?;
    let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| path.to_string());
    Ok((name, bytes))
}

/// A saved draft as the tool reports it.
#[derive(Debug, Serialize)]
struct DraftOut {
    id: String,
    /// Opens the draft in Outlook on the web, to review and send.
    web_link: String,
    /// Always false: the draft waits in Drafts for the user to send it.
    sent: bool,
}

/// A mail message as the tools list it.
#[derive(Debug, Serialize)]
struct MailOut {
    id: String,
    subject: String,
    from: String,
    to: Vec<String>,
    received: String,
    read: bool,
    /// Not sent: still being written, whatever folder it sits in.
    draft: bool,
    /// Graph's own flag: false when the only attachments are the pictures
    /// in the body, which mail_read lists all the same.
    has_attachments: bool,
    preview: String,
}

/// One mail message whole.
#[derive(Debug, Serialize)]
struct MailFullOut {
    id: String,
    subject: String,
    from: String,
    to: Vec<String>,
    cc: Vec<String>,
    received: String,
    read: bool,
    /// Not sent: still being written, whatever folder it sits in.
    draft: bool,
    text: String,
    attachments: Vec<AttachmentOut>,
    web_link: String,
}

#[derive(Debug, Serialize)]
struct AttachmentOut {
    id: String,
    name: String,
    content_type: String,
    size: u64,
    inline: bool,
    /// An inline picture's id, which the body shows it by as
    /// <img src="cid:...">.
    #[serde(skip_serializing_if = "String::is_empty")]
    content_id: String,
}

fn address(r: &crate::api::mail::MailRecipient) -> String {
    let a = &r.email_address;
    if a.name.is_empty() || a.name == a.address { a.address.clone() } else { format!("{} <{}>", a.name, a.address) }
}

fn mail_out(m: crate::api::mail::MailMessage) -> MailOut {
    MailOut {
        id: m.id,
        subject: m.subject,
        from: m.from.as_ref().map(address).unwrap_or_default(),
        to: m.to_recipients.iter().map(address).collect(),
        received: m.received_date_time,
        read: m.is_read,
        draft: m.is_draft,
        has_attachments: m.has_attachments,
        preview: m.body_preview,
    }
}

/// A message as the tools report it.
#[derive(Debug, Serialize)]
struct MessageOut {
    id: String,
    sender: String,
    sender_id: Option<String>,
    time: Option<String>,
    /// `message`, or the event kind for a call, a membership change and
    /// the like.
    kind: String,
    /// The body as markdown: code blocks as fences with their language,
    /// marks as the usual markers, links as `[text](url)`, quotes as `> `.
    text: String,
    edited: bool,
    /// Ids of the pictures in the message, for get_image.
    images: Vec<String>,
    /// Files attached to it (shared from SharePoint or OneDrive), for
    /// read_file and file_link.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    files: Vec<FileOut>,
}

#[derive(Debug, Serialize)]
struct FileOut {
    name: String,
    url: String,
}

#[derive(Debug, Serialize)]
struct EventOut {
    id: String,
    subject: String,
    start: Option<String>,
    end: Option<String>,
    all_day: bool,
    organizer: Option<String>,
    location: Option<String>,
    online_meeting: bool,
    my_response: String,
    preview: String,
}

/// A recording's shared screen at a time into it, as PNG (teams-call's
/// `record::share_frame`, which decodes the H.264): given by an app built
/// with calls, `None` in one without.
pub type ShareFrame = fn(&std::path::Path, u64) -> Option<Vec<u8>>;

#[derive(Clone)]
struct TeamsMcp {
    accounts: AccountClients,
    app: mpsc::UnboundedSender<AppQuery>,
    share_frame: Option<ShareFrame>,
}

impl TeamsMcp {
    /// Every tool: the Teams ones, the mail ones, the filing ones and the rule ones, one router.
    fn routers(&self) -> rmcp::handler::server::router::tool::ToolRouter<Self> {
        Self::tool_router() + Self::mail_router() + Self::files_router() + Self::filing_router() + Self::rules_router()
    }

    pub(crate) fn client_for(&self, account: Option<&str>) -> Result<Arc<TeamsClient>, McpError> {
        self.accounts.resolve(account).map(|(_, c)| c).map_err(|m| McpError::invalid_params(m, None))
    }

    pub(crate) fn resolve_account_id(&self, account: Option<&str>) -> Result<Option<String>, McpError> {
        match account.map(str::trim).filter(|s| !s.is_empty()) {
            None => Ok(None),
            Some(q) => self.accounts.resolve(Some(q)).map(|(id, _)| Some(id)).map_err(|m| McpError::invalid_params(m, None)),
        }
    }
}

fn json_result<T: Serialize>(value: &T) -> Result<CallToolResult, McpError> {
    let text = serde_json::to_string_pretty(value).map_err(|e| McpError::internal_error(e.to_string(), None))?;
    Ok(CallToolResult::success(vec![ContentBlock::text(text)]))
}

fn failed(what: &str, e: anyhow::Error) -> McpError {
    McpError::internal_error(format!("{what}: {e:#}"), None)
}

/// The picture format from its first bytes.
fn image_mime(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(b"\x89PNG") {
        "image/png"
    } else if bytes.starts_with(b"\xff\xd8") {
        "image/jpeg"
    } else if bytes.starts_with(b"GIF8") {
        "image/gif"
    } else if bytes.len() > 12 && &bytes[8..12] == b"WEBP" {
        "image/webp"
    } else {
        "application/octet-stream"
    }
}

/// A sender's id as the service names people (`8:orgid:<object id>`),
/// off the contacts URL `from` carries.
fn sender_mri(from: &str) -> String {
    from.rsplit('/').next().unwrap_or(from).to_string()
}

/// The ids of the pictures in a message's HTML (`.../objects/<id>/views/...`).
fn image_ids(html: &str) -> Vec<String> {
    html.split("/objects/")
        .skip(1)
        .filter_map(|rest| rest.split('/').next())
        .filter(|id| !id.is_empty())
        .map(String::from)
        .collect()
}

#[tool_router]
impl TeamsMcp {
    #[tool(description = "All signed-in Microsoft Teams accounts in the running app, with each account's id, org, email, active state, and unread count. Pass an account's id, org, email, or tenant_id as the optional account parameter on other tools to target a specific account (default: the active account).")]
    async fn list_accounts(&self) -> Result<CallToolResult, McpError> {
        let (reply, rx) = oneshot::channel();
        self.app.send(AppQuery::ListAccounts { reply }).map_err(|_| McpError::internal_error("the app is closing", None))?;
        let accounts = rx.await.map_err(|_| McpError::internal_error("the app did not answer", None))?;
        json_result(&accounts)
    }

    #[tool(description = "The chats the sidebar lists (1:1s, groups and meeting chats), newest first, with each one's last message and unread state.")]
    async fn list_chats(&self, Parameters(args): Parameters<ListChatsArgs>) -> Result<CallToolResult, McpError> {
        let account = self.resolve_account_id(args.account.as_deref())?;
        let (reply, rx) = oneshot::channel();
        self.app.send(AppQuery::ListChats { account, reply }).map_err(|_| McpError::internal_error("the app is closing", None))?;
        let chats = rx.await.map_err(|_| McpError::internal_error("the app did not answer", None))?;
        let limit = args.limit.unwrap_or(50).min(500);
        let unread_only = args.unread_only.unwrap_or(false);
        let out: Vec<ChatInfo> = chats.into_iter().filter(|c| !unread_only || c.unread).take(limit).collect();
        json_result(&out)
    }

    #[tool(description = "The teams I belong to and their channels.")]
    async fn list_teams(&self, Parameters(args): Parameters<AccountArgs>) -> Result<CallToolResult, McpError> {
        let account = self.resolve_account_id(args.account.as_deref())?;
        let (reply, rx) = oneshot::channel();
        self.app.send(AppQuery::ListTeams { account, reply }).map_err(|_| McpError::internal_error("the app is closing", None))?;
        let teams = rx.await.map_err(|_| McpError::internal_error("the app did not answer", None))?;
        json_result(&teams)
    }

    #[tool(description = "The latest messages of a chat or channel, newest first, as markdown (code blocks fenced, links as [text](url)) with the ids of any pictures and the links of any attached files.")]
    async fn read_messages(&self, Parameters(args): Parameters<ReadMessagesArgs>) -> Result<CallToolResult, McpError> {
        let client = self.client_for(args.account.as_deref())?;
        let limit = args.limit.unwrap_or(30).clamp(1, 100);
        let messages = client.get_messages(&args.conversation_id, limit).await.map_err(|e| failed("reading messages", e))?;
        let out: Vec<MessageOut> = messages
            .into_iter()
            .filter(|m| !m.id.is_empty())
            .map(|m| {
                let html = m.content.unwrap_or_default();
                let kind = match m.messagetype.as_deref() {
                    None | Some("RichText/Html") | Some("Text") | Some("RichText/Media_Card") => "message".to_string(),
                    Some(other) => other.to_string(),
                };
                // An event's body is the service's XML, no use to a reader.
                let text = if kind == "message" { crate::util::html_to_markdown(&html) } else { String::new() };
                MessageOut {
                    id: m.id,
                    sender: m.imdisplayname.unwrap_or_default(),
                    sender_id: m.from.map(|f| sender_mri(&f)),
                    time: m.composetime,
                    kind,
                    text,
                    edited: m.properties.as_ref().and_then(|p| p.get("edittime")).is_some(),
                    images: image_ids(&html),
                    files: crate::util::parse_file_cards(m.properties.as_ref())
                        .into_iter()
                        .filter(|f| !f.url.is_empty())
                        .map(|f| FileOut { name: f.name, url: f.url })
                        .collect(),
                }
            })
            .collect();
        json_result(&out)
    }

    #[tool(description = "Search messages across every chat and channel; each hit names its chat, sender, time and the matching passage.")]
    async fn search_messages(&self, Parameters(args): Parameters<SearchArgs>) -> Result<CallToolResult, McpError> {
        let client = self.client_for(args.account.as_deref())?;
        let hits = client.search_messages(&args.query).await.map_err(|e| failed("searching", e))?;
        json_result(&hits)
    }

    #[tool(description = "A picture from a message, by the id read_messages gave for it.")]
    async fn get_image(&self, Parameters(args): Parameters<ImageArgs>) -> Result<CallToolResult, McpError> {
        let client = self.client_for(args.account.as_deref())?;
        let bytes = client.fetch_object_image(&args.object_id).await.map_err(|e| failed("fetching the picture", e))?;
        let Some(bytes) = bytes else {
            return Err(McpError::invalid_params("no picture with that id", None));
        };
        let mime = image_mime(&bytes);
        let data = base64::engine::general_purpose::STANDARD.encode(&bytes);
        Ok(CallToolResult::success(vec![ContentBlock::image(data, mime)]))
    }

    #[tool(description = "The calls recorded on this computer, newest first: id, title, meeting thread, when, length in seconds, participants, whether the shared screen was saved and whether a transcript exists (recording_transcript reads it; recording_share_frame shows the screen at a time).")]
    async fn list_recordings(&self) -> Result<CallToolResult, McpError> {
        let entries = tokio::task::spawn_blocking(recordings::entries).await.map_err(|e| McpError::internal_error(e.to_string(), None))?;
        json_result(&entries)
    }

    #[tool(description = "A recording's transcript, made on this computer: each line's start time, speaker (the one the meeting named as talking; the user's own lines under their name) and text. Empty until it has been made: each recording is transcribed on its own after its call ends, which takes a few minutes.")]
    async fn recording_transcript(&self, Parameters(args): Parameters<RecordingArgs>) -> Result<CallToolResult, McpError> {
        let Some(dir) = recordings::dir_of(&args.id) else {
            return Err(McpError::invalid_params("no recording with that id", None));
        };
        let path = recordings::transcript_path(&dir);
        let cues: Vec<CueOut> = match tokio::fs::read_to_string(&path).await {
            Ok(text) => crate::util::parse_vtt(&text).into_iter().map(|c| CueOut { start: c.start, speaker: c.speaker, text: c.text }).collect(),
            Err(_) => Vec::new(),
        };
        json_result(&cues)
    }

    #[tool(description = "The shared screen of a recording at a moment, as a picture: the frame at the given seconds into the recording, or an error when nothing was shared by then.")]
    async fn recording_share_frame(&self, Parameters(args): Parameters<RecordingFrameArgs>) -> Result<CallToolResult, McpError> {
        let Some(dir) = recordings::dir_of(&args.id) else {
            return Err(McpError::invalid_params("no recording with that id", None));
        };
        let Some(share_frame) = self.share_frame else {
            return Err(McpError::internal_error("this copy of the app is built without calls, so it can't decode a recording's shared screen; ask teams-client, or read recording_transcript", None));
        };
        let t_ms = (args.seconds.max(0.0) * 1000.0) as u64;
        let png = tokio::task::spawn_blocking(move || share_frame(&dir, t_ms)).await.map_err(|e| McpError::internal_error(e.to_string(), None))?;
        let Some(png) = png else {
            return Err(McpError::invalid_params("nothing was shared by that time", None));
        };
        let data = base64::engine::general_purpose::STANDARD.encode(&png);
        Ok(CallToolResult::success(vec![ContentBlock::image(data, "image/png")]))
    }

    #[tool(description = "My calendar's events in a time range (default: the coming week).")]
    async fn calendar_view(&self, Parameters(args): Parameters<CalendarArgs>) -> Result<CallToolResult, McpError> {
        let client = self.client_for(args.account.as_deref())?;
        let start = match args.start {
            Some(s) => chrono::DateTime::parse_from_rfc3339(&s).map_err(|e| McpError::invalid_params(format!("start: {e}"), None))?.with_timezone(&chrono::Utc),
            None => chrono::Utc::now(),
        };
        let end = match args.end {
            Some(s) => chrono::DateTime::parse_from_rfc3339(&s).map_err(|e| McpError::invalid_params(format!("end: {e}"), None))?.with_timezone(&chrono::Utc),
            None => start + chrono::Duration::days(7),
        };
        let calendars = client.graph_calendars().await.map_err(|e| failed("listing calendars", e))?;
        let Some(cal) = calendars.iter().find(|c| c.is_default_calendar).or(calendars.first()) else {
            return Err(McpError::internal_error("no calendar on this account", None));
        };
        let events = client.graph_calendar_view(&cal.id, &start.to_rfc3339(), &end.to_rfc3339()).await.map_err(|e| failed("reading the calendar", e))?;
        let out: Vec<EventOut> = events
            .into_iter()
            .map(|e| EventOut {
                id: e.id,
                subject: e.subject,
                start: e.start.map(|d| d.date_time),
                end: e.end.map(|d| d.date_time),
                all_day: e.is_all_day,
                organizer: e.organizer.map(|o| o.email_address.name).filter(|s| !s.is_empty()),
                location: e.location.map(|l| l.display_name).filter(|s| !s.is_empty()),
                online_meeting: e.is_online_meeting,
                my_response: e.response_status.response,
                preview: e.body_preview,
            })
            .collect();
        json_result(&out)
    }
}

#[tool_router(router = mail_router)]
impl TeamsMcp {
    #[tool(description = "The mailbox's folders with their unread and total counts.")]
    async fn mail_folders(&self, Parameters(args): Parameters<AccountArgs>) -> Result<CallToolResult, McpError> {
        let client = self.client_for(args.account.as_deref())?;
        let folders = client.mail_folders().await.map_err(|e| failed("listing mail folders", e))?;
        json_result(&folders)
    }

    #[tool(description = "A mail folder's newest messages (the inbox unless told otherwise) without bodies; mail_read gives one whole.")]
    async fn mail_list(&self, Parameters(args): Parameters<MailListArgs>) -> Result<CallToolResult, McpError> {
        let client = self.client_for(args.account.as_deref())?;
        let folder = args.folder.unwrap_or_else(|| "inbox".into());
        let limit = args.limit.unwrap_or(25).clamp(1, 100);
        let messages = client.mail_list(&folder, limit, args.unread_only.unwrap_or(false)).await.map_err(|e| failed("listing mail", e))?;
        let out: Vec<MailOut> = messages.into_iter().map(mail_out).collect();
        json_result(&out)
    }

    #[tool(description = "Search the mailbox, drafts included (a hit with draft true was never sent); hits come as mail_list lists them, best match first.")]
    async fn mail_search(&self, Parameters(args): Parameters<MailSearchArgs>) -> Result<CallToolResult, McpError> {
        let client = self.client_for(args.account.as_deref())?;
        let limit = args.limit.unwrap_or(25).clamp(1, 100);
        let messages = client.mail_search(&args.query, limit).await.map_err(|e| failed("searching mail", e))?;
        let out: Vec<MailOut> = messages.into_iter().map(mail_out).collect();
        json_result(&out)
    }

    #[tool(description = "One mail message whole: its people, its body as plain text, and its attachments, the pictures in the body among them (an inline one is marked [image: name] where it sits in the text; fetch any attachment with mail_attachment by its id, not its name).")]
    async fn mail_read(&self, Parameters(args): Parameters<MailReadArgs>) -> Result<CallToolResult, McpError> {
        let client = self.client_for(args.account.as_deref())?;
        let m = client.mail_message(&args.message_id).await.map_err(|e| failed("reading the message", e))?;
        // Always listed: the message's flag is false when its only
        // attachments are the pictures in its body.
        let attachments = client.mail_attachments(&args.message_id).await.map_err(|e| failed("listing the attachments", e))?;
        let text = match m.body {
            Some(b) if b.content_type.eq_ignore_ascii_case("html") => crate::util::html_to_text(&crate::api::mail::name_inline_pictures(&b.content, &attachments)),
            Some(b) => b.content,
            None => m.body_preview,
        };
        let out = MailFullOut {
            id: m.id,
            subject: m.subject,
            from: m.from.as_ref().map(address).unwrap_or_default(),
            to: m.to_recipients.iter().map(address).collect(),
            cc: m.cc_recipients.iter().map(address).collect(),
            received: m.received_date_time,
            read: m.is_read,
            draft: m.is_draft,
            text,
            attachments: attachments
                .into_iter()
                .map(|a| AttachmentOut { id: a.id, name: a.name, content_type: a.content_type, size: a.size, inline: a.is_inline, content_id: if a.is_inline { a.content_id } else { String::new() } })
                .collect(),
            web_link: m.web_link,
        };
        json_result(&out)
    }

    #[tool(description = "Save an email to the Drafts folder for the user to review and send themselves; it is never sent. A new message (to and subject required), or with reply_to a reply (reply_all for everyone) threaded with that message and quoting it below the body, as Outlook replies. Files attach from absolute local paths; inline_images put pictures in the body instead, shown where an HTML body has <img src=\"cid:CONTENT_ID\">. Returns the draft's id and its Outlook on the web link.")]
    async fn mail_create_draft(&self, Parameters(args): Parameters<MailDraftArgs>) -> Result<CallToolResult, McpError> {
        let client = self.client_for(args.account.as_deref())?;
        let request = draft_request(args).await?;
        let draft = client.mail_create_draft(&request).await.map_err(|e| failed("saving the draft", e))?;
        json_result(&DraftOut { id: draft.id, web_link: draft.web_link, sent: false })
    }

    #[tool(description = "Change a draft in place, as Graph updates one; it is never sent. Fields given replace the draft's (to, cc, subject, and body, which on a reply replaces only the text above the quoted original); attachments and inline_images are added; remove_attachments takes attachments off by their mail_read ids. Anything that isn't a draft is refused. Returns the draft's id and its Outlook on the web link.")]
    async fn mail_update_draft(&self, Parameters(args): Parameters<MailUpdateDraftArgs>) -> Result<CallToolResult, McpError> {
        let client = self.client_for(args.account.as_deref())?;
        let (draft_id, edit) = draft_edit(args).await?;
        let current = client.mail_message(&draft_id).await.map_err(|e| failed("reading the draft", e))?;
        let attachments = client.mail_attachments(&draft_id).await.map_err(|e| failed("listing the draft's attachments", e))?;
        let update = edit.check(&current, &attachments).map_err(|m| McpError::invalid_params(m, None))?;
        let draft = client.mail_update_draft(&update).await.map_err(|e| failed("updating the draft", e))?;
        json_result(&DraftOut { id: draft.id, web_link: draft.web_link, sent: false })
    }

    #[tool(description = "A mail attachment: a spreadsheet (xlsx, xls, ods) comes as each sheet's cells, a picture as an image, a text file as its text, anything else as its name, type and size.")]
    async fn mail_attachment(&self, Parameters(args): Parameters<MailAttachmentArgs>) -> Result<CallToolResult, McpError> {
        let client = self.client_for(args.account.as_deref())?;
        let a = client.mail_attachment(&args.message_id, &args.attachment_id).await.map_err(|e| failed("fetching the attachment", e))?;
        let Some(b64) = a.content_bytes else {
            return Err(McpError::invalid_params("that attachment is not a file (an attached item or a link)", None));
        };
        if a.content_type.starts_with("image/") {
            return Ok(CallToolResult::success(vec![ContentBlock::image(b64, a.content_type)]));
        }
        let bytes = base64::engine::general_purpose::STANDARD.decode(&b64).map_err(|e| McpError::internal_error(format!("decoding the attachment: {e}"), None))?;
        if let Some(content) = files::file_content(&a.name, bytes)? {
            return Ok(CallToolResult::success(vec![content]));
        }
        Ok(CallToolResult::success(vec![ContentBlock::text(format!("{} ({}, {} bytes): not a spreadsheet, picture or text, so not shown here", a.name, a.content_type, a.size))]))
    }
}

#[tool_handler(router = self.routers())]
impl ServerHandler for TeamsMcp {
    fn get_info(&self) -> ServerConfig {
        let mut info = ServerConfig::new(ServerCapabilities::builder().enable_tools().build());
        info.server_info = rmcp::model::Implementation::new("teams-client", env!("CARGO_PKG_VERSION"));
        info.with_instructions(
            "The signed-in Microsoft Teams accounts, read through the running Teams app. \
             Call list_accounts to see all connected accounts; pass an account's id, org, email, or tenant_id \
             as the optional account parameter on any account-scoped tool (omitting it targets the active account). \
             Start with list_chats or list_teams for conversation ids, read_messages for a conversation's text, \
             search_messages to find something across all of them, get_image for a picture a message holds, \
             calendar_view for upcoming events, channel_files for what a channel's Files tab holds, read_file \
             for a SharePoint or OneDrive file by its link (a spreadsheet as its cells) and file_link for a \
             short-lived link to download one, and mail_folders, mail_list, mail_search, mail_read and mail_attachment for the \
             mailbox. Most tools only read. The writes: mail_create_draft saves an \
             email (new, or a reply quoting the original, with attachments) to the Drafts folder for the user \
             to review and send, and mail_update_draft changes a draft in place; mail_move moves messages to a \
             folder (archive among them), mail_delete moves them to Deleted Items (nothing is deleted for good), \
             and mail_mark_read marks them read or unread; mail_rules lists the inbox rules, \
             mail_create_rule, mail_update_rule and mail_delete_rule make, change (including switching on or off) \
             and delete them, and mail_create_folder makes a folder for mail to be moved into. A rule acts on \
             mail as it arrives; mail already in a folder is filed with mail_move. No tool sends mail or posts to Teams.",
        )
    }
}

fn plain(status: StatusCode, text: &'static str) -> Response<BoxBody<Bytes, Infallible>> {
    Response::builder().status(status).body(Full::new(Bytes::from_static(text.as_bytes())).boxed()).unwrap_or_else(|_| Response::new(Full::new(Bytes::new()).boxed()))
}

/// A running server: its store, for Settings to list and revoke agents,
/// and its task. Dropping it stops the server: the listener closes and
/// every open connection with it, so the port is free again at once.
pub struct McpServer {
    pub port: u16,
    pub store: Arc<Mutex<AuthStore>>,
    pub accounts: AccountClients,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for McpServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Where a server listens, and where it keeps the agents it let in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub port: u16,
    /// Its `mcp-auth.json`.
    pub store: std::path::PathBuf,
}

/// Start serving on the runtime for a single client (convenience wrapper over
/// [`serve_accounts_at`]).
pub fn serve_at(place: Place, rt: &tokio::runtime::Handle, client: Arc<TeamsClient>, app: mpsc::UnboundedSender<AppQuery>, approvals: mpsc::UnboundedSender<ApprovalRequest>, share_frame: Option<ShareFrame>) -> std::io::Result<McpServer> {
    serve_accounts_at(place, rt, AccountClients::single(client), app, approvals, share_frame)
}

/// Start serving on the runtime: a listener on loopback at `place`, the
/// sign-in routes open to all, `/mcp` to a signed-in agent. Only return a
/// server after its listener owns the port advertised to agents.
pub fn serve_accounts_at(place: Place, rt: &tokio::runtime::Handle, accounts: AccountClients, app: mpsc::UnboundedSender<AppQuery>, approvals: mpsc::UnboundedSender<ApprovalRequest>, share_frame: Option<ShareFrame>) -> std::io::Result<McpServer> {
    let listener = {
        let _runtime = rt.enter();
        let socket = tokio::net::TcpSocket::new_v4()?;
        #[cfg(unix)]
        socket.set_reuseaddr(true)?;
        socket.bind((std::net::Ipv4Addr::LOCALHOST, place.port).into())?;
        socket.listen(1024)?
    };
    let port = listener.local_addr()?.port();
    let store = Arc::new(Mutex::new(AuthStore::load_from(place.store)));
    let base: Arc<str> = format!("http://127.0.0.1:{port}").into();
    let accounts_for_service = accounts.clone();
    let service = Arc::new(StreamableHttpService::new(
        move || Ok(TeamsMcp { accounts: accounts_for_service.clone(), app: app.clone(), share_frame }),
        LocalSessionManager::default().into(),
        StreamableHttpServerConfig::default(),
    ));
    let served = store.clone();
    let task = rt.spawn(async move {
        // Connections live in a set the accept loop owns, so ending the
        // loop ends them too.
        let mut connections = tokio::task::JoinSet::new();
        log::info!("mcp: serving at {base}/mcp");
        loop {
            let (stream, _) = match listener.accept().await {
                Ok(s) => s,
                Err(e) => {
                    log::warn!("mcp: accept failed: {e}");
                    continue;
                }
            };
            while connections.try_join_next().is_some() {}
            let (service, store, base, approvals) = (service.clone(), served.clone(), base.clone(), approvals.clone());
            connections.spawn(async move {
                let handler = hyper::service::service_fn(move |req: Request<hyper::body::Incoming>| {
                    let (service, store, base, approvals) = (service.clone(), store.clone(), base.clone(), approvals.clone());
                    async move {
                        if req.uri().path() != "/mcp" {
                            return Ok::<_, Infallible>(match auth::handle(req, &base, &store, &approvals).await {
                                Some(resp) => resp,
                                None => plain(StatusCode::NOT_FOUND, "the MCP endpoint is /mcp"),
                            });
                        }
                        let presented = req.headers().get(hyper::header::AUTHORIZATION).and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer "));
                        let signed_in = presented.is_some_and(|t| store.lock().map(|s| s.token_ok(t)).unwrap_or(false));
                        if !signed_in {
                            return Ok(auth::unauthorized(&base));
                        }
                        Ok(service.handle(req).await)
                    }
                });
                if let Err(e) = hyper::server::conn::http1::Builder::new().serve_connection(hyper_util::rt::TokioIo::new(stream), handler).await {
                    log::debug!("mcp: connection ended: {e}");
                }
            });
        }
    });
    Ok(McpServer { port, store, accounts, task })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picture_ids_come_from_the_object_urls() {
        let html = r#"<p>hi <img src="https://x/objects/0-a/views/imgo"></p><p><img src="https://x/objects/0-b/views/imgo"></p>"#;
        assert_eq!(image_ids(html), vec!["0-a", "0-b"]);
        assert!(image_ids("<p>none</p>").is_empty());
    }

    #[test]
    fn a_senders_id_is_the_end_of_the_contacts_url() {
        assert_eq!(sender_mri("https://teams.cloud.microsoft/api/chatsvc/amer/v1/users/ME/contacts/8:orgid:abc"), "8:orgid:abc");
        assert_eq!(sender_mri("8:orgid:abc"), "8:orgid:abc");
    }

    #[test]
    fn the_format_is_read_off_the_bytes() {
        assert_eq!(image_mime(b"\x89PNG\r\n"), "image/png");
        assert_eq!(image_mime(b"\xff\xd8\xff"), "image/jpeg");
        assert_eq!(image_mime(b"RIFF\0\0\0\0WEBPVP8 "), "image/webp");
        assert_eq!(image_mime(b"nope"), "application/octet-stream");
    }

    #[test]
    fn the_draft_tool_is_served_with_its_inputs() {
        let tools = TeamsMcp::mail_router().list_all();
        let tool = tools.iter().find(|t| t.name == "mail_create_draft").expect("mail_create_draft is listed");
        assert!(tool.description.as_deref().unwrap_or_default().contains("never sent"));
        let schema = serde_json::to_string(&tool.input_schema).expect("schema");
        for field in ["reply_to", "reply_all", "to", "cc", "subject", "body", "body_format", "attachments", "inline_images", "content_id"] {
            assert!(schema.contains(&format!("\"{field}\"")), "{field} missing from {schema}");
        }
    }

    #[test]
    fn the_update_tool_is_served_with_its_inputs() {
        let tools = TeamsMcp::mail_router().list_all();
        let tool = tools.iter().find(|t| t.name == "mail_update_draft").expect("mail_update_draft is listed");
        assert!(tool.description.as_deref().unwrap_or_default().contains("never sent"));
        let schema = serde_json::to_string(&tool.input_schema).expect("schema");
        for field in ["draft_id", "to", "cc", "subject", "body", "body_format", "attachments", "inline_images", "remove_attachments"] {
            assert!(schema.contains(&format!("\"{field}\"")), "{field} missing from {schema}");
        }
    }

    #[tokio::test]
    async fn an_edit_keeps_what_it_is_not_given() {
        let edit = |v| async move { draft_edit(serde_json::from_value(v).expect("update arguments")).await };
        let refused = |v| async move { edit(v).await.expect_err("should be refused").message.to_string() };
        assert!(refused(serde_json::json!({ "draft_id": " " })).await.contains("draft_id is empty"));
        assert!(refused(serde_json::json!({ "draft_id": "AAMk", "cc": ["nobody"] })).await.contains("nothing was changed"));
        let shot = serde_json::json!([{ "path": "/tmp/x.png", "content_id": "s" }]);
        assert!(refused(serde_json::json!({ "draft_id": "AAMk", "body": "hi", "inline_images": shot })).await.contains("need body_format"));

        let (id, e) = edit(serde_json::json!({ "draft_id": "AAMk", "cc": [], "remove_attachments": ["att-1"] })).await.expect("an edit");
        assert_eq!(id, "AAMk");
        assert!(e.to.is_none() && e.subject.is_none() && e.body.is_none() && e.add.is_empty());
        assert_eq!((e.cc.map(|c| c.len()), e.remove), (Some(0), vec!["att-1".to_string()]));
    }

    fn draft_args(json: serde_json::Value) -> MailDraftArgs {
        serde_json::from_value(json).expect("draft arguments")
    }

    #[tokio::test]
    async fn a_draft_is_checked_before_anything_is_saved() {
        use crate::api::mail::{DraftBody, DraftKind};
        let err = |v| async move { draft_request(draft_args(v)).await.expect_err("should be refused").message.to_string() };
        assert!(err(serde_json::json!({ "body": "hi", "reply_all": true })).await.contains("reply_all needs reply_to"));
        assert!(err(serde_json::json!({ "body": "hi", "subject": "S" })).await.contains("at least one recipient"));
        assert!(err(serde_json::json!({ "body": "hi", "to": ["a@example.com"] })).await.contains("needs a subject"));
        assert!(err(serde_json::json!({ "body": "hi", "reply_to": "AAMk", "to": ["not an address"] })).await.contains("is not an email address"));
        assert!(err(serde_json::json!({ "body": "hi", "reply_to": "AAMk", "attachments": ["receipt.pdf"] })).await.contains("not an absolute path"));
        assert!(err(serde_json::json!({ "body": "hi", "reply_to": "AAMk", "attachments": ["/nonexistent/receipt.pdf"] })).await.contains("no draft was saved"));

        // A reply needs only its body; a file is read, typed by its name.
        let dir = std::env::temp_dir().join(format!("draft-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let pdf = dir.join("Receipt-1.pdf");
        std::fs::write(&pdf, b"%PDF-1.4 test").expect("temp file");
        let req = draft_request(draft_args(serde_json::json!({
            "body": "<p>Attached.</p>", "body_format": "html", "reply_to": "AAMk", "reply_all": true,
            "attachments": [pdf.to_string_lossy()],
        })))
        .await
        .expect("a reply-all draft");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(req.kind, DraftKind::ReplyAll { message_id: "AAMk".into() });
        assert!(req.to.is_empty() && req.subject.is_none());
        assert_eq!(req.body, DraftBody::Html("<p>Attached.</p>".into()));
        assert_eq!((req.files[0].name.as_str(), req.files[0].content_type.as_str(), req.files[0].bytes.len()), ("Receipt-1.pdf", "application/pdf", 13));
    }

    #[tokio::test]
    async fn inline_images_are_checked_against_the_body() {
        use crate::api::mail::Placement;
        let dir = std::env::temp_dir().join(format!("inline-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let (png, pdf) = (dir.join("shot.png"), dir.join("Receipt.pdf"));
        std::fs::write(&png, b"\x89PNG fake").expect("temp file");
        std::fs::write(&pdf, b"%PDF-1.4").expect("temp file");
        let (png, pdf) = (png.to_string_lossy().to_string(), pdf.to_string_lossy().to_string());
        let reply = |body: &str, format: &str, inline: serde_json::Value| {
            draft_args(serde_json::json!({ "reply_to": "AAMk", "body": body, "body_format": format, "inline_images": inline, "attachments": [pdf.clone()] }))
        };
        let refused = |args| async move { draft_request(args).await.expect_err("should be refused").message.to_string() };
        let one = serde_json::json!([{ "path": png, "content_id": "shot-1" }]);
        assert!(refused(reply("see below", "text", one.clone())).await.contains("need body_format"));
        assert!(refused(reply("<p>no picture</p>", "html", one.clone())).await.contains("not shown in the body"));
        assert!(refused(reply(r#"<img src="cid:shot-2">"#, "html", one.clone())).await.contains("not shown in the body, which shows cid:shot-2"));
        assert!(refused(reply(r#"<img src="cid:shot-2">"#, "html", serde_json::json!([]))).await.contains("no inline image has that content_id"));
        assert!(refused(reply(r#"<img src="cid:a b">"#, "html", serde_json::json!([{ "path": png, "content_id": "a b" }]))).await.contains("may hold only"));
        assert!(refused(reply(r#"<img src="cid:r">"#, "html", serde_json::json!([{ "path": pdf, "content_id": "r" }]))).await.contains("not a PNG"));
        assert!(refused(reply(r#"<img src="cid:s">"#, "html", serde_json::json!([{ "path": png, "content_id": "s" }, { "path": png, "content_id": "s" }]))).await.contains("given twice"));

        // Shown where the body says, and the PDF still an attachment.
        let req = draft_request(reply(r#"<p>Here:</p><img src="cid:shot-1" width="600">"#, "html", one)).await.expect("a draft with a picture in it");
        let _ = std::fs::remove_dir_all(&dir);
        let placed: Vec<_> = req.files.iter().map(|f| (f.name.as_str(), f.content_type.as_str(), &f.placement)).collect();
        assert_eq!(placed, vec![("Receipt.pdf", "application/pdf", &Placement::Attached), ("shot.png", "image/png", &Placement::Inline { content_id: "shot-1".into() })]);
    }
}
