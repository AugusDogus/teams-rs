//! The offline demo has no Teams CDN. Rasterize only requested catalog
//! glyphs and use the regular media cache for the picker, box and messages.
use crate::{media::{EMOJI_CDN, Pic}, reactions::EmojiBook};
use wasm_bindgen::prelude::*;

#[wasm_bindgen(module = "/browser.js")]
extern "C" {
    #[wasm_bindgen(js_name = emojiPixels)]
    fn emoji_pixels(glyph: &str, size: u32) -> Vec<u8>;
}

pub(crate) fn pixels(pic: &Pic, book: &EmojiBook) -> Option<(u32, Vec<u8>)> {
    let key = match pic {
        Pic::Reaction(key) | Pic::Emoji(key) => key.as_str(),
        Pic::EmojiFrame(url) => url.strip_prefix(EMOJI_CDN)?.strip_prefix("v2/assets/emoticons/")?.split_once("/default/")?.0,
        _ => return None,
    };
    let glyph = book.unicode.get(key)?;
    const SIZE: u32 = 64;
    let bytes = emoji_pixels(glyph, SIZE);
    (bytes.len() == (SIZE * SIZE * 4) as usize).then_some((SIZE, bytes))
}
