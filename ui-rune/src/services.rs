//! What the window reaches outside itself: the backend (offline, or an
//! observer's client on the network) and the cache conversations are first
//! read from.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;

use rune::{AppHandle, Tx};
use serde::de::DeserializeOwned;
use teams_core::api::TeamsClient;
use teams_core::store;

use crate::state::Teams;

/// The window's services, beside its model and UI state.
pub struct Services {
    pub backend: Backend,
    pub cache: Cache,
    /// The writes the client refused, so none is asked for twice.
    pub writes: Writes,
}

/// How the window reaches Teams.
pub enum Backend {
    /// It doesn't: everything shown comes from the cache. Scenes, `--snap`,
    /// `--tree`, `TEAMS_OFFLINE=1` and every test run this way.
    Offline,
    /// It reads the service as an observer beside the GPUI app.
    Online(Online),
}

/// The network side of an observer window.
pub struct Online {
    /// Results come back to the window through it.
    pub app: AppHandle<Teams>,
    pub rt: tokio::runtime::Handle,
    /// An observer's client (`TeamsClient::new_observer`): it reads, and
    /// refuses every write but those to the notes chat.
    pub client: Arc<TeamsClient>,
    /// Whether the network has started (after the first frame).
    pub started: bool,
    /// The push channel's commands, held so the channel stays open. Never
    /// sent: an observer never reports the user's activity.
    pub push_commands: Option<tokio::sync::mpsc::UnboundedSender<teams_core::realtime::Command>>,
    /// The push channel's endpoint id, once it runs: presence
    /// subscriptions name it.
    pub push_endpoint: Option<String>,
}

impl Services {
    /// Run `request` with the client on the runtime and hand its result to
    /// `done` on the UI thread, which returns whether the view changed.
    /// Offline nothing runs; the return says whether `request` went out.
    pub fn spawn<T, F>(&self, request: impl FnOnce(Arc<TeamsClient>) -> F, done: impl FnOnce(&mut Teams, T, &mut Tx) -> bool + Send + 'static) -> bool
    where
        F: Future<Output = T> + Send + 'static,
        T: Send + 'static,
    {
        let Backend::Online(online) = &self.backend else { return false };
        let fut = request(online.client.clone());
        let app = online.app.clone();
        online.rt.spawn(async move {
            let result = fut.await;
            app.update_if(move |s, tx| done(s, result, tx));
        });
        true
    }

    pub fn online(&self) -> bool {
        matches!(self.backend, Backend::Online(_))
    }
}

/// A kind of write the window asks the client for. An observer's client
/// refuses each (`teams_core::api::Refused`); the first refusal is logged
/// by the client's gate, and the window asks for that kind no more.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Write {
    /// The consumption horizon of the chat being read.
    ReadMark,
}

#[derive(Default)]
pub struct Writes {
    refused: HashSet<Write>,
}

impl Writes {
    /// Whether `write` may still be asked for.
    pub fn allowed(&self, write: Write) -> bool {
        !self.refused.contains(&write)
    }

    /// The client refused `write`: ask for it no more.
    pub fn refuse(&mut self, write: Write) {
        self.refused.insert(write);
    }
}

/// Where the cached sidebar and transcripts are read from. Nothing is ever
/// written to either.
pub enum Cache {
    /// A directory of cache files: the GPUI app's (teams-core's
    /// `store::cache_root`, `~/.cache/teams-client`). Only read, never
    /// created.
    Disk(PathBuf),
    /// Files held in memory by name (`sidebar.json`, `msg-<key>.json`):
    /// scenes and tests, which never read the disk, so they draw the same
    /// anywhere.
    Fixtures(HashMap<String, String>),
}

impl Cache {
    /// The cache file `name` parsed, or `None` when it is missing or
    /// doesn't parse (an older or newer app's shape): either way there is
    /// nothing cached to show, as for the GPUI app.
    pub fn load<T: DeserializeOwned>(&self, name: &str) -> Option<T> {
        match self {
            Cache::Disk(dir) => serde_json::from_slice(&std::fs::read(dir.join(name)).ok()?).ok(),
            Cache::Fixtures(files) => serde_json::from_str(files.get(name)?).ok(),
        }
    }

    /// The name a conversation's cached messages are kept under, as the
    /// GPUI app saves them.
    pub fn messages_file(conv_id: &str) -> String {
        format!("msg-{}.json", store::conv_key(conv_id))
    }

    /// The name a channel's cached replies (by root) are kept under.
    pub fn threads_file(conv_id: &str) -> String {
        format!("threads-{}.json", store::conv_key(conv_id))
    }

    /// Where the GPUI app keeps the pictures it fetched (`img/`), for a
    /// cache on disk; read, never written.
    pub fn images_dir(&self) -> Option<PathBuf> {
        match self {
            Cache::Disk(dir) => Some(dir.join("img")),
            Cache::Fixtures(_) => None,
        }
    }
}
