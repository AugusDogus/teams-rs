//! Asking for pictures: what each list has in view (`on_visible_rows`)
//! is wanted, from the GPUI app's image cache or else the service (each
//! kind through the teams-core call the GPUI app uses), and what comes
//! back is handed to the decoder; the poll takes what it decoded
//! ([`Teams::take_decoded_pictures`]).

use std::ops::Range;

use teams_core::api::TeamsClient;
use teams_model::{MessageVm, SideRow};

use super::{Pic, Region, Want};
use crate::state::{Pane, Teams};

/// How many rows past those in view a list's pictures are wanted for, so
/// a short scroll finds them there.
const AROUND: usize = 4;

impl Teams {
    /// Ask for `pic`: drawn from the GPUI app's cache when it has it, else
    /// fetched (once at a time, and not again soon after a failure).
    pub fn want_picture(&mut self, pic: &Pic) {
        let now = self.ui.clock.now();
        if self.m.media.want(pic, now) == Want::Fetch {
            self.fetch_picture(pic.clone());
        }
    }

    /// Fetch `pic` from the service; offline nothing goes out, and it stays
    /// asked for.
    fn fetch_picture(&mut self, pic: Pic) {
        let asked = pic.clone();
        self.svc.spawn(move |client| async move { fetch(&client, &asked).await }, move |s: &mut Teams, result, _| s.on_picture(&pic, result));
    }

    /// The service's answer for `pic`: its bytes (decoded next, off this
    /// thread), none, or why not. Whether the view changed.
    pub fn on_picture(&mut self, pic: &Pic, result: anyhow::Result<Option<Vec<u8>>>) -> bool {
        let now = self.ui.clock.now();
        self.m.media.fetched(pic, result.map_err(|e| format!("{e:#}")), now)
    }

    /// The poll's part: take the pictures the decoder finished, and fetch
    /// those it says to. Whether the view changed.
    pub fn take_decoded_pictures(&mut self) -> bool {
        let now = self.ui.clock.now();
        let (changed, fetch) = self.m.media.take_decoded(now);
        for pic in fetch {
            self.fetch_picture(pic);
        }
        changed
    }

    /// The sidebar shows rows `rows`: their people's pictures (a chat's
    /// person, or a group's two or three members) and mine in the footer
    /// are wanted, and their presence.
    pub fn on_sidebar_rows(&mut self, rows: Range<usize>) -> bool {
        let around = rows.start.saturating_sub(AROUND)..rows.end + AROUND;
        let shown: Vec<&teams_model::ChatVm> = self
            .m
            .sidebar
            .rows
            .get(around.start..around.end.min(self.m.sidebar.rows.len()))
            .unwrap_or_default()
            .iter()
            .filter_map(|r| match r {
                SideRow::Conv(c) => Some(c),
                _ => None,
            })
            .collect();
        let people: Vec<String> = shown.iter().filter_map(|c| c.user_id.clone()).collect();
        let pics: Vec<Pic> = shown.iter().flat_map(|c| crate::avatar::Face::people(c)).map(Pic::Avatar).collect();
        for pic in &pics {
            self.want_picture(pic);
        }
        self.m.media.show(Region::Sidebar, pics);
        if !self.m.me.id.is_empty() {
            let me = Pic::Avatar(self.m.me.id.clone());
            self.want_picture(&me);
            self.m.media.show(Region::Chrome, vec![me]);
        }
        self.note_visible_people(people);
        false
    }

    /// `pane`'s transcript shows rows `rows`: their senders' pictures,
    /// their pictures, a lone emoji's art and custom emoji reactions' art
    /// are wanted.
    pub(crate) fn want_message_pictures(&mut self, pane: Pane, rows: Range<usize>) {
        let Some(conv) = self.m.panes[pane.ix()].conv.as_ref() else { return };
        let messages = conv.messages();
        let around = rows.start.saturating_sub(AROUND)..(rows.end + AROUND).min(messages.len());
        let pics: Vec<Pic> = messages.get(around).unwrap_or_default().iter().flat_map(message_pictures).collect();
        for pic in &pics {
            self.want_picture(pic);
        }
        self.m.media.show(Region::Transcript(pane), pics);
    }
}

/// The pictures a message row draws.
pub fn message_pictures(m: &MessageVm) -> Vec<Pic> {
    let mut pics = Vec::new();
    if !m.from_me
        && let Some(id) = &m.sender_id
    {
        pics.push(Pic::Avatar(id.clone()));
    }
    pics.extend(m.images.iter().filter_map(Pic::of_image));
    if let Some(key) = &m.standalone_emoji {
        pics.push(Pic::Emoji(key.clone()));
    }
    pics.extend(m.reactions.iter().filter(|(key, ..)| key.contains(';')).map(|(key, ..)| Pic::CustomEmoji(key.clone())));
    pics
}

/// `pic` from the service, as the GPUI app fetches each kind: `Ok(None)`
/// when the service has none.
async fn fetch(client: &TeamsClient, pic: &Pic) -> anyhow::Result<Option<Vec<u8>>> {
    match pic {
        Pic::Avatar(uid) => client.fetch_avatar(uid).await,
        Pic::Message(oid) => client.fetch_object_image(oid).await,
        Pic::FullMessage(oid) => client.fetch_object_image_fullsize(oid).await,
        // Only a web address over TLS: a message names it, so nothing else
        // (a local path, another scheme) is followed.
        Pic::Remote(url) if url.starts_with("https://") => client.fetch_public(url).await.map(Some),
        Pic::Remote(_) => Ok(None),
        Pic::Emoji(key) => client.fetch_public(&teams_model::html::emoticon_asset_url(key, "40_f")).await.map(Some),
        Pic::CustomEmoji(key) => match key.split_once(';') {
            Some((_, document)) => client.fetch_custom_emoji_image(document).await,
            None => Ok(None),
        },
    }
}
