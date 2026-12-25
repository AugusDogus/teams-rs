//! A message going out, apart from any UI: what is sent (the HTML with
//! its picture slots, the pictures, files and mentions), how it goes (a
//! draft group made first, files shared through OneDrive, the first link's
//! preview, the pictures uploaded into their slots, the official client's
//! properties), the row shown for it until the service's copy lands, and
//! when that row goes. An edit goes the same way to `edit_message`.

use std::sync::atomic::AtomicU64;
use std::sync::{Arc, OnceLock};

use anyhow::{Context as _, Result};

use crate::api::TeamsClient;
use crate::composer::image_slot;
use crate::html::{ams_image_tag, ams_object_id, attr, process_message_html, PICTURE_MARK};
use crate::types::{MessageVm, MsgImage, PENDING_ID};
use crate::util::{composed_hrefs, file_property_entry, link_property_entry, short_time, split_reply, FileCard};

/// A conversation id that is a group not made yet: `draft:` and the
/// others' object ids, the thread made with its first message.
pub const DRAFT_PREFIX: &str = "draft:";

/// The others in a draft group, when `conv_id` is one.
pub fn draft_members(conv_id: &str) -> Option<Vec<String>> {
    conv_id.strip_prefix(DRAFT_PREFIX).map(|rest| rest.split(',').filter(|s| !s.is_empty()).map(String::from).collect())
}

/// An image as it goes out: `(bytes, file name, dimensions)`.
pub type OutgoingImage = (Vec<u8>, String, Option<(f32, f32)>);

/// A file as it goes out to OneDrive: `(bytes, file name)`, and where its
/// upload counts the bytes landed so far, for a card that shows it.
pub type OutgoingFile = (Vec<u8>, String, Option<Arc<AtomicU64>>);

/// A retry after an upload or message failure must reuse the group
/// created on the first attempt. Both copies of Outgoing share the id.
pub struct NewGroup {
    members: Vec<String>,
    topic: Option<String>,
    created: OnceLock<String>,
}

impl NewGroup {
    pub fn for_chat(id: &str, me: &str, topic: Option<String>) -> Option<Arc<Self>> {
        let mut members = draft_members(id)?;
        members.insert(0, me.to_owned());
        Some(Arc::new(Self { members, topic, created: OnceLock::new() }))
    }

    async fn open(&self, client: &TeamsClient) -> Result<String> {
        if let Some(id) = self.created.get() {
            return Ok(id.clone());
        }
        let id = client.create_named_group_chat(&self.members, self.topic.as_deref()).await.context("making the group")?;
        Ok(self.created.get_or_init(|| id).clone())
    }
}

/// A message going out, whole: what is sent, and what a Retry sends again
/// when it failed.
#[derive(Clone)]
pub struct Outgoing {
    pub conv_id: String,
    pub group: Option<Arc<NewGroup>>,
    /// The body, each picture's token a slot ([`image_slot`]) for its tag.
    pub html: String,
    pub images: Vec<OutgoingImage>,
    /// `(bytes, file name)` of files for OneDrive.
    pub files: Vec<(Vec<u8>, String)>,
    /// The message shown as pending for this send.
    pub pending_id: String,
    /// The `mentions` property, when people were mentioned.
    pub mentions: Option<String>,
}

/// The properties the official client sends with every message (the
/// 2026-10-27 capture), with the mentions filled in.
pub fn message_properties(mentions: Option<String>) -> serde_json::Map<String, serde_json::Value> {
    use serde_json::Value::{Null, String as Str};
    let mut properties: serde_json::Map<String, serde_json::Value> = [
        ("importance", Str(String::new())),
        ("subject", Str(String::new())),
        ("title", Str(String::new())),
        ("cards", Str("[]".into())),
        ("links", Str("[]".into())),
        ("mentions", Str("[]".into())),
        ("onbehalfof", Null),
        ("files", Str("[]".into())),
        ("policyViolation", Null),
        ("formatVariant", Str("TEAMS".into())),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v))
    .collect();
    if let Some(m) = mentions {
        properties.insert("mentions".into(), Str(m));
    }
    properties
}

