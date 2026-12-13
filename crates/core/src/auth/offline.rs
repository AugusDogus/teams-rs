//! The browser build only has fixtures. No credentials, token store or
//! sign-in path exist, so it cannot construct an authenticated client.
pub enum TokenManager {}

impl TokenManager {
    pub async fn token(&self, _: &str) -> anyhow::Result<String> {
        match *self {}
    }

    pub async fn user_id(&self) -> String {
        match *self {}
    }

    pub async fn tenant_id(&self) -> String {
        match *self {}
    }

    pub async fn display_name(&self) -> Option<String> {
        match *self {}
    }
}
