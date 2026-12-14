//! Message bodies: the HTML `teams_model::html::process_message_html`
//! leaves, read into blocks ([`parse`]) and drawn as rune elements
//! ([`blocks`]), as the GPUI app's HTML renderer draws them.

pub mod emoji;
mod link_tip;
pub mod parse;
mod render;

pub use emoji::Art;
pub use link_tip::{LinkUnder, tip as link_tip};
pub use parse::{Block, EmojiArt, Inline, Mark, parse};
pub use render::{Ctx, TABLE_ROW, TEXT, blocks, code_block, own_mentions, plain, plain_emoji};

/// A piece of message HTML drawn: its blocks, each text keyed
/// `<prefix>.<n>`.
pub fn piece(html: &str, cx: &mut Ctx) -> rune::El {
    blocks(&parse(html), cx)
}

/// Tables share the available width between columns and code blocks
/// scroll within it. Other bodies size themselves to their words.
pub fn wide(html: &str) -> bool {
    html.contains("<table") || html.contains("<pre")
}
