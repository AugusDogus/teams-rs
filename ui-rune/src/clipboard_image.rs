//! Rune delivers PNG, text and files with the paste. Ask its clipboard
//! for the original bytes of other advertised image formats so animated
//! images keep all their frames.

use crate::state::{Pane, Teams};

/// The pictures a paste takes as they are, in the GPUI app's order
/// (`ImageFormat::iter` at zed 37faef8, `gpui/src/platform.rs` 3261-3299),
/// each with its MIME type and the extension it is staged under
/// (`ImageFormat::extension`). The staged picture keeps its bytes; its
/// preview is rune's `ImageCache` (SVG rasterized, the rest through the
/// `image` crate, its BMP, TIFF, ICO and PNM codecs on in `Cargo.toml`).
pub const PICTURES: [(&str, &str); 9] = [
    ("image/png", "png"),
    ("image/jpeg", "jpg"),
    ("image/webp", "webp"),
    ("image/gif", "gif"),
    ("image/svg+xml", "svg"),
    ("image/bmp", "bmp"),
    ("image/tiff", "tiff"),
    ("image/ico", "ico"),
    ("image/x-portable-anymap", "pnm"),
];

/// Which of a clipboard's text and picture gpui reads, when it offers
/// both: on Wayland its text, its picture only when it has none
/// (gpui_linux `wayland/clipboard.rs` `read_text(..).or_else(|| ..
/// read_image(..))`); on X11 its picture ("image formats first, as they
/// are more specific", `x11/clipboard.rs` `get_any`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    TextFirst,
    PictureFirst,
}

impl Order {
    /// This session's: Wayland's when the window is on Wayland, else
    /// X11's (and headless, rune's read as it is).
    pub fn of_session() -> Order {
        if std::env::var_os("WAYLAND_DISPLAY").is_some_and(|d| !d.is_empty()) { Order::TextFirst } else { Order::PictureFirst }
    }
}

/// Extra formats to read through Rune's MIME API. A regular paste already
/// handles text, files and decoded PNGs, including mixed clipboard offers.
pub(crate) fn original(content: &rune::ClipboardContent) -> Option<(&'static str, &'static str)> {
    if !content.text().is_empty() || !content.files().is_empty() || content.image().is_some() || !content.web_files().is_empty() {
        return None;
    }
    PICTURES.iter().copied().find(|(mime, _)| *mime != "image/png" && content.offered_types().iter().any(|m| m == mime))
}

/// The MIME type of a picture's `bytes`, by their first bytes.
pub fn sniff(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF8") {
        Some("image/gif")
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else if bytes.starts_with(b"BM") {
        Some("image/bmp")
    } else {
        None
    }
}

impl Teams {
    pub(crate) fn paste_offer(&mut self, pane: Pane, content: &rune::ClipboardContent, tx: &mut rune::Tx) -> bool {
        if pane != Pane::Forward && let Some((mime, ext)) = original(content) && let Some(chat) = self.open_id(pane) {
            tx.read_clipboard_format(mime, move |s: &mut Teams, data, _| {
                if s.open_id(pane).as_ref() != Some(&chat) {
                    return;
                }
                match data.filter(|bytes| !bytes.is_empty()) {
                    Some(bytes) => s.stage_pasted_picture(pane, bytes, format!("image.{ext}")),
                    None => s.notify("Could not read the clipboard image. Copy it again and retry."),
                }
            });
            return true;
        }
        self.paste_into_composer(pane, content)
    }

    /// Keep the original Wayland offer. A failed write falls back to PNG,
    /// but never replace a newer copy after this one was superseded.
    pub fn copy_picture_bytes(&mut self, oid: &str, full: bool, bytes: Vec<u8>) {
        #[cfg(target_os = "linux")]
        if std::env::var_os("WAYLAND_DISPLAY").is_some_and(|d| !d.is_empty())
            && bytes.len() <= rune::clipboard::MAX_FORMAT_BYTES
            && let Some(mime) = sniff(&bytes)
            && let Some(app) = self.m.read().windows.handle(self.m.win()).cloned()
        {
            let oid = oid.to_owned();
            app.update(move |_, tx| {
                let offer = rune::ClipboardOffer::new().mime(mime, bytes.clone());
                tx.copy_formats_then(offer, move |s: &mut Teams, result, _| match result {
                    Ok(()) => s.notify(if full { "Image copied" } else { "Image copied at preview size; there is no full-size rendition" }),
                    Err(rune::CopyError::Superseded) => {}
                    Err(why) => {
                        log::warn!("copy image: could not copy {mime} ({why}), trying PNG");
                        s.m.write().media.make_png(&oid, full, bytes);
                    }
                });
            });
            return;
        }
        self.m.write().media.make_png(oid, full, bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_read_original_images_when_rune_has_no_text_files_or_png() {
        let offer = |text: &str| rune::ClipboardContent::new(text).with_offered_types(vec!["image/gif".into(), "image/jpeg".into()]);
        assert_eq!(original(&offer("")), Some(("image/jpeg", "jpg")));
        assert_eq!(original(&offer("A1")), None);
        assert_eq!(original(&rune::ClipboardContent::default()), None);
        let png = rune::ClipboardImage::from_png(crate::fixture_art::landscape("t", 4, 4)).expect("PNG");
        assert_eq!(original(&offer("").with_image(png)), None);
        assert_eq!(original(&offer("").with_files(vec!["photo.jpg".into()])), None);
    }

    #[test]
    fn a_pictures_type_is_known_by_its_first_bytes() {
        let gif = crate::fixture_art::animated_gif("t", 4, 4, 2, 50);
        assert_eq!(sniff(&gif), Some("image/gif"));
        assert_eq!(sniff(&crate::fixture_art::landscape("t", 4, 4)), Some("image/png"));
        assert_eq!(sniff(&[0xff, 0xd8, 0xff, 0xe0]), Some("image/jpeg"));
        assert_eq!(sniff(b"RIFF\0\0\0\0WEBPVP8 "), Some("image/webp"));
        assert_eq!(sniff(b"hello"), None);
    }
}
