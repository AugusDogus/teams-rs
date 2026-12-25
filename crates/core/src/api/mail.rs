//! Mail through Graph: the listing of a folder, one message whole, a
//! search, an attachment's bytes, and drafts, made and edited. A draft is
//! saved to the Drafts folder and never sent: nothing here sends (the Graph token
//! carries Mail.ReadWrite but no Mail.Send, and sending was left out on
//! purpose, 2026-10-13); the user sends it from Outlook.

use anyhow::{bail, Context, Result};
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::client::{GraphBody, TeamsClient};
use super::gate::Change;

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MailAddress {
    #[serde(default, deserialize_with = "null_as_default")]
    pub name: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub address: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MailRecipient {
    #[serde(default)]
    pub email_address: MailAddress,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MailBody {
    #[serde(default)]
    pub content_type: String,
    #[serde(default)]
    pub content: String,
}

impl MailBody {
    /// The body as HTML, whichever it is (a plain-text message's is text).
    fn into_html(self) -> String {
        if self.content_type.eq_ignore_ascii_case("text") { DraftBody::Text(self.content).html() } else { self.content }
    }
}

/// A message as Graph lists or returns it; `body` only when asked for.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MailMessage {
    #[serde(default)]
    pub id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub subject: String,
    #[serde(default)]
    pub from: Option<MailRecipient>,
    #[serde(default)]
    pub to_recipients: Vec<MailRecipient>,
    #[serde(default)]
    pub cc_recipients: Vec<MailRecipient>,
    #[serde(default)]
    pub received_date_time: String,
    #[serde(default)]
    pub is_read: bool,
    /// Not sent: a message still being written (in Drafts, or anywhere
    /// a draft is kept).
    #[serde(default)]
    pub is_draft: bool,
    #[serde(default)]
    pub has_attachments: bool,
    #[serde(default, deserialize_with = "null_as_default")]
    pub body_preview: String,
    #[serde(default)]
    pub body: Option<MailBody>,
    #[serde(default)]
    pub web_link: String,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MailFolder {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub unread_item_count: u64,
    #[serde(default)]
    pub total_item_count: u64,
}

/// A field Graph may send as `null` as well as leave out, read as its
/// default either way (`#[serde(default)]` covers only the leaving out).
pub(crate) fn null_as_default<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

/// An attachment's listing (`content_bytes` only on a single fetch).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MailAttachment {
    #[serde(default)]
    pub id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub name: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub content_type: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub is_inline: bool,
    /// What the body's `cid:` picture references name, on a file
    /// attachment (an inline picture's); null on a file that isn't inline.
    #[serde(default, deserialize_with = "null_as_default")]
    pub content_id: String,
    /// Base64, on a file attachment fetched by id.
    #[serde(default)]
    pub content_bytes: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct Page<T> {
    #[serde(default)]
    pub(crate) value: Vec<T>,
}

const LIST_FIELDS: &str = "id,subject,from,toRecipients,receivedDateTime,isRead,isDraft,hasAttachments,bodyPreview,webLink";

pub(crate) fn urlencode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// What a draft is: a new message, or an answer to one already in the
/// mailbox (threaded with it, its original quoted below, as Outlook makes
/// a reply).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DraftKind {
    New,
    /// To the message's sender.
    Reply { message_id: String },
    /// To its sender and everyone else on it.
    ReplyAll { message_id: String },
}

/// A draft's body, as written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DraftBody {
    Html(String),
    Text(String),
}

impl DraftBody {
    /// The body as HTML: text escaped, its lines kept.
    fn html(&self) -> String {
        match self {
            DraftBody::Html(h) => h.clone(),
            DraftBody::Text(t) => {
                let escaped = t.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
                format!("<div>{}</div>", escaped.replace("\r\n", "\n").replace('\n', "<br>"))
            }
        }
    }
}

/// A file to attach: its name, type, bytes, and where it shows.
#[derive(Debug, Clone)]
pub struct DraftFile {
    pub name: String,
    pub content_type: String,
    pub bytes: Vec<u8>,
    pub placement: Placement,
}

/// Where an attached file shows in the message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Placement {
    /// In the attachment list.
    Attached,
    /// In the body, where an `<img src="cid:<content_id>">` names it (an
    /// inline picture, as Outlook embeds a pasted one).
    Inline { content_id: String },
}

