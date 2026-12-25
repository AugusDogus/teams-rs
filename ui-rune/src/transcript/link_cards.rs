//! A message's link previews, as the GPUI app draws them under its text
//! (`render_link_cards`): the page's picture (through the service's
//! thumbnail rendition), its title and description, two lines each, and
//! its site; a press opens the link. On one of ours, a cross in the corner
//! takes the preview off the message for everyone, as the official
//! client's does (`remove_link_preview`): the `links` property goes back
//! with that link's `previewenabled` false. That changes the service, so
//! an observer does it only in the notes chat.

use rune::{El, SurfaceFit, TextStyle, Tx, col, row};
use rune_kit::{Button, ButtonVariant, Link};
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
    (0..m.links.len()).filter_map(|n| card(pane, m, n, media, room, known, t)).collect()
}

fn card(pane: Pane, m: &MessageVm, n: usize, media: &Media, room: f32, known: &[String], t: &Look) -> Option<El> {
    let link = &m.links[n];
    let title = t.scrubbed(known, &link.title);
    let picture = link.picture_url().and_then(|p| media.picture(&Pic::LinkThumb(p)));
    let slim = picture.is_none() && link.description.is_empty();
    if slim && (m.html.contains(&link.url) || m.html.contains(&link.url.replace('&', "&amp;"))) {
        return None;
    }
    let url = link.url.clone();
    let open = move |_: &mut Teams, tx: &mut Tx| {
        if let Err(e) = tx.open_url(&url) {
            log::info!("a link preview wasn't opened: {e}");
        }
    };
    let frame = col().key(format!("link-{n}")).radius(8.0).border(1.0, t.border).fill(t.inset).hover_group();
    let site = link.site();
    let mut c = if slim {
        // The remove action stays outside the link, with room over its trailing padding.
        let action = Link::new(title.as_ref()).font(SLIM_TITLE).truncate()
            .leading_icon(&crate::icons::GLOBE)
            .trailing(t.name(&site).key("link-site").font(SITE).color(t.tertiary))
            .on_press(open).build(&t.kit).key("link-open").description(t.shown(&site).into_owned())
            .h(28.0).pl(9.0).pr(if m.from_me { 30.0 } else { 10.0 });
        frame.max_w(SLIM_W.min(room)).shrink().child(action)
    } else {
        let picture = picture.filter(|_| !t.streamer);
        let clear_cross = picture.is_none() && m.from_me && !m.pending;
        let mut body = col().w_full();
        if let Some(picture) = picture {
            body = body.child(col().w_full().h(160.0).fill(t.sidebar_item).role("image").pixels_fit(picture.pixels(), SurfaceFit::Fill));
        }
        let description = t.scrubbed(known, &link.description);
        let mut words = col().pl(10.0).pr(if clear_cross { 32.0 } else { 10.0 }).py(8.0).gap(2.0).min_w(0.0)
            .child(rune::text(title.as_ref()).font(TITLE).color(t.text).max_lines(2));
        if !description.is_empty() {
            words = words.child(rune::text(description.as_ref()).font(DESCRIPTION).color(t.secondary).max_lines(2));
        }
        let body = body.child(words.child(t.name(&site).font(SITE).color(t.ghost).truncate()));
        let site = t.shown(&site);
        let label = if title.trim().is_empty() { "Open link" } else { title.as_ref() };
        let action = Button::new(label).variant(ButtonVariant::Ghost).press_on_return(true)
            .label_with(move |_, _| body)
            .on_press(open).build(&t.kit).key("link-open").role("link")
            .description(if description.is_empty() { site.into_owned() } else { format!("{description} · {site}") })
            .w_full().h_fit().px(0.0);
        frame.mt(6.0).w(CARD_W.min(room)).clip_rounded(8.0).child(action)
    };
    if m.from_me && !m.pending {
        let (msg, url) = (m.id.clone(), link.url.clone());
        // Under the pointer only, as the GPUI app's ("so a sent message
        // doesn't read as a draft"), an opaque chip over the page's
        // picture or beside the title (`chrome::chip`).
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
        let before = (msg.links.clone(), msg.links_raw.clone());
        msg.links.retain(|l| l.url != url);
        msg.links_raw = Some(updated.clone());
        p.rev += 1;
        let (id, written) = (msg_id.to_owned(), updated.clone());
        let removed_from = id.clone();
        self.svc.spawn(
            move |client| async move { client.set_message_property(&conv, &id, "links", serde_json::Value::String(updated)).await },
            move |s: &mut Teams, result, _| match result {
                Ok(()) => false,
                Err(e) => {
                    // It is still there for everyone else: the card comes
                    // back, to try again on.
                    {
                        let p = &mut s.m.write().panes[pane.ix()];
                        if let Some(History::Known(messages)) = p.conv.as_mut().map(|c| &mut c.history)
                            && let Some(msg) = messages.iter_mut().find(|m| m.id == removed_from && m.links_raw.as_deref() == Some(&written))
                        {
                            (msg.links, msg.links_raw) = before;
                            p.rev += 1;
                        }
                    }
                    log::warn!("link preview not removed: {e:#}");
                    s.notify_private(format!("Couldn't remove the preview: {e}"), "Could not remove the link preview. Try again.");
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
