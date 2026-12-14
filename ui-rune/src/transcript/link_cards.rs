//! A message's link previews, as the GPUI app draws them under its text
//! (`render_link_cards`): the page's picture (through the service's
//! thumbnail rendition), its title and description, two lines each, and
//! its site; a press opens the link. On one of ours, a cross in the corner
//! takes the preview off the message for everyone, as the official
//! client's does (`remove_link_preview`): the `links` property goes back
//! with that link's `previewenabled` false. That changes the service, so
//! an observer does it only in the notes chat.

use rune::{Cursor, El, SurfaceFit, TextStyle, Tx, col, icon, row};
use teams_core::util::LinkPreview;
use teams_model::MessageVm;

use crate::look::Look;
use crate::media::{Media, Pic};
use crate::gate::MessageWrite;
use crate::state::{History, Pane, Teams};

const TITLE: TextStyle = crate::look::LABEL_STRONG;
const DESCRIPTION: TextStyle = crate::look::XSMALL;
const SITE: TextStyle = crate::look::CAPTION;

/// Message `m`'s link previews, each a card no wider than `room`. One
/// that is a title and a site alone (no picture come, no description) says
/// little its address doesn't: it is one quiet row, as wide as what it
/// says, and nothing at all where the message's own words already give
/// that address.
pub fn cards(pane: Pane, m: &MessageVm, media: &Media, room: f32, known: &[String], t: &Look) -> Vec<El> {
    m.links.iter().enumerate().filter_map(|(n, link)| card(pane, m, n, link, media, room, known, t)).collect()
}

fn card(pane: Pane, m: &MessageVm, n: usize, link: &LinkPreview, media: &Media, room: f32, known: &[String], t: &Look) -> Option<El> {
    let title = t.scrubbed(known, &link.title);
    let picture = link.picture_url().and_then(|p| media.picture(&Pic::LinkThumb(p)));
    let slim = picture.is_none() && link.description.is_empty();
    if slim && (m.html.contains(&link.url) || m.html.contains(&link.url.replace('&', "&amp;"))) {
        return None;
    }
    let url = link.url.clone();
    let mut c = col()
        .key(format!("link-{n}"))
        .radius(8.0)
        .clip_rounded(8.0)
        .border(1.0, t.border)
        .fill(t.inset)
        .cursor(Cursor::Pointer)
        .hover_group()
        .hover(t.overlay)
        .on_press(move |_: &mut Teams, tx: &mut Tx| {
            if let Err(e) = tx.open_url(&url) {
                log::info!("a link preview wasn't opened: {e}");
            }
        });
    c = if slim { c.max_w(SLIM_W.min(room)).shrink() } else { c.mt(6.0).w(CARD_W.min(room)) };
    if let Some(picture) = picture.filter(|_| !t.streamer) {
        c = c.child(col().w_full().h(160.0).fill(t.sidebar_item).role("image").pixels_fit(picture.pixels(), SurfaceFit::Fill));
    }
    c = c.child(if slim {
        row()
            .h(28.0)
            .pl(9.0)
            // Room for the cross on one of ours.
            .pr(if m.from_me { 30.0 } else { 10.0 })
            .gap(7.0)
            .items_center()
            .min_w(0.0)
            .child(icon(&crate::icons::GLOBE, 13.0).color(t.tertiary))
            .child(rune::text(title.as_ref()).key("link-title").font(SLIM_TITLE).color(t.text).truncate().min_w(0.0).shrink())
            .child(t.name(&link.site()).key("link-site").font(SITE).color(t.tertiary).shrink_by(0.0))
    } else {
        let mut words = col().px(10.0).py(8.0).gap(2.0).min_w(0.0).child(rune::text(title.as_ref()).font(TITLE).color(t.text).max_lines(2));
        if !link.description.is_empty() {
            words = words.child(rune::text(t.scrubbed(known, &link.description).as_ref()).font(DESCRIPTION).color(t.secondary).max_lines(2));
        }
        words.child(t.name(&link.site()).font(SITE).color(t.ghost))
    });
    if m.from_me && !m.pending {
        let (msg, url) = (m.id.clone(), link.url.clone());
        // Under the pointer only, as the GPUI app's ("so a sent message
        // doesn't read as a draft"), an opaque chip over the page's
        // picture or the title's end (`chrome::chip`): always there and a
        // wash, it sat on the title's first line with the words showing
        // through.
        let cross = crate::chrome::chip(t, t.kit.glyph.close, 22.0, "Remove preview").on_press(move |s: &mut Teams, tx: &mut Tx| {
            tx.instant();
            s.remove_link_preview(pane, &msg, &url);
        });
        let (top, right) = if slim { (3.0, 4.0) } else { (6.0, 6.0) };
        c = c.child(cross.key(format!("link-x-{n}")).group_opacity(0.0, 1.0).pin(None, Some(top), Some(right), None));
    }
    // The row as wide as what it says.
    Some(if slim { row().key(format!("link-row-{n}")).mt(6.0).max_w(SLIM_W.min(room)).child(c) } else { c })
}

