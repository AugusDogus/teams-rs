use crate::Teams;

#[derive(Default)]
pub struct Mcp;

pub fn waiting(_: &mut Teams, _: &[&str]) {}
pub fn approval_card(_: &Teams) -> Option<rune::El> {
    None
}

impl Teams {
    pub fn start_mcp(&mut self) {}
    pub fn stop_mcp(&mut self) {}
    pub fn mcp_endpoint(&self) -> Option<Result<u16, &str>> {
        None
    }
    pub fn revoke_served_agent(&mut self, name: &str, linked_at: &str) -> bool {
        // Only the two example grants exist here. Keep revocations across
        // settings visits without starting a server or opening a file.
        let crate::Cache::Fixtures(files) = &mut self.svc.cache else { return false };
        let crate::Agents::Listed(list) = &self.ui.settings.agents else { return false };
        let agents: Vec<_> = list.iter()
            .filter(|a| a.client_name != name || a.linked_at != linked_at)
            .map(|a| serde_json::json!({"client_name": a.client_name, "linked_at": a.linked_at}))
            .collect();
        files.insert(crate::settings::agents::FILE.into(), serde_json::json!({"agents": agents}).to_string());
        true
    }
}
