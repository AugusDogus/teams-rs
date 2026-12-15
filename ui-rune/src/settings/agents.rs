//! The agents teams-client's MCP server has let in, as Settings > Agents
//! lists them: read from its `mcp-auth.json` (in its data directory, or
//! where `TEAMS_MCP_STORE` moves it), never written, and only their names
//! and when they were let in: their tokens' hashes aren't even read.

use crate::services::Cache;

/// The server's store, by its file name.
pub const FILE: &str = "mcp-auth.json";

/// What the store says of the agents let in.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Agents {
    /// Not read yet (Agents hasn't shown).
    #[default]
    NotRead,
    /// No store: the server has let nobody in.
    Missing,
    /// There, but not readable, and why.
    Unreadable(String),
    Listed(Vec<Agent>),
}

/// An agent let in.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Deserialize)]
pub struct Agent {
    pub client_name: String,
    /// RFC 3339.
    pub linked_at: String,
}

#[derive(serde::Deserialize)]
struct Store {
    #[serde(default)]
    agents: Vec<Agent>,
}

/// The agents as the store beside `cache` holds them: a test's fixtures
/// carry it among theirs; on disk it is the server's own.
pub fn read(cache: &Cache) -> Agents {
    let bytes = match cache {
        Cache::Fixtures(files) => Ok(files.get(FILE).map(|text| text.clone().into_bytes())),
        Cache::Disk(_) => {
            let path = std::env::var_os("TEAMS_MCP_STORE").filter(|_| teams_core::store::profile_config().is_none()).map(std::path::PathBuf::from).unwrap_or_else(|| teams_core::store::data_root().join(FILE));
            match std::fs::read(&path) {
                Ok(bytes) => Ok(Some(bytes)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(e.to_string()),
            }
        }
    };
    match bytes {
        Ok(None) => Agents::Missing,
        Ok(Some(bytes)) => match serde_json::from_slice::<Store>(&bytes) {
            Ok(store) => Agents::Listed(store.agents),
            Err(e) => Agents::Unreadable(format!("it doesn't parse ({e})")),
        },
        Err(e) => Agents::Unreadable(format!("it couldn't be read ({e})")),
    }
}

/// When `agent` was let in, in the local time, as the GPUI app writes it
/// ("Oct 30, 2026 at 9:41 AM").
pub fn linked(agent: &Agent) -> String {
    chrono::DateTime::parse_from_rfc3339(&agent.linked_at).map(|d| d.with_timezone(&chrono::Local).format(if teams_core::clock::is_24_hour() { "%b %-d, %Y at %H:%M" } else { "%b %-d, %Y at %-I:%M %p" }).to_string()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_store_lists_names_and_times_only() {
        let store = r#"{"clients":[{"client_id":"fx-c","client_name":"Fixture Agent","redirect_uris":[]}],
            "agents":[{"client_id":"fx-c","client_name":"Fixture Agent","token_hash":"00ff","linked_at":"2026-10-01T09:30:00Z"}]}"#;
        let cache = Cache::Fixtures([(FILE.to_owned(), store.to_owned())].into());
        let Agents::Listed(agents) = read(&cache) else { panic!("listed") };
        assert_eq!(agents, [Agent { client_name: "Fixture Agent".into(), linked_at: "2026-10-01T09:30:00Z".into() }]);
        assert!(linked(&agents[0]).starts_with("Oct 1, 2026 at "));
        assert_eq!(read(&Cache::Fixtures(Default::default())), Agents::Missing);
        assert!(matches!(read(&Cache::Fixtures([(FILE.to_owned(), "{".to_owned())].into())), Agents::Unreadable(_)));
    }
}