/// Send a composed message as the official client does: a draft group is made first; files go to my OneDrive's chat folder,
/// each shared to the organisation, and ride along as file cards; the
/// first link gets its preview; each picture is uploaded into the slot its
/// token left, or after the text when its token was taken out. The
/// conversation it went to (a draft group's new thread).
pub struct Delivered {
    pub conversation: String,
    pub message: Option<String>,
}

pub async fn deliver(client: &TeamsClient, group: Option<Arc<NewGroup>>, conv_id: String, html: String, images: Vec<OutgoingImage>, files: Vec<OutgoingFile>, mentions: Option<String>) -> Result<Delivered> {
    let conv_id = match group {
        Some(group) => group.open(client).await?,
        None => conv_id,
    };
    let mut properties = message_properties(mentions);
    if !files.is_empty() {
        let (_, site) = client.my_drive().await?;
        let mut entries = Vec::new();
        for (bytes, name, done) in files {
            let uploaded = client.upload_chat_file(&name, bytes, done).await?;
            let (share_url, share_id) = client.create_org_link(&uploaded.id).await?;
            entries.push(file_property_entry(&uploaded, &site, &share_url, &share_id));
        }
        properties.insert("files".into(), serde_json::Value::String(serde_json::Value::Array(entries).to_string()));
    }
    // The first link's preview, as the official client attaches it when a
    // URL is composed; a page that won't describe itself just goes without.
    if let Some(url) = composed_hrefs(&html).into_iter().next() {
        match client.url_info(&url).await {
            Ok((title, description, thumbnail)) if !title.is_empty() => {
                let entry = link_property_entry(0, &url, &title, &description, &thumbnail);
                properties.insert("links".into(), serde_json::Value::String(serde_json::Value::Array(vec![entry]).to_string()));
            }
            Ok(_) => {}
            Err(e) => log::debug!("no link preview for {url}: {e:#}"),
        }
    }
    let properties = serde_json::Value::Object(properties);
    // A message that is only files still needs a body.
    let html = if html.is_empty() && images.is_empty() { "<p></p>".to_string() } else { html };
    let mut html = html;
    let mut ids = Vec::new();
    for (n, (bytes, name, dims)) in images.into_iter().enumerate() {
        let id = upload_into_slot(client, &conv_id, &mut html, n, bytes, &name, dims).await?;
        ids.push(id);
    }
    let (conv_id, message) = client.post_message(&conv_id, &html, properties, &ids).await?;
    Ok(Delivered { conversation: conv_id, message })
}

/// Edit our message `edit_id` of `conv_id` to `html`: the pictures it kept
/// (`kept`, their tags) go back in their slots as they were, the staged
/// ones are uploaded into theirs, after them in number, or follow the text
/// when their token was taken out.
pub async fn deliver_edit(client: &TeamsClient, conv_id: &str, edit_id: &str, html: String, properties: serde_json::Value, kept: Vec<String>, staged: Vec<OutgoingImage>) -> Result<()> {
    let mut html = html;
    let mut ids: Vec<String> = Vec::new();
    for (k, tag) in kept.iter().enumerate() {
        let slot = image_slot(k);
        if html.contains(&slot) {
            html = html.replacen(&slot, tag, 1);
            ids.extend(attr(tag, "src").as_deref().and_then(ams_object_id));
        }
    }
    for (n, (bytes, name, dims)) in staged.into_iter().enumerate() {
        let id = upload_into_slot(client, conv_id, &mut html, kept.len() + n, bytes, &name, dims).await?;
        ids.push(id);
    }
    client.edit_message(conv_id, edit_id, &html, properties, &ids).await
}

/// Upload picture `bytes` (`name`) for `conv_id` and put its tag in slot
/// `n` of `html`, or after the text when the slot isn't there; its id.
async fn upload_into_slot(client: &TeamsClient, conv_id: &str, html: &mut String, n: usize, bytes: Vec<u8>, name: &str, dims: Option<(f32, f32)>) -> Result<String> {
    let ext = name.rsplit('.').next().unwrap_or("png").to_ascii_lowercase();
    let id = client.upload_image(conv_id, name, bytes).await?;
    let tag = ams_image_tag(&id, &ext, dims);
    let slot = image_slot(n);
    if html.contains(&slot) {
        *html = html.replacen(&slot, &tag, 1);
    } else {
        html.push_str(&format!("<p>{tag}</p>"));
    }
    Ok(id)
}

