//! Pictures through the clipboard in their own format, as the GPUI app
//! moves them: a paste keeps a picture's bytes and names it for its
//! format (main `src/ui/app/composer.rs` 1134-1149, `image.<extension>`),
//! reading the first format offered in its order ([`PICTURES`]) when no
//! text is offered (gpui_linux's Wayland `Clipboard::read`), and
//! Copy image offers the picture in its own MIME type
//! (`patches/zed-wayland-clipboard-image.patch`).
//!
//! rune's clipboard reads a picture only as `image/png` pixels and writes
//! PNG again (rune 07c369b `clipboard/native.rs` 68-80 and 126-128: arboard's
//! `get_image` and `set_image`; `ClipboardImage` holds PNG alone,
//! `clipboard/content.rs`), so a GIF pastes still, a clipboard holding
//! only a JPEG or WebP pastes nothing (its read comes back empty and the
//! box's paste hook never runs) and Copy image writes PNG. On Wayland the
//! window reads and writes those itself over the data-control protocol
//! that rune's arboard uses (wl-clipboard-rs, on a thread): Ctrl+V's key
//! (`on_physical_input`, which rune offers the focused field before it
//! reads the clipboard) and the field menu's Paste ask what the clipboard
//! offers, and a picture rune's read would lose (any but PNG, with no
//! text) is staged as it is; everything else is rune's paste, as before.
//! On X11 the paste reads the CLIPBOARD selection the same way, on a
//! window of its own; Copy image is rune's there. Headless it is rune's
//! clipboard alone.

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

/// The text types the GPUI app reads a clipboard's text from
/// (`ALLOWED_TEXT_MIME_TYPES`): one offered, the text is what pastes.
pub const TEXT: [&str; 2] = ["text/plain;charset=utf-8", "UTF8_STRING"];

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

/// What the GPUI app pastes from a clipboard offering these types.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Offer {
    Text,
    /// The picture of this MIME type, staged with this extension.
    Picture(&'static str, &'static str),
    Nothing,
}

/// What a clipboard offering `mimes` pastes as in the GPUI app: its text
/// when it offers one, else its first picture in the GPUI app's order.
pub fn choose(mimes: &[String]) -> Offer {
    if mimes.iter().any(|m| TEXT.contains(&m.as_str())) {
        return Offer::Text;
    }
    PICTURES.iter().find(|(mime, _)| mimes.iter().any(|m| m == mime)).map_or(Offer::Nothing, |(mime, ext)| Offer::Picture(mime, ext))
}

/// Whether a physical key is the paste key: V with the platform's
/// shortcut modifier alone (rune's `edit_command`).
pub fn is_paste_key(input: &rune::PhysicalInput) -> bool {
    let rune::PhysicalInput::Key { key, mods, pressed: true, repeat: false, .. } = input else { return false };
    let primary = if cfg!(target_os = "macos") { mods.logo && !mods.ctrl } else { mods.ctrl && !mods.logo };
    *key == rune::PhysicalKeyCode::KeyV && primary && mods.cmd && !mods.alt && !mods.shift
}

