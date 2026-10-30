//! The Teams client's place on the desktop, for either app: desktop
//! notifications ([`notify`]: the XDG notification server over D-Bus,
//! the sender's picture cut round) and their sound ([`sound`]), the unread
//! count on the launcher icon ([`badge`]), how long the session has gone
//! without input ([`idle`]), and the desktop entry the shell names us by
//! ([`entry`]). Nothing here draws or decides; each app says when.

pub mod badge;
pub mod entry;
pub mod idle;
pub mod notify;
pub mod sound;