/// The id of the row shown for a message sent at `ms` (unix ms).
pub fn pending_id(ms: i64) -> String {
    format!("{PENDING_ID}{ms}")
}

/// The id a pending message's `n`th picture is kept under.
pub fn pending_image_id(pending_id: &str, n: usize) -> String {
    format!("{pending_id}-img{n}")
}

/// The row for a message just sent, shown until the service's copy lands:
/// ours (`me`, `(object id, name)`), sent `now`, with `html` (its pictures'
/// slots) made what the transcript draws, a picture at each slot in the
/// order they come, then those with no slot; `images` are the pictures'
/// dimensions, by number. Each picture's id is [`pending_image_id`].
pub fn pending_message(pending_id: &str, me: (&str, &str), now: chrono::DateTime<chrono::Utc>, html: &str, images: &[Option<(f32, f32)>], files: &[String]) -> MessageVm {
    let mut html = html.to_string();
    let mut order: Vec<(usize, usize)> = (0..images.len()).filter_map(|n| html.find(&image_slot(n)).map(|at| (at, n))).collect();
    order.sort();
    let mut order: Vec<usize> = order.into_iter().map(|(_, n)| n).collect();
    for n in &order {
        html = html.replacen(&image_slot(*n), PICTURE_MARK, 1);
    }
    let unplaced: Vec<usize> = (0..images.len()).filter(|n| !order.contains(n)).collect();
    order.extend(unplaced);
    let (body, mut vm_images) = process_message_html(&html);
    let (body, reply) = split_reply(&body);
    for n in order {
        let dims = images[n];
        vm_images.push(MsgImage { id: pending_image_id(pending_id, n), w: dims.map(|d| d.0), h: dims.map(|d| d.1), url: None });
    }
    let iso = now.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    MessageVm {
        id: pending_id.to_string(),
        sender: me.1.to_string(),
        sender_id: Some(me.0.to_string()),
        sender_mri: Some(format!("8:orgid:{}", me.0)),
        html: body,
        time: short_time(&iso),
        iso,
        from_me: true,
        reactions: Vec::new(),
        reaction_users: Default::default(),
        images: vm_images,
        links: Vec::new(),
        links_raw: None,
        files: files
            .iter()
            .map(|name| FileCard { name: name.clone(), ext: name.rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_default(), url: String::new() })
            .collect(),
        forwarded: None,
        recording: None,
        thread_root: None,
        only_emoji: Vec::new(),
        mentions: Vec::new(),
        kept_properties: Default::default(),
        forced_colors: Vec::new(),
        sent_after: 0,
        reply,
        call_event: None,
        member_event: None,
        subject: None,
        pending: true,
    }
}

/// Drop the pending rows the service has since answered for. A row is
/// answered by a message of ours later than the newest the service had
/// when it was sent (`sent_after`), one message a row: a second message
/// sent before the first one's copy lands waits for a copy of its own.
/// (By the clock, a row was taken for answered by any message of ours from
/// the minute before it, so the second of two sent under a minute apart
/// left the transcript on the first refresh without it.)
pub fn settle_pending(messages: &mut Vec<MessageVm>) {
    if !messages.iter().any(|m| m.pending) {
        return;
    }
    let mut own: Vec<i64> = messages.iter().filter(|m| m.from_me && !m.pending).filter_map(|m| m.id.parse::<i64>().ok()).collect();
    own.sort_unstable();
    let (mut answered, mut newest) = (Vec::new(), 0);
    for m in messages.iter().filter(|m| m.pending) {
        let after = m.sent_after.max(newest);
        if let Some(copy) = own.iter().find(|own| **own > after) {
            newest = *copy;
            answered.push(m.id.clone());
        }
    }
    messages.retain(|m| !answered.contains(&m.id));
    // The copies taken answer no row still waiting.
    for m in messages.iter_mut().filter(|m| m.pending) {
        m.sent_after = m.sent_after.max(newest);
    }
}