/// Whether the window stages `offer` itself: a picture rune's read would
/// lose. A PNG, text and what else rune reads (files, HTML) stay rune's.
pub fn ours(offer: Offer) -> bool {
    matches!(offer, Offer::Picture(mime, _) if mime != "image/png")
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

/// A picture read for a paste: its bytes and the extension it is staged
/// under; none when the clipboard holds no picture of ours.
pub type Pasted = Result<Option<(Vec<u8>, &'static str)>, String>;

impl Teams {
    /// The window's own clipboard: on Wayland, in a window (not headless,
    /// whose tests and scenes use rune's memory clipboard).
    #[cfg(target_os = "linux")]
    fn own_clipboard(&self) -> Option<rune::AppHandle<Teams>> {
        let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|d| !d.is_empty());
        if !wayland {
            return None;
        }
        self.m.read().windows.handle(self.m.win()).cloned()
    }

    /// The window's handle while it is drawn on X11 (not headless).
    #[cfg(target_os = "linux")]
    fn x11_clipboard(&self) -> Option<rune::AppHandle<Teams>> {
        let set = |var: &str| std::env::var_os(var).is_some_and(|d| !d.is_empty());
        if set("WAYLAND_DISPLAY") || !set("DISPLAY") {
            return None;
        }
        self.m.read().windows.handle(self.m.win()).cloned()
    }

    /// A paste starting in `pane`'s box (Ctrl+V's key, the field menu's
    /// Paste): the clipboard is asked what it offers, beside rune's own
    /// read (over Wayland's data-control protocol, or an X11 selection of
    /// the window's own), and a picture that read would lose comes to
    /// [`Teams::on_paste_probe`].
    pub fn probe_paste(&self, pane: Pane) {
        #[cfg(target_os = "linux")]
        if let Some(app) = self.own_clipboard() {
            wayland::read(move |pasted| app.update_if(move |s, _| s.on_paste_probe(pane, pasted)));
        } else if let Some(app) = self.x11_clipboard() {
            x11::read(move |pasted| app.update_if(move |s, _| s.on_paste_probe(pane, pasted)));
        }
        #[cfg(not(target_os = "linux"))]
        let _ = pane;
    }

    /// What the clipboard gave for a paste into `pane`: a picture staged
    /// as it came, its token at the caret. Whether anything was staged.
    pub fn on_paste_probe(&mut self, pane: Pane, pasted: Pasted) -> bool {
        match pasted {
            Ok(Some((bytes, ext))) if self.open_id(pane).is_some() => {
                self.stage_pasted_picture(pane, bytes, format!("image.{ext}"));
                true
            }
            Ok(_) => false,
            Err(why) => {
                log::warn!("paste: the clipboard's picture wasn't read ({why}); rune's paste goes on without it");
                false
            }
        }
    }

    /// Copy image's `bytes` (message picture `oid`, `full` its full size):
    /// on Wayland on the clipboard as they are, in their own MIME type, as
    /// the GPUI app offers them; elsewhere, or when that fails, made PNG
    /// for rune's clipboard.
    pub fn copy_picture_bytes(&mut self, oid: &str, full: bool, bytes: Vec<u8>) {
        #[cfg(target_os = "linux")]
        if let (Some(app), Some(mime)) = (self.own_clipboard(), sniff(&bytes)) {
            let oid = oid.to_owned();
            wayland::write(bytes, mime, move |written, bytes| {
                app.update_if(move |s, _| match written {
                    Ok(()) => {
                        s.notify(if full { "Image copied" } else { "Image copied at preview size; there is no full-size rendition" });
                        true
                    }
                    Err(why) => {
                        log::warn!("copy image: the picture didn't go on the clipboard as {mime} ({why}); copying it as PNG");
                        s.m.write().media.make_png(&oid, full, bytes);
                        false
                    }
                })
            });
            return;
        }
        self.m.write().media.make_png(oid, full, bytes);
    }
}

#[cfg(target_os = "linux")]
mod wayland {
    //! The clipboard over Wayland's data-control protocol, through
    //! wl-clipboard-rs (as rune's arboard reaches it), each call on a
    //! thread of its own.

    use std::time::Duration;

    use wl_clipboard_rs::copy::{self, MimeType as CopyMime, Source};
    use wl_clipboard_rs::paste::{self, ClipboardType, MimeType, Seat};

    use super::{Offer, Pasted, choose, ours};

    /// The largest picture a paste takes (rune's `MAX_IMAGE_BYTES`).
    const MOST_BYTES: usize = rune::clipboard::MAX_IMAGE_BYTES;
    /// How long the source may take to send it.
    const READ_TIMEOUT: Duration = Duration::from_secs(4);

    fn spawn(name: &str, work: impl FnOnce() + Send + 'static) {
        if let Err(e) = std::thread::Builder::new().name(name.into()).spawn(work) {
            log::warn!("clipboard: no thread for {name} ({e})");
        }
    }

    /// What the clipboard offers, and the picture of ours it holds, to
    /// `answer` on a thread of its own.
    pub fn read(answer: impl FnOnce(Pasted) + Send + 'static) {
        spawn("teams-rune-paste", move || answer(picture()));
    }

    fn picture() -> Pasted {
        let mimes = match paste::get_mime_types_ordered(ClipboardType::Regular, Seat::Unspecified) {
            Ok(mimes) => mimes,
            Err(e) if nothing_offered(&e) => return Ok(None),
            // No data-control protocol, no connection: said, so the log
            // tells why a picture rune can't read didn't paste.
            Err(e) => return Err(format!("the clipboard's types weren't read over Wayland's data-control protocol ({e})")),
        };
        let offer = choose(&mimes);
        let Offer::Picture(mime, ext) = offer else { return Ok(None) };
        if !ours(offer) {
            return Ok(None);
        }
        let (reader, _) = paste::get_contents(ClipboardType::Regular, Seat::Unspecified, MimeType::Specific(mime)).map_err(|e| e.to_string())?;
        let bytes = crate::file_drop::read_all(reader, READ_TIMEOUT, MOST_BYTES)?;
        Ok((!bytes.is_empty()).then_some((bytes, ext)))
    }

    /// Whether `e` says the clipboard has nothing to offer (it is empty,
    /// there is no seat, nothing is offered), rather than that it couldn't
    /// be asked.
    pub(super) fn nothing_offered(e: &paste::Error) -> bool {
        matches!(e, paste::Error::ClipboardEmpty | paste::Error::NoSeats | paste::Error::NoMimeType)
    }

    /// Put `bytes` on the clipboard as `mime`, on a thread of its own (the
    /// offer served from it until another copy takes the clipboard);
    /// `done` hears whether it went, with the bytes back for a fallback.
    pub fn write(bytes: Vec<u8>, mime: &'static str, done: impl FnOnce(Result<(), String>, Vec<u8>) + Send + 'static) {
        spawn("teams-rune-copy", move || {
            let written = copy::Options::new().copy(Source::Bytes(bytes.clone().into_boxed_slice()), CopyMime::Specific(mime.to_owned())).map_err(|e| e.to_string());
            done(written, bytes);
        });
    }
}

#[cfg(target_os = "linux")]
mod x11 {
    //! The clipboard's picture over X11 (x11rb, as rune's arboard reaches
    //! it there), as gpui_linux's `x11/clipboard.rs` reads it: the
    //! CLIPBOARD selection's TARGETS, then the picture of ours in its own
    //! type, the INCR protocol taking one too big for one property. On a
    //! connection and a 1x1 window of its own, on a thread of its own.

    use std::time::{Duration, Instant};

    use x11rb::connection::Connection;
    use x11rb::protocol::Event;
    use x11rb::protocol::xproto::{Atom, AtomEnum, ConnectionExt as _, CreateWindowAux, EventMask, Property, Window, WindowClass};
    use x11rb::rust_connection::RustConnection;

    use super::{Offer, Pasted, choose, ours};

    /// The largest picture a paste takes (rune's `MAX_IMAGE_BYTES`).
    const MOST_BYTES: usize = rune::clipboard::MAX_IMAGE_BYTES;
    /// How long the selection's owner may take to answer.
    const READ_TIMEOUT: Duration = Duration::from_secs(4);

    /// What the clipboard offers, and the picture of ours it holds, to
    /// `answer` on a thread of its own.
    pub fn read(answer: impl FnOnce(Pasted) + Send + 'static) {
        if let Err(e) = std::thread::Builder::new().name("teams-rune-paste".into()).spawn(move || answer(picture())) {
            log::warn!("clipboard: no thread for the X11 paste ({e})");
        }
    }

    /// Why the clipboard wasn't read.
    fn failed(e: impl std::fmt::Display) -> String {
        format!("the clipboard wasn't read over X11 ({e})")
    }

    fn picture() -> Pasted {
        let (conn, screen) = RustConnection::connect(None).map_err(failed)?;
        let root = conn.setup().roots.get(screen).map(|s| s.root).ok_or_else(|| failed("no screen"))?;
        let win = conn.generate_id().map_err(failed)?;
        conn.create_window(x11rb::COPY_DEPTH_FROM_PARENT, win, root, 0, 0, 1, 1, 0, WindowClass::INPUT_OUTPUT, x11rb::COPY_FROM_PARENT, &CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE))
            .map_err(failed)?;
        let atom = |name: &str| conn.intern_atom(false, name.as_bytes()).map_err(failed)?.reply().map(|r| r.atom).map_err(failed);
        let (clipboard, targets, into, incr) = (atom("CLIPBOARD")?, atom("TARGETS")?, atom("TEAMS_RUNE_PASTE")?, atom("INCR")?);
        let read = |target: Atom| convert(&conn, win, clipboard, target, into, incr);
        let Some(offered) = read(targets)? else { return Ok(None) };
        let mut mimes = Vec::new();
        for chunk in offered.chunks_exact(4) {
            let atom = u32::from_ne_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
            if let Ok(name) = conn.get_atom_name(atom).map_err(failed)?.reply() {
                mimes.push(String::from_utf8_lossy(&name.name).into_owned());
            }
        }
        let offer = choose(&mimes);
        let Offer::Picture(mime, ext) = offer else { return Ok(None) };
        if !ours(offer) {
            return Ok(None);
        }
        let bytes = read(atom(mime)?)?.unwrap_or_default();
        let _ = conn.destroy_window(win);
        Ok((!bytes.is_empty()).then_some((bytes, ext)))
    }

    /// The selection `selection` converted to `target` into property `into`
    /// of `win`: its bytes, none when the owner refused (or nobody owns
    /// it).
    fn convert(conn: &RustConnection, win: Window, selection: Atom, target: Atom, into: Atom, incr: Atom) -> Result<Option<Vec<u8>>, String> {
        conn.convert_selection(win, selection, target, into, x11rb::CURRENT_TIME).map_err(failed)?;
        conn.flush().map_err(failed)?;
        let deadline = Instant::now() + READ_TIMEOUT;
        let next = || -> Result<Event, String> {
            loop {
                if let Some(ev) = conn.poll_for_event().map_err(failed)? {
                    return Ok(ev);
                }
                if Instant::now() > deadline {
                    return Err(format!("the clipboard's owner didn't answer within {} s", READ_TIMEOUT.as_secs()));
                }
                std::thread::sleep(Duration::from_millis(2));
            }
        };
        loop {
            match next()? {
                Event::SelectionNotify(n) if n.requestor == win => {
                    if n.property == x11rb::NONE {
                        return Ok(None);
                    }
                    break;
                }
                _ => {}
            }
        }
        let first = conn.get_property(true, win, into, AtomEnum::ANY, 0, u32::MAX / 4).map_err(failed)?.reply().map_err(failed)?;
        conn.flush().map_err(failed)?;
        if first.type_ != incr {
            return Ok(Some(first.value));
        }
        // INCR: each new value of the property a chunk, until an empty one.
        let mut bytes = Vec::new();
        loop {
            match next()? {
                Event::PropertyNotify(p) if p.window == win && p.atom == into && p.state == Property::NEW_VALUE => {
                    let chunk = conn.get_property(true, win, into, AtomEnum::ANY, 0, u32::MAX / 4).map_err(failed)?.reply().map_err(failed)?;
                    conn.flush().map_err(failed)?;
                    if chunk.value.is_empty() {
                        return Ok(Some(bytes));
                    }
                    bytes.extend_from_slice(&chunk.value);
                    if bytes.len() > MOST_BYTES {
                        return Err(format!("the clipboard's picture passed {MOST_BYTES} bytes"));
                    }
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offered(types: &[&str]) -> Vec<String> {
        types.iter().map(|t| (*t).to_owned()).collect()
    }

    #[test]
    fn a_paste_takes_text_first_then_the_gpui_apps_first_picture() {
        assert_eq!(choose(&offered(&["image/gif", "UTF8_STRING"])), Offer::Text, "text wins, as the GPUI app reads it");
        assert_eq!(choose(&offered(&["image/gif", "image/png"])), Offer::Picture("image/png", "png"), "PNG before GIF");
        assert_eq!(choose(&offered(&["text/html", "image/gif"])), Offer::Picture("image/gif", "gif"), "HTML alone is no text");
        assert_eq!(choose(&offered(&["image/jpeg"])), Offer::Picture("image/jpeg", "jpg"));
        assert_eq!(choose(&offered(&["text/uri-list"])), Offer::Nothing);
        assert_eq!(choose(&offered(&["image/bmp"])), Offer::Picture("image/bmp", "bmp"), "a BMP alone, as gpui reads it");
        assert_eq!(choose(&offered(&["image/tiff", "image/svg+xml"])), Offer::Picture("image/svg+xml", "svg"), "SVG before TIFF");
        assert_eq!(choose(&offered(&["image/ico"])), Offer::Picture("image/ico", "ico"));
        assert!(ours(Offer::Picture("image/gif", "gif")) && ours(Offer::Picture("image/webp", "webp")));
        assert!(!ours(Offer::Picture("image/png", "png")) && !ours(Offer::Text) && !ours(Offer::Nothing), "rune's read keeps those");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn an_empty_clipboard_is_nothing_but_a_missing_protocol_is_an_error() {
        use wl_clipboard_rs::paste::Error;
        assert!(wayland::nothing_offered(&Error::ClipboardEmpty) && wayland::nothing_offered(&Error::NoSeats) && wayland::nothing_offered(&Error::NoMimeType));
        assert!(!wayland::nothing_offered(&Error::MissingProtocol { name: "zwlr_data_control_manager_v1", version: 1 }), "said, not taken for an empty clipboard");
        assert!(!wayland::nothing_offered(&Error::SeatNotFound));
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