/// The content ids an HTML body's `cid:` references name, in order,
/// whatever quotes their attribute is written with.
pub fn cid_references(html: &str) -> Vec<String> {
    let mut out = Vec::new();
    let lower = html.to_ascii_lowercase();
    let mut from = 0;
    while let Some(i) = lower[from..].find("cid:") {
        let start = from + i + 4;
        let id: String = html[start..].chars().take_while(|c| !matches!(c, '"' | '\'' | '>' | ')') && !c.is_whitespace()).collect();
        from = start + id.len();
        if !id.is_empty() && !out.contains(&id) {
            out.push(id);
        }
    }
    out
}

/// Everything a draft is made of. On a reply, an empty `to` or `cc` and
/// no `subject` keep what the reply was given (the sender, or everyone
/// for reply-all, and "RE: " and the subject).
#[derive(Debug, Clone)]
pub struct DraftRequest {
    pub kind: DraftKind,
    pub to: Vec<MailAddress>,
    pub cc: Vec<MailAddress>,
    pub subject: Option<String>,
    pub body: DraftBody,
    pub files: Vec<DraftFile>,
}

/// A saved draft: its id, and its Outlook on the web link to open,
/// review and send it.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedDraft {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub web_link: String,
}

/// An address as a person writes one: `Name <address>` or the bare
/// address. `None` when it is no address.
pub fn parse_address(s: &str) -> Option<MailAddress> {
    let s = s.trim();
    let (name, address) = match (s.rfind('<'), s.ends_with('>')) {
        (Some(open), true) => (s[..open].trim().trim_matches('"').trim(), s[open + 1..s.len() - 1].trim()),
        _ => ("", s),
    };
    let valid = address.split_once('@').is_some_and(|(local, domain)| !local.is_empty() && domain.contains('.') && !address.contains(char::is_whitespace));
    valid.then(|| MailAddress { name: name.to_string(), address: address.to_string() })
}

/// Where an HTML document's content starts (just inside its `<body>`, else
/// at its start), given it lowercased.
fn body_start(lower: &str) -> usize {
    lower.find("<body").and_then(|i| lower[i..].find('>').map(|j| i + j + 1)).unwrap_or(0)
}

/// `body` above what a reply's draft already holds (the quoted original,
/// as Graph wrote it): just inside its `<body>`, else at its start.
fn above_the_quote(draft_html: &str, body: &str) -> String {
    let at = body_start(&draft_html.to_ascii_lowercase());
    format!("{}{body}{}", &draft_html[..at], &draft_html[at..])
}

/// `body` in place of what a draft holds above its quoted original,
/// keeping the quote: Outlook and Graph start a quote with a rule and a
/// `divRplyFwdMsg` header (the first one is this draft's own; a quote
/// holds the older ones). A draft that quotes nothing gets `body` whole.
fn replace_above_the_quote(draft_html: &str, body: &str) -> String {
    let lower = draft_html.to_ascii_lowercase();
    let Some(header) = lower.find("divrplyfwdmsg") else {
        return body.to_string();
    };
    let start = body_start(&lower).min(header);
    let header_div = lower[start..header].rfind("<div").map_or(header, |i| start + i);
    let rule = lower[start..header_div].rfind("<hr").map_or(header_div, |i| start + i);
    // Outlook on the web marks where it appends on send just above the rule.
    let cut = lower[start..rule].rfind("<div id=\"appendonsend\"").map_or(rule, |i| start + i);
    format!("{}{body}{}", &draft_html[..start], &draft_html[cut..])
}

fn recipients(addresses: &[MailAddress]) -> serde_json::Value {
    json!(addresses.iter().map(|a| json!({ "emailAddress": { "name": a.name, "address": a.address } })).collect::<Vec<_>>())
}

/// Changes to make to a draft; a field left `None` keeps what it has, and
/// a list given replaces the draft's (an empty one clears it).
#[derive(Debug, Clone, Default)]
pub struct DraftEdit {
    pub to: Option<Vec<MailAddress>>,
    pub cc: Option<Vec<MailAddress>>,
    pub subject: Option<String>,
    /// On a reply, replaces the text above the quoted original only.
    pub body: Option<DraftBody>,
    /// Ids of attachments on the draft to take off.
    pub remove: Vec<String>,
    pub add: Vec<DraftFile>,
}

/// An edit checked against the draft as it stands, ready to make; only
/// [`DraftEdit::check`] makes one.
#[derive(Debug)]
pub struct DraftUpdate {
    draft_id: String,
    web_link: String,
    /// What the PATCH sets.
    fields: serde_json::Map<String, serde_json::Value>,
    remove: Vec<String>,
    add: Vec<DraftFile>,
}

