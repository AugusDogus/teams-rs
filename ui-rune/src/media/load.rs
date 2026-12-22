//! Asking for pictures: what each list has in view (`on_visible_rows`)
//! is wanted, from the GPUI app's image cache or else the service (each
//! kind through the teams-core call the GPUI app uses), and what comes
//! back is handed to the decoder; the poll takes what it decoded
//! ([`Teams::take_decoded_pictures`]).

use std::ops::Range;

use teams_core::api::TeamsClient;
use teams_core::api::models::Emoticon;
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
        if self.m.write().media.want(pic, now) == Want::Fetch {
            let bundled = match pic {
                Pic::Reaction(key) => crate::reactions::bundled(key),
                _ => None,
            };
            match bundled {
                Some(png) => {
                    self.m.write().media.fetched(pic, Ok(Some(png.to_vec())), now);
                }
                None => self.fetch_picture(pic.clone()),
            }
        }
    }

    /// Fetch `pic` from the service; offline nothing goes out, and it stays
    /// asked for.
    fn fetch_picture(&mut self, pic: Pic) {
        #[cfg(target_arch = "wasm32")]
        if !self.svc.online() {
            let bundled = match &pic {
                Pic::Avatar(id) => crate::web::workspace::avatar(id),
                Pic::Remote(url) => crate::web::gifs::bytes(url),
                Pic::RecordingThumb(id) => crate::recordings::RecordingsUi::cover(id),
                _ => crate::web::workspace::bundled_emoji(&pic),
            };
            if let Some(bytes) = bundled {
                let now = self.ui.clock.now();
                self.m.write().media.fetched(&pic, Ok(Some(bytes.to_vec())), now);
                return;
            }
            let mut model = self.m.write();
            let model = &mut *model;
            if let Some((size, rgba)) = crate::web::emoji::pixels(&pic, &model.emoji) {
                let media = &mut model.media;
                if let Some(entry) = media.entries.get_mut(&pic) {
                    let image = media.cache.rgba(size, size, rgba);
                    entry.slot = super::Slot::Decoding { image, from: super::Origin::Service, stale: None };
                    media.decoding.push(pic);
                }
            }
            return;
        }
        let asked = pic.clone();
        self.svc.spawn(move |client| async move { fetch(&client, &asked).await }, move |s: &mut Teams, result, _| s.on_picture(&pic, result));
    }

    /// The service's answer for `pic`: its bytes (decoded next, off this
    /// thread), none, or why not. Whether the view changed.
    pub fn on_picture(&mut self, pic: &Pic, result: anyhow::Result<Option<Vec<u8>>>) -> bool {
        if let Ok(Some(bytes)) = &result {
            self.keep_picture(pic, bytes);
        }
        let now = self.ui.clock.now();
        self.m.write().media.fetched(pic, result.map_err(|e| format!("{e:#}")), now)
    }

    /// The poll's part: take the pictures the decoder finished, and fetch
    /// those it says to. Whether a frame is needed. The model is lent to
    /// change only when there is something to take, so a poll's own
    /// change isn't the other window's to draw.
    pub fn take_decoded_pictures(&mut self) -> bool {
        if !self.m.read().media.has_decoded() {
            return false;
        }
        let now = self.ui.clock.now();
        let (changed, fetch) = self.m.write().media.take_decoded(now);
        for pic in fetch {
            self.fetch_picture(pic);
        }
        changed
    }

    /// The poll's last part for pictures: the PNGs made for Copy image go
    /// on the clipboard, and the animations in view play, the frame timer
    /// armed for the next frame due. Only while one of the app's windows
    /// has the keyboard focus and motion isn't reduced do they move, as
    /// gpui's.
    pub fn play_media(&mut self, tx: &mut rune::Tx) {
        let copies = if self.m.read().media.has_copies() { self.m.write().media.take_copies() } else { Vec::new() };
        for copied in copies {
            log::info!("copy of picture {} made", copied.oid);
            self.on_png_for_copy(copied.full, copied.result, tx);
        }
        let now = self.ui.clock.now();
        let playing = self.any_window_focused() && !self.m.read().media.reduced_motion();
        let animate_media = self.m.read().prefs.animate_media;
        self.poll_local_emoji(now, playing && animate_media, tx);
        // Their frames go to their pixels, which no view reads again.
        let due = {
            let mut m = self.m.write_here();
            m.media.anims.advance(now, playing, animate_media).filter(|due| m.media.anims.arm(*due, now))
        };
        if let Some(due) = due {
            self.ui.timers.arm(due, crate::timers::Timer::AnimFrame);
        }
    }

    /// The sidebar shows rows `rows`: their people's pictures (a chat's
    /// person, or a group's two or three members) and mine in the footer
    /// are wanted, and their presence.
    pub fn on_sidebar_rows(&mut self, rows: Range<usize>) -> bool {
        let around = rows.start.saturating_sub(AROUND)..rows.end + AROUND;
        self.ui.shell.sidebar_rows = rows;
        let (people, pics) = {
            let m = self.m.read();
            let shown: Vec<&teams_model::ChatVm> = m
                .sidebar
                .rows
                .get(around.start..around.end.min(m.sidebar.rows.len()))
                .unwrap_or_default()
                .iter()
                .filter_map(|r| match r {
                    SideRow::Conv(c) => Some(c),
                    // A drafted chat's row draws the chat's own face.
                    SideRow::Draft(draft) => draft.chat.as_ref().filter(|c| !teams_model::is_channel(&c.id)),
                    _ => None,
                })
                .collect();
            let people: Vec<String> = shown.iter().filter_map(|c| c.user_id.clone()).collect();
            let pics: Vec<Pic> = shown.iter().flat_map(|c| crate::avatar::Face::people(c)).map(Pic::Avatar)
                .chain(shown.iter().filter_map(|c| m.sidebar.bot_icon(c))).collect();
            (people, pics)
        };
        for pic in &pics {
            self.want_picture(pic);
        }
        self.m.write().media.show(Region::Sidebar, pics);
        if !self.m.read().me.id.is_empty() {
            let me = Pic::Avatar(self.m.read().me.id.clone());
            self.want_picture(&me);
            self.m.write().media.show(Region::Chrome, vec![me]);
        }
        self.note_visible_people(people);
        false
    }

    /// `pane`'s transcript shows rows `rows`: their senders' pictures,
    /// their pictures, a lone emoji's art (and its animated strip), the art
    /// of the emoji in their text, reactions' art and link previews'
    /// pictures are wanted, for the rows around too, and the art of the
    /// reactions a message's hover bar and menu offer (the classic six's
    /// bundled, which the GPUI app has from the start); the animations of
    /// the rows in view play while the transcript is drawn.
    pub(crate) fn want_message_pictures(&mut self, pane: Pane, rows: Range<usize>) {
        self.ui.transcript.rows[pane.ix()] = rows.clone();
        let drawn = self.transcript_drawn(pane);
        let playing = if drawn { self.transcript_animations(pane) } else { Vec::new() };
        self.ui.transcript.playing[pane.ix()] = drawn;
        let (pics, strips) = {
            let m = self.m.read();
            let Some(conv) = m.panes[pane.ix()].conv.as_ref() else { return };
            let messages = conv.messages();
            let around = rows.start.saturating_sub(AROUND)..(rows.end + AROUND).min(messages.len());
            let near = messages.get(around).unwrap_or_default();
            let mut pics: Vec<Pic> = near.iter().flat_map(|msg| message_pictures(msg, &m.emoji.custom)).collect();
            // The faces in a post's footer: who answered it.
            pics.extend(near.iter().filter_map(|msg| conv.threads.get(&msg.id)).flat_map(|replies| crate::transcript::repliers(replies, &m.me)).map(|(_, id)| Pic::Avatar(id)));
            let strips = pics.iter().filter(|pic| matches!(pic, Pic::Emoji(_) | Pic::EmojiFrame(_))).cloned().collect::<Vec<_>>();
            (pics, strips)
        };
        for pic in &pics {
            self.want_picture(pic);
        }
        self.m.write().media.show(Region::Transcript(pane), pics);
        self.want_quick_reactions();
        for pic in &strips {
            self.want_strip(pic);
        }
        self.m.write().media.show_animations(Region::Transcript(pane), playing);
    }

    /// The animations of the rows `pane`'s list last showed.
    pub(crate) fn transcript_animations(&self, pane: Pane) -> Vec<Pic> {
        let m = self.m.read();
        let Some(conv) = m.panes[pane.ix()].conv.as_ref() else { return Vec::new() };
        let messages = conv.messages();
        let rows = &self.ui.transcript.rows[pane.ix()];
        let shown = rows.start.min(messages.len())..rows.end.min(messages.len());
        messages.get(shown).unwrap_or_default().iter().flat_map(|msg| message_animations(msg, &m.emoji.custom)).collect()
    }

    /// The poll's part: a pane's animations play while its transcript is
    /// drawn and stop while it isn't (under the channel's Files tab, under
    /// a thread taking the whole area, closed, or behind another view), so
    /// nothing wakes the window for frames nobody sees; its list stays
    /// where it was, and back in sight the rows it last showed play again.
    /// Whether any pane's changed.
    pub(crate) fn sync_transcript_animations(&mut self) -> bool {
        let mut changed = false;
        for pane in Pane::ALL {
            let drawn = self.transcript_drawn(pane);
            if self.ui.transcript.playing[pane.ix()] == drawn {
                continue;
            }
            self.ui.transcript.playing[pane.ix()] = drawn;
            // A call's chat gone to the other window plays there: that
            // window says what of it plays.
            if !drawn && pane == Pane::Meeting && self.call_chat_open() && !self.call_drawn_here() {
                continue;
            }
            let playing = if drawn { self.transcript_animations(pane) } else { Vec::new() };
            self.m.write().media.show_animations(Region::Transcript(pane), playing);
            // The box under it plays with it.
            self.show_box_animations(pane);
            changed = true;
        }
        changed
    }

    /// An emoji's animation is wanted (a lone emoji's, one's in the
    /// composer), asked for the first time only: the GIF the GPUI app keeps
    /// of it, as its `fetch_emoji_anim` reads it first, else its strip.
    pub(crate) fn want_strip(&mut self, pic: &Pic) {
        if !self.m.write().media.anims.want_strip(pic) {
            return;
        }
        let dark = crate::look::Look::current().theme.is_dark;
        let kept = match pic {
            Pic::Emoji(key) => self.m.read().media.kept_emoji_animation(key, dark),
            _ => None,
        };
        match kept {
            Some(gif) => self.m.write().media.offer_kept_animation(pic, gif),
            None => self.fetch_strip(pic.clone()),
        }
    }

    /// Fetch an emoji's animated strip (the CDN's `40_anim_f`, public);
    /// offline nothing goes out, and it stays still. The live copy keeps
    /// it as the GPUI app does, a GIF on the canvas, made off this thread.
    fn fetch_strip(&mut self, pic: Pic) {
        let url = match &pic {
            Pic::Emoji(key) => Some(teams_model::html::emoticon_asset_url(key, "40_anim_f")),
            Pic::EmojiFrame(url) if url.starts_with(super::EMOJI_CDN) => teams_model::html::emoticon_anim_url(url),
            _ => None,
        };
        let Some(url) = url else { return };
        let look = crate::look::Look::current();
        let kept = (matches!(pic, Pic::Emoji(_)) && self.keeps_fetched()).then(|| (look.theme.is_dark, matte(look.theme.canvas)));
        self.svc.spawn(
            move |client| async move {
                let strip = client.fetch_public(&url).await?;
                let gif = kept.and_then(|(dark, matte)| match super::keep::emoji_strip_to_gif(&strip, matte) {
                    Ok(gif) => Some((dark, gif)),
                    Err(e) => {
                        log::warn!("an emoji's animation not kept: {e:#}");
                        None
                    }
                });
                anyhow::Ok((strip, gif))
            },
            move |s: &mut Teams, result, _| {
                let strip = result.map(|(strip, gif)| {
                    if let (Pic::Emoji(key), Some((dark, gif))) = (&pic, gif) {
                        s.keep_emoji_animation(key, dark, &gif);
                    }
                    strip
                });
                s.m.write().media.strip_fetched(&pic, strip.map_err(|e| format!("{e:#}")));
                false
            },
        );
    }
}

