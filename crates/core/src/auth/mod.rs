pub mod accounts;
mod cookies;
#[cfg_attr(target_os = "macos", path = "login_macos.rs")]
#[cfg_attr(windows, path = "login_windows.rs")]
pub mod login;
pub mod session;
#[cfg(target_os = "linux")]
mod webkit;
pub mod tokens;

pub use accounts::{AccountMeta, AccountRegistry};
pub use login::{interactive_login, interactive_login_to};
pub use session::{Session, SessionLocation};
pub use tokens::{bootstrap_session, bootstrap_session_at, TokenManager};