impl DraftEdit {
    /// The edit checked against the draft (`current`, read with its body,
    /// and its attachments): that it is a draft, that something changes,
    /// that each attachment to take off is on it, and that its pictures
    /// and its body agree afterwards (each picture added shown in the
    /// body, each `cid:` the new body shows given a picture, none taken
    /// off that the body still shows). An error says what to fix; nothing
    /// was changed.
    pub fn check(self, current: &MailMessage, attachments: &[MailAttachment]) -> std::result::Result<DraftUpdate, String> {
        if !current.is_draft {
            return Err(format!("message {} is not a draft (sent and received mail is never changed); nothing was changed", current.id));
        }
        let DraftEdit { to, cc, subject, body, remove, add } = self;
        if to.is_none() && cc.is_none() && subject.is_none() && body.is_none() && remove.is_empty() && add.is_empty() {
            return Err("no change was given (a field, a file to attach or an attachment to take off); nothing was changed".into());
        }
        let mut removed: Vec<&MailAttachment> = Vec::new();
        for id in &remove {
            let Some(a) = attachments.iter().find(|a| &a.id == id) else {
                let on = if attachments.is_empty() { "none".to_string() } else { attachments.iter().map(|a| format!("{} ({})", a.id, a.name)).collect::<Vec<_>>().join(", ") };
                return Err(format!("attachment {id} is not on the draft, whose attachments are: {on}; nothing was changed"));
            };
            if !removed.iter().any(|r| r.id == a.id) {
                removed.push(a);
            }
        }
        let current_html = current.body.as_ref().map_or("", |b| b.content.as_str());
        let written = body.map(|b| b.html());
        let final_html = match &written {
            Some(w) => replace_above_the_quote(current_html, w),
            None => current_html.to_string(),
        };
        let shown = cid_references(&final_html);
        let kept: Vec<&str> =
            attachments.iter().filter(|a| a.is_inline && !a.content_id.is_empty() && !removed.iter().any(|r| r.id == a.id)).map(|a| a.content_id.as_str()).collect();
        let mut added: Vec<&str> = Vec::new();
        for file in &add {
            let Placement::Inline { content_id } = &file.placement else { continue };
            let id = content_id.as_str();
            if kept.contains(&id) {
                return Err(format!("the draft already has a picture with content_id {id:?}; take that one off by its attachment id to replace it, or pick another id; nothing was changed"));
            }
            if added.contains(&id) {
                return Err(format!("content_id {id:?} is given twice; nothing was changed"));
            }
            if !shown.iter().any(|s| s == id) {
                let body_shows = if shown.is_empty() { "no cid: pictures".to_string() } else { shown.iter().map(|s| format!("cid:{s}")).collect::<Vec<_>>().join(", ") };
                return Err(format!("inline image {} (content_id {id:?}) is not shown in the body, which shows {body_shows}; add <img src=\"cid:{id}\"> where it goes; nothing was changed", file.name));
            }
            added.push(id);
        }
        if let Some(w) = &written {
            if let Some(missing) = cid_references(w).into_iter().find(|id| !kept.contains(&id.as_str()) && !added.contains(&id.as_str())) {
                return Err(format!("the body shows cid:{missing}, but neither the draft nor the inline images given have a picture with that content_id; nothing was changed"));
            }
            if let Some(lost) = kept.iter().find(|id| !shown.iter().any(|s| s == *id)) {
                return Err(format!(
                    "the new body no longer shows the draft's picture cid:{lost}: show it with <img src=\"cid:{lost}\"> or take it off by its attachment id; nothing was changed"
                ));
            }
        }
        if let Some(r) = removed.iter().find(|r| r.is_inline && shown.contains(&r.content_id) && !added.contains(&r.content_id.as_str())) {
            return Err(format!(
                "the body still shows {} (cid:{}), so it can't be taken off: give a body without it, or an inline image with that content_id to replace it; nothing was changed",
                r.name, r.content_id
            ));
        }
        let mut fields = serde_json::Map::new();
        if let Some(to) = to {
            fields.insert("toRecipients".into(), recipients(&to));
        }
        if let Some(cc) = cc {
            fields.insert("ccRecipients".into(), recipients(&cc));
        }
        if let Some(subject) = subject {
            fields.insert("subject".into(), json!(subject));
        }
        if written.is_some() {
            fields.insert("body".into(), json!({ "contentType": "HTML", "content": final_html }));
        }
        Ok(DraftUpdate { draft_id: current.id.clone(), web_link: current.web_link.clone(), fields, remove: removed.iter().map(|r| r.id.clone()).collect(), add })
    }
}