/// A card's width, and the widest a title-and-site row runs.
const CARD_W: f32 = 360.0;
const SLIM_W: f32 = 420.0;
const SLIM_TITLE: TextStyle = crate::look::XSMALL_MEDIUM;

impl Teams {
    /// Take link `url`'s preview off our message `msg_id` of `pane`'s
    /// conversation: the card goes at once and the service is told; where
    /// this copy may not write, nothing changes and the toast says so.
    pub fn remove_link_preview(&mut self, pane: Pane, msg_id: &str, url: &str) {
        let Some(conv) = self.open_id(pane) else { return };
        if self.message_write(&conv) == MessageWrite::ReadOnly {
            self.refused_here("Preview not removed");
            return;
        }
        let p = &mut self.m.write().panes[pane.ix()];
        let Some(History::Known(messages)) = p.conv.as_mut().map(|c| &mut c.history) else { return };
        let Some(msg) = messages.iter_mut().find(|m| m.id == msg_id) else { return };
        let Some(updated) = msg.links_raw.as_deref().and_then(|raw| without_preview(raw, url)) else { return };
        msg.links.retain(|l| l.url != url);
        msg.links_raw = Some(updated.clone());
        p.rev += 1;
        let id = msg_id.to_owned();
        self.svc.spawn(
            move |client| async move { client.set_message_property(&conv, &id, "links", serde_json::Value::String(updated)).await },
            |s: &mut Teams, result, _| match result {
                Ok(()) => false,
                Err(e) => {
                    log::warn!("link preview not removed: {e:#}");
                    s.notify(format!("Couldn't remove the preview: {e}"));
                    true
                }
            },
        );
    }
}

/// The `links` property `raw` with `url`'s preview turned off, as a
/// message reads whose sender turned it off; `None` when it isn't a list.
pub fn without_preview(raw: &str, url: &str) -> Option<String> {
    let mut links: serde_json::Value = serde_json::from_str(raw).ok()?;
    for entry in links.as_array_mut()? {
        let same = entry.get("url").and_then(|u| u.as_str()).map(|u| u.replace("&amp;", "&")).as_deref() == Some(url);
        if same {
            entry["previewenabled"] = serde_json::Value::Bool(false);
        }
    }
    Some(links.to_string())
}

#[cfg(test)]
mod tests {
    use super::without_preview;

    #[test]
    fn a_preview_turned_off_keeps_the_rest_of_the_list() {
        let raw = r#"[{"url":"https://www.example.com/a?x=1&amp;y=2","previewenabled":true},{"url":"https://www.example.com/b"}]"#;
        let out: serde_json::Value = serde_json::from_str(&without_preview(raw, "https://www.example.com/a?x=1&y=2").unwrap_or_default()).unwrap_or_default();
        assert_eq!(out[0]["previewenabled"], serde_json::Value::Bool(false));
        assert!(out[1].get("previewenabled").is_none());
        assert_eq!(without_preview("{}", "x"), None);
    }
}
