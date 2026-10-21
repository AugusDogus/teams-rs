//! Mail, read through Graph: the listing of a folder, one message whole,
//! a search, and an attachment's bytes. Reads only: the Graph token
//! carries Mail.Read and Mail.ReadWrite but no Mail.Send, and sending
//! was left out on purpose (2026-10-13).

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use super::client::TeamsClient;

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

/// An attachment's listing (`content_bytes` only on a single fetch).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MailAttachment {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub content_type: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub is_inline: bool,
    /// What the body's `cid:` picture references name, on a file
    /// attachment (an inline picture's).
    #[serde(default)]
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

impl TeamsClient {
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
    fn a_search_is_quoted_and_encoded() {
        assert_eq!(urlencode("\"rain check\""), "%22rain%20check%22");
    }
}