/// A file attachment up to this size goes in one request; past it, an
/// upload session (Graph's limit for the one request is 3 MB).
const ONE_REQUEST_MAX: usize = 3 * 1024 * 1024;

impl TeamsClient {
    /// Save a draft to the Drafts folder, never sending it: a new message,
    /// or a reply or reply-all threaded with the original and quoting it,
    /// the body written above the quote; then each file attached. When a
    /// file fails to attach the draft is already saved, and the error
    /// names it.
    pub async fn mail_create_draft(&self, req: &DraftRequest) -> Result<SavedDraft> {
        self.write_guard("saving a mail draft", Change::Other)?;
        let html = req.body.html();
        let draft: SavedDraft = match &req.kind {
            DraftKind::New => {
                let mut message = json!({
                    "subject": req.subject.clone().unwrap_or_default(),
                    "body": { "contentType": "HTML", "content": html },
                    "toRecipients": recipients(&req.to),
                });
                if !req.cc.is_empty() {
                    message["ccRecipients"] = recipients(&req.cc);
                }
                let text = self.graph_send(reqwest::Method::POST, "me/messages", GraphBody::Json(message)).await.context("saving the draft")?;
                serde_json::from_str(&text).context("parsing the saved draft")?
            }
            DraftKind::Reply { message_id } | DraftKind::ReplyAll { message_id } => {
                let action = if matches!(req.kind, DraftKind::ReplyAll { .. }) { "createReplyAll" } else { "createReply" };
                let text = self
                    .graph_send(reqwest::Method::POST, &format!("me/messages/{}/{action}", urlencode(message_id)), GraphBody::Json(json!({})))
                    .await
                    .with_context(|| format!("making the reply to message {message_id}"))?;
                let reply: MailMessage = serde_json::from_str(&text).context("parsing the reply draft")?;
                let quoted = reply.body.map(MailBody::into_html).unwrap_or_default();
                let mut changes = json!({ "body": { "contentType": "HTML", "content": above_the_quote(&quoted, &html) } });
                if !req.to.is_empty() {
                    changes["toRecipients"] = recipients(&req.to);
                }
                if !req.cc.is_empty() {
                    changes["ccRecipients"] = recipients(&req.cc);
                }
                if let Some(subject) = &req.subject {
                    changes["subject"] = json!(subject);
                }
                let text = self
                    .graph_send(reqwest::Method::PATCH, &format!("me/messages/{}", urlencode(&reply.id)), GraphBody::Json(changes))
                    .await
                    .with_context(|| format!("writing the reply draft {} (saved in Drafts with the quote alone, {})", reply.id, reply.web_link))?;
                serde_json::from_str(&text).context("parsing the reply draft")?
            }
        };
        for file in &req.files {
            self.attach_to_draft(&draft.id, file)
                .await
                .with_context(|| format!("attaching {} (the draft is saved in Drafts without it: id {}, {})", file.name, draft.id, draft.web_link))?;
        }
        Ok(draft)
    }

    /// Make a checked edit to a draft as Graph edits one, never sending
    /// it: its fields in one PATCH, then each attachment taken off and
    /// each file attached. When a step fails the ones before it are made,
    /// and the error says which.
    pub async fn mail_update_draft(&self, update: &DraftUpdate) -> Result<SavedDraft> {
        self.write_guard("changing a mail draft", Change::Other)?;
        let id = &update.draft_id;
        let path = format!("me/messages/{}", urlencode(id));
        let mut draft = SavedDraft { id: id.clone(), web_link: update.web_link.clone() };
        let mut done: Vec<String> = Vec::new();
        let so_far = |done: &[String]| if done.is_empty() { "nothing was changed".to_string() } else { format!("already done: {}", done.join(", ")) };
        if !update.fields.is_empty() {
            let changes = serde_json::Value::Object(update.fields.clone());
            let text = self.graph_send(reqwest::Method::PATCH, &path, GraphBody::Json(changes)).await.with_context(|| format!("updating draft {id} ({})", so_far(&done)))?;
            draft = serde_json::from_str(&text).context("parsing the updated draft")?;
            done.push(format!("{} set", update.fields.keys().cloned().collect::<Vec<_>>().join(", ")));
        }
        for attachment in &update.remove {
            self.graph_send(reqwest::Method::DELETE, &format!("{path}/attachments/{}", urlencode(attachment)), GraphBody::None)
                .await
                .with_context(|| format!("taking attachment {attachment} off draft {id}, {} ({})", draft.web_link, so_far(&done)))?;
            done.push(format!("attachment {attachment} taken off"));
        }
        for file in &update.add {
            self.attach_to_draft(id, file).await.with_context(|| format!("attaching {} to draft {id}, {} ({})", file.name, draft.web_link, so_far(&done)))?;
            done.push(format!("{} attached", file.name));
        }
        Ok(draft)
    }