/// A colour as the 8-bit RGB a GIF's matte takes.
fn matte(c: teams_model::theme::Rgba) -> [u8; 3] {
    [c.r, c.g, c.b].map(|v| (v.clamp(0.0, 1.0) * 255.0) as u8)
}

/// What of a message row may animate: its pictures from elsewhere (a GIF
/// or WebP, known once its bytes come), a lone emoji's strip, and the
/// custom emoji in its text (a GIF, known once its file is read), by
/// their keys in the tenant's `custom` emoji.
pub fn message_animations(m: &MessageVm, custom: &[Emoticon]) -> Vec<Pic> {
    let mut pics: Vec<Pic> = m.images.iter().filter(|im| im.url.is_some()).filter_map(Pic::of_image).collect();
    if m.only_emoji.is_empty() {
        pics.extend(crate::html_view::parse::emoji_in(&m.html).iter().filter_map(|art| crate::html_view::emoji::pic_of(art, custom)).filter(|pic| matches!(pic, Pic::EmojiFrame(_)) || pic.is_custom_emoji()));
    } else {
        pics.extend(m.only_emoji.iter().cloned().map(Pic::Emoji));
    }
    pics
}

/// The pictures a message row draws; a custom emoji's in its text by its
/// key in the tenant's `custom` emoji.
pub fn message_pictures(m: &MessageVm, custom: &[Emoticon]) -> Vec<Pic> {
    let mut pics = Vec::new();
    // Our own rows show a face too when bubbles are off. Include it in
    // the row version so late decodes replace the initials.
    if let Some(id) = &m.sender_id {
        pics.push(Pic::Avatar(id.clone()));
    }
    pics.extend(m.images.iter().filter_map(Pic::of_image));
    if m.only_emoji.is_empty() {
        pics.extend(crate::html_view::parse::emoji_in(&m.html).iter().filter_map(|art| crate::html_view::emoji::pic_of(art, custom)));
    } else {
        pics.extend(m.only_emoji.iter().cloned().map(Pic::Emoji));
    }
    if let Some(reply) = &m.reply {
        pics.extend(crate::html_view::plain_emoji(&reply.preview).iter().filter_map(|art| crate::html_view::emoji::pic_of(art, custom)));
    }
    // The face beside who a forward is from.
    pics.extend(m.forwarded.as_ref().filter(|f| !f.sender_id.is_empty()).map(|f| Pic::Avatar(f.sender_id.clone())));
    pics.extend(m.reactions.iter().map(|(key, ..)| crate::reactions::reaction_pic(key)));
    pics.extend(m.links.iter().filter_map(|l| l.picture_url()).map(Pic::LinkThumb));
    pics.extend(m.files.iter().filter(|f| crate::video::is_video(&f.ext) && !f.url.is_empty()).map(|f| Pic::VideoPoster(f.url.clone())));
    pics.extend(m.files.iter().filter(|f| crate::viewers::is_picture(f) && !f.url.is_empty()).map(|f| Pic::SharedFile(f.url.clone())));
    pics.extend(m.recording.as_ref().and_then(|r| r.thumbnail_id.clone()).map(Pic::RecordingThumb));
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
        // The lone emoji's still, as the GPUI app's: its reaction's art.
        Pic::Emoji(key) => client.fetch_public(&teams_model::emoji::emoticon_art_url(key)).await.map(Some),
        // Only Teams' own CDN: a message names it.
        Pic::EmojiFrame(url) if url.starts_with(super::EMOJI_CDN) => client.fetch_public(url).await.map(Some),
        Pic::EmojiFrame(_) => Ok(None),
        Pic::CustomEmoji(key) => match key.split_once(';') {
            Some((_, document)) => client.fetch_custom_emoji_image(document).await,
            None => Ok(None),
        },
        Pic::Reaction(key) => client.fetch_public(&teams_model::emoji::emoticon_art_url(key)).await.map(Some),
        // Through the service's thumbnail rendition, as the GPUI app draws
        // them; only a web address over TLS.
        Pic::LinkThumb(url) if url.starts_with("https://") => client.fetch_link_thumbnail(url).await.map(Some),
        Pic::LinkThumb(_) => Ok(None),
        // Through the shares API, which takes only a SharePoint link.
        Pic::VideoPoster(url) => client.share_item_thumbnail(url).await,
        Pic::RecordingThumb(oid) => client.fetch_object_thumbnail(oid).await,
        Pic::Local(_) => Ok(None),
        // Through the shares API, up to the cap: none over it.
        Pic::SharedFile(url) => client.share_file(url, teams_model::preview::PreviewKind::Image.cap()).await.map(|(_, bytes)| bytes),
        Pic::CallReaction(name, px) => client.fetch_public(&crate::call::faces::strip_url(name, *px)).await.map(Some),
    }
}
