//! Mail through Graph: the listing of a folder, one message whole, a
//! search, an attachment's bytes, and drafts. A draft is saved to the
//! Drafts folder and never sent: nothing here sends (the Graph token
//! carries Mail.ReadWrite but no Mail.Send, and sending was left out on
//! purpose, 2026-10-13); the user sends it from Outlook.

use anyhow::{bail, Context, Result};
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::client::{GraphBody, TeamsClient};

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MailAddress {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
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

/// A message as Graph lists or returns it; `body` only when asked for.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MailMessage {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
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
    #[serde(default)]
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
fn null_as_default<'de, D, T>(d: D) -> Result<T, D::Error>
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
struct Page<T> {
    #[serde(default)]
    value: Vec<T>,
}

const LIST_FIELDS: &str = "id,subject,from,toRecipients,receivedDateTime,isRead,isDraft,hasAttachments,bodyPreview,webLink";

fn urlencode(s: &str) -> String {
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

/// `body` above what a reply's draft already holds (the quoted original,
/// as Graph wrote it): just inside its `<body>`, else at its start.
fn above_the_quote(draft_html: &str, body: &str) -> String {
    let lower = draft_html.to_ascii_lowercase();
    let at = lower.find("<body").and_then(|i| lower[i..].find('>').map(|j| i + j + 1)).unwrap_or(0);
    format!("{}{body}{}", &draft_html[..at], &draft_html[at..])
}

fn recipients(addresses: &[MailAddress]) -> serde_json::Value {
    json!(addresses.iter().map(|a| json!({ "emailAddress": { "name": a.name, "address": a.address } })).collect::<Vec<_>>())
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
                let quoted = reply.body.map(|b| b.content).unwrap_or_default();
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

    /// One file onto a draft: in one request when small, else through an
    /// upload session.
    async fn attach_to_draft(&self, draft_id: &str, file: &DraftFile) -> Result<()> {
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