    /// One file onto a draft: in one request when small, else through an
    /// upload session.
    async fn attach_to_draft(&self, draft_id: &str, file: &DraftFile) -> Result<()> {
        self.write_guard("attaching a file to a mail draft", Change::Other)?;
        let path = format!("me/messages/{}/attachments", urlencode(draft_id));
        let (is_inline, content_id) = match &file.placement {
            Placement::Attached => (false, None),
            Placement::Inline { content_id } => (true, Some(content_id.as_str())),
        };
        if file.bytes.len() <= ONE_REQUEST_MAX {
            let mut attachment = json!({
                "@odata.type": "#microsoft.graph.fileAttachment",
                "name": file.name,
                "contentType": file.content_type,
                "isInline": is_inline,
                "contentBytes": base64::engine::general_purpose::STANDARD.encode(&file.bytes),
            });
            if let Some(id) = content_id {
                attachment["contentId"] = json!(id);
            }
            self.graph_send(reqwest::Method::POST, &path, GraphBody::Json(attachment)).await?;
            return Ok(());
        }
        let mut item = json!({ "attachmentType": "file", "name": file.name, "size": file.bytes.len(), "contentType": file.content_type, "isInline": is_inline });
        if let Some(id) = content_id {
            item["contentId"] = json!(id);
        }
        let session = json!({ "AttachmentItem": item });
        let text = self.graph_send(reqwest::Method::POST, &format!("{path}/createUploadSession"), GraphBody::Json(session)).await?;
        let session: serde_json::Value = serde_json::from_str(&text).context("parsing the upload session")?;
        let Some(url) = session.get("uploadUrl").and_then(|u| u.as_str()) else {
            bail!("the upload session came without an upload url");
        };
        self.put_upload_session(url, &file.bytes, None).await?;
        Ok(())
    }

    /// The mailbox's folders, top level.
    pub async fn mail_folders(&self) -> Result<Vec<MailFolder>> {
        let text = self.graph_get_raw("me/mailFolders?$top=100&$select=id,displayName,unreadItemCount,totalItemCount").await?;
        let page: Page<MailFolder> = serde_json::from_str(&text).context("parsing mail folders")?;
        Ok(page.value)
    }

    /// A folder's newest messages (`folder` is an id or a well-known name
    /// such as `inbox`), without bodies.
    pub async fn mail_list(&self, folder: &str, top: u32, unread_only: bool) -> Result<Vec<MailMessage>> {
        let filter = if unread_only { "&$filter=isRead%20eq%20false" } else { "" };
        let path = format!("me/mailFolders/{}/messages?$top={top}&$orderby=receivedDateTime%20desc&$select={LIST_FIELDS}{filter}", urlencode(folder));
        let text = self.graph_get_raw(&path).await?;
        let page: Page<MailMessage> = serde_json::from_str(&text).context("parsing the mail listing")?;
        Ok(page.value)
    }

    /// Messages matching `query` across the mailbox, as Graph ranks them.
    pub async fn mail_search(&self, query: &str, top: u32) -> Result<Vec<MailMessage>> {
        let quoted = format!("\"{}\"", query.replace('"', ""));
        let path = format!("me/messages?$search={}&$top={top}&$select={LIST_FIELDS}", urlencode(&quoted));
        let text = self.graph_get_raw(&path).await?;
        let page: Page<MailMessage> = serde_json::from_str(&text).context("parsing the mail search")?;
        Ok(page.value)
    }

    /// One message whole, body included.
    pub async fn mail_message(&self, id: &str) -> Result<MailMessage> {
        let path = format!("me/messages/{}?$select={LIST_FIELDS},ccRecipients,body", urlencode(id));
        let text = self.graph_get_raw(&path).await?;
        serde_json::from_str(&text).context("parsing the message")
    }

