//! Message bodies: the HTML `teams_model::html::process_message_html`
//! leaves, read into blocks ([`parse`]) and drawn as rune elements
//! ([`blocks`]), as the GPUI app's HTML renderer draws them.

pub mod emoji;
mod middle;
pub mod parse;
mod render;

pub use emoji::Art;
pub use middle::{LinkUnder, tip as link_tip};
pub use parse::{Block, EmojiArt, Inline, Mark, parse};
pub use render::{Ctx, TABLE_ROW, TEXT, blocks, code_block, own_mentions, plain, plain_emoji};

/// A piece of message HTML drawn: its blocks, each text keyed
/// `<prefix>.<n>`.
pub fn piece(html: &str, cx: &mut Ctx) -> rune::El {
    blocks(&parse(html), cx)
}

/// Whether `html` holds something laid out across the whole bubble (a
/// list, a table, a code block): such a bubble takes its full width, as
/// content sized only by its words would wrap at every one.
pub fn wide(html: &str) -> bool {
    ["<li", "<table", "<pre"].iter().any(|tag| html.contains(tag))
}
