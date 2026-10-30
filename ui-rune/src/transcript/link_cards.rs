//! A message's link previews, as the GPUI app draws them under its text
//! (`render_link_cards`): the page's picture (through the service's
//! thumbnail rendition), its title and description, two lines each, and
//! its site; a press opens the link. On one of ours, a cross in the corner
//! takes the preview off the message for everyone, as the official
//! client's does (`remove_link_preview`): the `links` property goes back
//! with that link's `previewenabled` false. That changes the service, so
//! an observer does it only in the notes chat.

use rune::{Cursor, El, SurfaceFit, TextStyle, Tx, col};
use rune_kit::{ControlSize, IconButton, IconButtonVariant};
use teams_core::util::LinkPreview;
use teams_model::MessageVm;

use crate::look::Look;
use crate::media::{Media, Pic};
use crate::gate::MessageWrite;
use crate::state::{History, Pane, Teams};

const TITLE: TextStyle = TextStyle::new(13.0, 600.0).lh(18.0);
const DESCRIPTION: TextStyle = TextStyle::new(12.0, 400.0).lh(16.0);
const SITE: TextStyle = TextStyle::new(11.0, 400.0).lh(14.0);

/// Message `m`'s link previews, each a card.
pub fn cards(pane: Pane, m: &MessageVm, media: &Media, t: &Look) -> Vec<El> {
    m.links.iter().enumerate().map(|(n, link)| card(pane, m, n, link, media, t)).collect()
}

fn card(pane: Pane, m: &MessageVm, n: usize, link: &LinkPreview, media: &Media, t: &Look) -> El {
    let url = link.url.clone();
    let mut c = col()
        .key(format!("link-{n}"))
        .mt(6.0)
        .w(360.0)
        .max_w(360.0)
        .shrink()
        .radius(8.0)
        .clip_rounded(8.0)
        .border(1.0, t.border)
        .fill(t.inset)
        .cursor(Cursor::Pointer)
        .hover(t.overlay)
        .on_press_tx(move |_: &mut Teams, tx: &mut Tx| {
            if let Err(e) = tx.open_url(&url) {
                log::info!("a link preview wasn't opened: {e}");
            }
        });
    if let Some(picture) = link.picture_url().and_then(|p| media.picture(&Pic::LinkThumb(p))) {
        c = c.child(col().w_full().h(160.0).fill(t.sidebar_item).role("image").pixels_fit(picture.pixels(), SurfaceFit::Fill));
    }
    let mut words = col().px(10.0).py(8.0).gap(2.0).min_w(0.0).child(rune::text(&link.title).font(TITLE).color(t.text).max_lines(2));
    if !link.description.is_empty() {
        words = words.child(rune::text(&link.description).font(DESCRIPTION).color(t.secondary).max_lines(2));
    }
    c = c.child(words.child(rune::text(link.site()).font(SITE).color(t.ghost)));
    if m.from_me && !m.pending {
        let (msg, url) = (m.id.clone(), link.url.clone());
        // The kit's neutral icon button (filled, so it reads over the
        // page's picture), kept from the keyboard as the transcript's
        // other buttons are: a press leaves the box typing.
        let cross = IconButton::new(t.kit.glyph.close)
            .variant(IconButtonVariant::Neutral)
            .control_size(ControlSize::Small)
            .label("Remove preview")
            .help("Remove preview")
            .on_press_tx(move |s: &mut Teams, tx: &mut Tx| {
                tx.instant();
                s.remove_link_preview(pane, &msg, &url);
            })
            .build(&t.kit);
        c = c.child(crate::chrome::keeps_focus(cross.key(format!("link-x-{n}")).pin(None, Some(6.0), Some(6.0), None)));
    }
    c
}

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