    /// A message's attachments, listed (no bytes). Asked for whatever the
    /// message's `hasAttachments` says: Graph sets it false when the only
    /// attachments are inline pictures. `contentId` is a file attachment's
    /// own property, so the select names it by that type.
    pub async fn mail_attachments(&self, message_id: &str) -> Result<Vec<MailAttachment>> {
        let path = format!("me/messages/{}/attachments?$select=id,name,contentType,size,isInline,microsoft.graph.fileAttachment/contentId", urlencode(message_id));
        let text = self.graph_get_raw(&path).await?;
        let page: Page<MailAttachment> = serde_json::from_str(&text).context("parsing the attachments")?;
        Ok(page.value)
    }

    /// One attachment with its bytes.
    pub async fn mail_attachment(&self, message_id: &str, attachment_id: &str) -> Result<MailAttachment> {
        let path = format!("me/messages/{}/attachments/{}", urlencode(message_id), urlencode(attachment_id));
        let text = self.graph_get_raw(&path).await?;
        serde_json::from_str(&text).context("parsing the attachment")
    }
}

/// The body with each inline picture named where it sits: an `<img>`
/// whose `src` is `cid:<content id>` becomes `[image: <attachment name>]`
/// (`[image]` when no attachment answers to the id), so a text rendering
/// of the body says a picture is there and which attachment it is.
pub fn name_inline_pictures(html: &str, attachments: &[MailAttachment]) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(start) = rest.find("<img") {
        let Some(len) = rest[start..].find('>') else { break };
        let tag = &rest[start..start + len + 1];
        out.push_str(&rest[..start]);
        let cid = crate::util::attr_values(tag, "src").into_iter().find_map(|s| s.strip_prefix("cid:").map(str::to_string));
        match cid.and_then(|cid| attachments.iter().find(|a| a.content_id == cid)) {
            Some(a) if !a.name.is_empty() => out.push_str(&format!("[image: {}]", a.name)),
            _ => out.push_str("[image]"),
        }
        rest = &rest[start + len + 1..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_pictures_are_named_in_the_body() {
        let html = r#"<p>See:</p><img width="1033" id="_x0000_i1026" src="cid:image002.png@01DD615E.E787A6F0" style="width:10.7in"><p>and</p><img src="cid:gone@x"><img src="https://x/y.png">"#;
        let atts = vec![MailAttachment { name: "image002.png".into(), content_id: "image002.png@01DD615E.E787A6F0".into(), is_inline: true, ..Default::default() }];
        assert_eq!(name_inline_pictures(html, &atts), "<p>See:</p>[image: image002.png]<p>and</p>[image][image]");
    }

    #[test]
    fn a_graph_message_parses() {
        let text = r#"{"value":[{"id":"AAMk","subject":"Hi","from":{"emailAddress":{"name":"Julian","address":"k@x"}},"toRecipients":[{"emailAddress":{"name":"Augie","address":"a@x"}}],"receivedDateTime":"2026-10-13T15:00:00Z","isRead":false,"isDraft":true,"hasAttachments":true,"bodyPreview":"Hello","webLink":"https://outlook/x"}]}"#;
        let page: Page<MailMessage> = serde_json::from_str(text).unwrap();
        let m = &page.value[0];
        assert_eq!(m.subject, "Hi");
        assert_eq!(m.from.as_ref().unwrap().email_address.address, "k@x");
        assert_eq!(m.to_recipients[0].email_address.name, "Augie");
        assert!(m.is_draft);
        assert!(m.has_attachments && !m.is_read);
    }

    #[test]
    fn a_message_or_event_with_no_subject_does_not_hide_the_rest() {
        let text = r#"{"value":[{"id":"1","subject":null,"bodyPreview":null,"from":{"emailAddress":{"name":null,"address":"clara@larkspur.example"}}},{"id":"2","subject":"Hi"}]}"#;
        let page: Page<MailMessage> = serde_json::from_str(text).unwrap();
        assert_eq!(page.value.iter().map(|m| m.subject.as_str()).collect::<Vec<_>>(), ["", "Hi"]);
        assert_eq!(page.value[0].from.as_ref().unwrap().email_address.address, "clara@larkspur.example");
        let event: crate::api::models::GraphEvent = serde_json::from_str(r#"{"id":"1","subject":null,"bodyPreview":null}"#).unwrap();
        assert_eq!(event.id, "1");
    }

    #[test]
    fn a_plain_text_message_is_quoted_with_its_lines_and_addresses() {
        let body = |content_type: &str| MailBody { content_type: content_type.into(), content: "Hi\r\n<clara@larkspur.example>".into() };
        assert_eq!(body("text").into_html(), "<div>Hi<br>&lt;clara@larkspur.example&gt;</div>");
        assert_eq!(body("html").into_html(), "Hi\r\n<clara@larkspur.example>");
    }

    #[test]
    fn a_file_attachment_without_a_content_id_parses() {
        // A PDF attached to a sent message (seen 2026-10-27): Graph gives
        // `contentId` as null, not absent, on a file that isn't inline.
        let text = r##"{"value":[{"@odata.type":"#microsoft.graph.fileAttachment","@odata.mediaContentType":"application/pdf","id":"AAMk1","name":"Invoice-ZQZ3Q0LZ-0003.pdf","contentType":"application/pdf","size":32103,"isInline":false,"contentId":null}]}"##;
        let page: Page<MailAttachment> = serde_json::from_str(text).unwrap();
        let a = &page.value[0];
        assert_eq!(a.name, "Invoice-ZQZ3Q0LZ-0003.pdf");
        assert_eq!(a.content_id, "");
        assert!(!a.is_inline);
    }

    #[test]
    fn addresses_are_read_as_people_write_them() {
        assert_eq!(parse_address("jason@example.com").map(|a| (a.name, a.address)), Some((String::new(), "jason@example.com".into())));
        assert_eq!(parse_address(" Miles Carrington <jason@example.com> ").map(|a| (a.name, a.address)), Some(("Miles Carrington".into(), "jason@example.com".into())));
        assert_eq!(parse_address("\"Carrington, Miles\" <jason@example.com>").map(|a| a.name), Some("Carrington, Miles".into()));
        for bad in ["", "jason", "@example.com", "jason@localhost", "Miles <>", "a b@example.com"] {
            assert!(parse_address(bad).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn a_reply_body_goes_above_the_quote() {
        let draft = "<html><head><meta charset=\"utf-8\"></head><BODY dir=\"ltr\"><hr><b>From:</b> Miles</BODY></html>";
        assert_eq!(
            above_the_quote(draft, "<div>Attached.</div>"),
            "<html><head><meta charset=\"utf-8\"></head><BODY dir=\"ltr\"><div>Attached.</div><hr><b>From:</b> Miles</BODY></html>"
        );
        assert_eq!(above_the_quote("<hr>quote", "<p>Hi</p>"), "<p>Hi</p><hr>quote");
    }

    /// A reply draft as Graph stores it (seen 2026-10-27), shortened.
    const REPLY: &str = r#"<html><head><style></style></head><body dir="ltr"><p>Old text</p><p><img src="cid:shot-1"></p><hr tabindex="-1" style="display:inline-block; width:98%"><div id="divRplyFwdMsg" dir="ltr"><b>From:</b> Augie</div><div>Please see attached.</div></body></html>"#;

    #[test]
    fn an_edited_reply_keeps_its_quote() {
        assert_eq!(
            replace_above_the_quote(REPLY, "<p>New</p>"),
            r#"<html><head><style></style></head><body dir="ltr"><p>New</p><hr tabindex="-1" style="display:inline-block; width:98%"><div id="divRplyFwdMsg" dir="ltr"><b>From:</b> Augie</div><div>Please see attached.</div></body></html>"#
        );
        // Outlook on the web's marker above the rule stays with the quote.
        let owa = r#"<body><p>Old</p><div id="appendonsend"></div><hr><div id="divRplyFwdMsg">From</div></body>"#;
        assert_eq!(replace_above_the_quote(owa, "<p>New</p>"), r#"<body><p>New</p><div id="appendonsend"></div><hr><div id="divRplyFwdMsg">From</div></body>"#);
        // Nothing quoted: the body is replaced whole.
        assert_eq!(replace_above_the_quote("<html><body><p>Old</p></body></html>", "<p>New</p>"), "<p>New</p>");
    }

    fn draft(html: &str) -> MailMessage {
        MailMessage { id: "AAMkD".into(), is_draft: true, web_link: "https://outlook/d".into(), body: Some(MailBody { content_type: "html".into(), content: html.into() }), ..Default::default() }
    }

    fn picture(id: &str, content_id: &str) -> MailAttachment {
        MailAttachment { id: id.into(), name: format!("{content_id}.png"), is_inline: true, content_id: content_id.into(), ..Default::default() }
    }

    fn png(content_id: &str) -> DraftFile {
        DraftFile { name: format!("{content_id}.png"), content_type: "image/png".into(), bytes: vec![1], placement: Placement::Inline { content_id: content_id.into() } }
    }

    #[test]
    fn a_draft_edit_is_checked_against_the_draft() {
        let atts = vec![picture("att-1", "shot-1"), MailAttachment { id: "att-2".into(), name: "Receipt.pdf".into(), ..Default::default() }];
        let refused = |edit: DraftEdit, current: &MailMessage| edit.check(current, &atts).expect_err("should be refused");
        let html = |s: &str| Some(DraftBody::Html(s.into()));

        let sent = MailMessage { is_draft: false, ..draft(REPLY) };
        assert!(refused(DraftEdit { subject: Some("S".into()), ..Default::default() }, &sent).contains("is not a draft"));
        assert!(refused(DraftEdit::default(), &draft(REPLY)).contains("no change was given"));
        assert!(refused(DraftEdit { remove: vec!["att-9".into()], ..Default::default() }, &draft(REPLY)).contains("att-1 (shot-1.png), att-2 (Receipt.pdf)"));
        // A picture added must be shown, and not take an id the draft has.
        assert!(refused(DraftEdit { add: vec![png("shot-2")], ..Default::default() }, &draft(REPLY)).contains("which shows cid:shot-1"));
        assert!(refused(DraftEdit { body: html(r#"<img src="cid:shot-1">"#), add: vec![png("shot-1")], ..Default::default() }, &draft(REPLY)).contains("already has a picture"));
        // A new body's pictures must be on the draft or given.
        assert!(refused(DraftEdit { body: html(r#"<img src="cid:shot-3">"#), ..Default::default() }, &draft(REPLY)).contains("cid:shot-3"));
        // Nor may a new body drop one the draft keeps.
        assert!(refused(DraftEdit { body: html("<p>No picture</p>"), ..Default::default() }, &draft(REPLY)).contains("no longer shows the draft's picture cid:shot-1"));
        // A picture the body still shows can't be taken off.
        assert!(refused(DraftEdit { remove: vec!["att-1".into()], ..Default::default() }, &draft(REPLY)).contains("still shows shot-1.png"));

        // Replacing the picture under its id, and the text above the quote.
        let update = DraftEdit { body: html(r#"<p>New</p><img src="cid:shot-1">"#), remove: vec!["att-1".into()], add: vec![png("shot-1")], ..Default::default() }
            .check(&draft(REPLY), &atts)
            .expect("an edit");
        assert_eq!(update.remove, vec!["att-1"]);
        let body = update.fields["body"]["content"].as_str().unwrap_or_default();
        assert!(body.contains(r#"<p>New</p><img src="cid:shot-1"><hr"#) && body.contains("Please see attached.") && !body.contains("Old text"), "{body}");

        // Fields given are set (an empty cc clears it); the rest are left out.
        let update = DraftEdit { cc: Some(vec![]), subject: Some("RE: x".into()), remove: vec!["att-2".into()], ..Default::default() }.check(&draft(REPLY), &atts).expect("an edit");
        assert_eq!(serde_json::Value::Object(update.fields), json!({ "ccRecipients": [], "subject": "RE: x" }));
    }

    #[test]
    fn cid_references_are_found_whatever_the_quotes() {
        let html = r#"<p>See</p><img src="cid:shot-1" width="600"><img src='CID:shot.2@x'><img src=cid:bare>"#;
        assert_eq!(cid_references(html), vec!["shot-1", "shot.2@x", "bare"]);
        assert_eq!(cid_references(r#"<img src="cid:a"><img src="cid:a">"#), vec!["a"]);
        assert!(cid_references("<p>no pictures</p>").is_empty());
    }

    #[test]
    fn a_text_body_is_escaped_and_keeps_its_lines() {
        assert_eq!(DraftBody::Text("Hi Miles,\r\n\nA & B <both>".into()).html(), "<div>Hi Miles,<br><br>A &amp; B &lt;both&gt;</div>");
        assert_eq!(DraftBody::Html("<p>as is</p>".into()).html(), "<p>as is</p>");
    }

    #[test]
    fn a_search_is_quoted_and_encoded() {
        assert_eq!(urlencode("\"rain check\""), "%22rain%20check%22");
    }
}
