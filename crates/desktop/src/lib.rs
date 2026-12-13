//! The Teams client's desktop integration includes
//! notifications ([`notify`]: the XDG notification server over D-Bus,
//! the sender's picture cut round) and their sound ([`sound`]), the unread
//! count on the launcher icon ([`badge`]), how long the session has gone
//! without input ([`idle`]), and the desktop entry the shell names us by
//! ([`entry`]). The app decides when to use them.

pub mod badge;
pub mod entry;
pub mod idle;
pub mod notify;
pub mod sound;
