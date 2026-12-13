use crate::Teams;

pub const DEFAULT_PORT: u16 = 7325;

#[derive(Default)]
pub struct Mcp;

pub fn waiting(_: &mut Teams, _: &[&str]) {}
pub fn approval_card(_: &Teams) -> Option<rune::El> {
    None
}

impl Teams {
    pub fn start_mcp(&mut self) {}
    pub fn stop_mcp(&mut self) {}
    pub fn mcp_serving(&self) -> bool {
        false
    }
    pub fn revoke_served_agent(&mut self, _: &str, _: &str) -> bool {
        false
    }
}