/// A copy of a message of ours has come from the service as `copy` (its
/// id), ahead of the page that would settle it: the pending row it
/// answers is taken out, the oldest sent before it, so the copy stands in
/// its place and the message is never shown twice. `keep` is a row the
/// service has no copy of (a send that failed).
pub fn take_answered(messages: &mut Vec<MessageVm>, copy: i64, keep: Option<&str>) -> Option<MessageVm> {
    let at = messages.iter().position(|m| m.pending && keep != Some(m.id.as_str()) && m.sent_after < copy)?;
    let row = messages.remove(at);
    for m in messages.iter_mut().filter(|m| m.pending) {
        m.sent_after = m.sent_after.max(copy);
    }
    Some(row)
}

/// The newest message of ours the service has given, for a pending row's
/// `sent_after` (0 with none).
pub fn newest_own(messages: &[MessageVm]) -> i64 {
    messages.iter().filter(|m| m.from_me && !m.pending).filter_map(|m| m.id.parse::<i64>().ok()).max().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> chrono::DateTime<chrono::Utc> {
        chrono::DateTime::parse_from_rfc3339("2026-10-30T12:00:00Z").map(|t| t.with_timezone(&chrono::Utc)).unwrap_or_default()
    }

    #[test]
    fn a_pending_row_is_ours_with_its_pictures_in_slot_order_then_the_rest() {
        let html = format!("<p>two {} one {}</p>", image_slot(1), image_slot(0));
        let m = pending_message("pending-5", ("fx-me", "Theo"), now(), &html, &[Some((10., 20.)), None, Some((1., 1.))], &["notes.txt".to_string()]);
        assert!(m.pending && m.from_me);
        assert_eq!((m.sender.as_str(), m.sender_id.as_deref()), ("Theo", Some("fx-me")));
        let ids: Vec<&str> = m.images.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids, vec!["pending-5-img1", "pending-5-img0", "pending-5-img2"]);
        assert_eq!((m.images[1].w, m.images[1].h), (Some(10.), Some(20.)));
        assert_eq!(m.files[0].ext, "txt");
        assert!(!m.html.contains('\u{FFFC}'));
    }

    #[test]
    fn a_bots_message_is_not_quoted_as_ours() {
        let mut m = pending_message("pending-1", ("fx-me", "Theo"), chrono::Utc::now(), "<p>Build passed</p>", &[], &[]);
        (m.from_me, m.sender_id, m.sender) = (false, None, "Larkspur Studio".into());
        for named in [Some("28:fx-studio"), None] {
            m.sender_mri = named.map(str::to_owned);
            assert_eq!(crate::composer::ReplyTo::to(&m, ("fx-me", "Theo")).mri, named.unwrap_or_default());
        }
    }

    #[test]
    fn a_quote_of_a_message_with_no_words_is_never_empty() {
        use crate::composer::ReplyTo;
        // Words: the words. Pictures alone: the official client's camera.
        // Files alone: the file's name.
        let words = pending_message("pending-1", ("me", "Me"), now(), "<p>the plan</p>", &[], &[]);
        assert_eq!(ReplyTo::preview_of(&words), "the plan");
        let picture = pending_message("pending-2", ("me", "Me"), now(), "", &[Some((60.0, 40.0))], &[]);
        assert_eq!(ReplyTo::preview_of(&picture), "\u{1F4F7}");
        let file = pending_message("pending-3", ("me", "Me"), now(), "", &[], &["notes.txt".to_owned()]);
        assert_eq!(ReplyTo::preview_of(&file), "notes.txt");
        let reply = ReplyTo::to(&picture, ("me", "Me"));
        assert!(reply.quote("<p>yes</p>").contains("<p itemprop=\"preview\">\u{1F4F7}</p>"));
    }

    #[test]
    fn a_reply_shows_its_card_on_the_pending_row() {
        let reply = crate::composer::ReplyTo { id: "1".into(), author: "Lila".into(), mri: "8:orgid:a".into(), preview: "the plan".into() };
        let m = pending_message("pending-1", ("me", "Me"), now(), &reply.quote("<p>yes</p>"), &[], &[]);
        assert_eq!(m.reply.as_ref().map(|r| (r.author.as_str(), r.preview.as_str())), Some(("Lila", "the plan")));
        assert!(!m.html.contains("blockquote"));
    }

    fn row(id: &str, mine: bool, pending: bool, sent_after: i64) -> MessageVm {
        let mut m = pending_message(id, ("me", "Me"), now(), "<p>x</p>", &[], &[]);
        m.from_me = mine;
        m.pending = pending;
        m.sent_after = sent_after;
        m
    }

    fn ids(messages: &[MessageVm]) -> Vec<&str> {
        messages.iter().map(|m| m.id.as_str()).collect()
    }

    #[test]
    fn pending_rows_go_once_the_service_has_a_newer_message_of_ours() {
        // One copy answers one row: the second waits for its own.
        let mut messages = vec![row("1000", true, false, 0), row("pending-900", true, true, 0), row("pending-950", true, true, 0)];
        settle_pending(&mut messages);
        assert_eq!(ids(&messages), vec!["1000", "pending-950"]);
        // Settled again with nothing new, the copy is not taken twice.
        settle_pending(&mut messages);
        assert_eq!(ids(&messages), vec!["1000", "pending-950"]);
        messages.insert(1, row("1100", true, false, 0));
        settle_pending(&mut messages);
        assert_eq!(ids(&messages), vec!["1000", "1100"]);
        // A message of ours the service had before the send is no answer.
        let mut older = vec![row("1000", true, false, 0), row("pending-2000", true, true, 1000)];
        settle_pending(&mut older);
        assert_eq!(older.len(), 2);
        // Nothing of ours from the service yet: every pending row stays.
        let mut theirs = vec![row("1000", false, false, 0), row("pending-900", true, true, 0)];
        settle_pending(&mut theirs);
        assert_eq!(theirs.len(), 2);
        // Malformed own ids are skipped and i64::MAX settles a waiting row.
        let max = i64::MAX.to_string();
        let mut edge = vec![row("bad-own", true, false, 0), row("pending-1", true, true, 1000), row(&max, true, false, 0)];
        settle_pending(&mut edge);
        assert_eq!(ids(&edge), vec!["bad-own", max.as_str()]);
    }

    #[test]
    fn a_pushed_copy_takes_the_oldest_pending_row_it_can_answer() {
        let mut messages = vec![row("1000", true, false, 0), row("pending-1", true, true, 1000), row("pending-2", true, true, 1000)];
        assert_eq!(newest_own(&messages), 1000);
        // An edit of an older message of ours answers nothing.
        assert!(take_answered(&mut messages, 1000, None).is_none());
        // A failed row is kept: the copy answers the next one.
        assert_eq!(take_answered(&mut messages, 1500, Some("pending-1")).map(|m| m.id), Some("pending-2".to_owned()));
        assert_eq!(ids(&messages), vec!["1000", "pending-1"]);
        // And that copy answers no other row afterwards.
        assert!(take_answered(&mut messages, 1500, None).is_none());
        assert_eq!(take_answered(&mut messages, 1600, None).map(|m| m.id), Some("pending-1".to_owned()));
    }

    #[test]
    fn every_message_carries_the_official_properties() {
        let p = message_properties(Some("[{\"itemid\":0}]".into()));
        assert_eq!(p.get("formatVariant").and_then(|v| v.as_str()), Some("TEAMS"));
        assert_eq!(p.get("mentions").and_then(|v| v.as_str()), Some("[{\"itemid\":0}]"));
        assert_eq!(p.len(), 10);
    }

    #[test]
    fn a_draft_group_names_the_others() {
        assert_eq!(draft_members("draft:a,b,"), Some(vec!["a".to_string(), "b".to_string()]));
        assert_eq!(draft_members("19:x@thread.v2"), None);
    }
}
