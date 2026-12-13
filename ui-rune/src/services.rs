//! What the window reaches outside itself: the backend (offline, or a
//! client on the network, an observer's or the live copy's) and the cache
//! conversations are first read from.

mod writer;
pub(crate) use writer::{Snapshot, Writer};

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;

use rune::{AppHandle, Tx};
use serde::de::DeserializeOwned;
use teams_core::api::{Mode, TeamsClient};
use teams_core::store;

use crate::state::Teams;

/// Native requests move onto Tokio. The offline web target never starts
/// them, and the browser's fetch futures are local to its JS thread.
#[cfg(not(target_arch = "wasm32"))]
pub trait Request: Future + Send {}
#[cfg(not(target_arch = "wasm32"))]
impl<F: Future + Send> Request for F {}
#[cfg(target_arch = "wasm32")]
pub use std::future::Future as Request;

/// The window's services, beside its model and UI state.
pub struct Services {
    pub backend: Backend,
    /// How an offline window judges a write it would ask for: as an
    /// observer's client would (only messages in the notes chat), as
    /// `gate.rs` and the notice judge it, so the composer refuses offline
    /// what an observer's would, before anything changes. Tests of the
    /// live copy's composer judge as the live copy, feeding the client's
    /// answers in by hand.
    pub offline_mode: Mode,
    pub cache: Cache,
    /// The writes the client refused, so none is asked for twice.
    pub writes: Writes,
    /// Notifications, their sound, the launcher badge and the idle time:
    /// the live copy's (`desktop.rs`).
    pub desktop: crate::desktop::Desktop,
    /// The MCP server, while this copy serves, and the agents waiting to
    /// be let in (`mcp.rs`).
    pub mcp: crate::mcp::Mcp,
    /// How the live copy signs out (`menus::presence`).
    pub sign_out: crate::menus::SignOut,
}

/// How the window reaches Teams.
pub enum Backend {
    /// It doesn't: everything shown comes from the cache. Scenes, `--snap`,
    /// `--tree`, `TEAMS_OFFLINE=1` and every test run this way.
    Offline,
    /// It reads the service, as an observer beside the GPUI app or as the
    /// live copy.
    Online(Online),
}

/// The network side of an online window.
pub struct Online {
    pub(crate) writer: Option<Writer>,
    /// Results come back to the window through it.
    pub app: AppHandle<Teams>,
    pub rt: tokio::runtime::Handle,
    /// An observer's client (`TeamsClient::new_observer`), which reads and
    /// refuses every write but those to the notes chat; or the live copy's
    /// (`TeamsClient::new`).
    pub client: Arc<TeamsClient>,
    /// Which copy this is.
    pub role: Role,
    /// Whether the network has started (after the first frame).
    pub started: bool,
    /// The push channel's commands, held so the channel stays open. An
    /// observer never sends one; the live copy says whether the user is
    /// here.
    pub push_commands: Option<tokio::sync::mpsc::UnboundedSender<teams_core::realtime::Command>>,
    /// The push channel's endpoint id, once it runs: presence
    /// subscriptions and the live copy's presence endpoint name it.
    pub push_endpoint: Option<String>,
    /// What the live copy last told the push channel of the user's being
    /// here.
    pub activity_reported: Option<bool>,
}

impl Online {
    /// An online window's network before it starts.
    pub fn new(app: AppHandle<Teams>, rt: tokio::runtime::Handle, client: Arc<TeamsClient>, role: Role) -> Online {
        Online { writer: None, app, rt, client, role, started: false, push_commands: None, push_endpoint: None, activity_reported: None }
    }
}

/// Which copy an online window is (`crate::Mode`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Role {
    /// Beside the GPUI app: it reads the service and changes nothing
    /// there, nor in the state it shares. `live_refused` is why it isn't
    /// live when `TEAMS_RUNE_LIVE=1` asked it to be.
    Observer { live_refused: Option<String> },
    /// The one live copy, holding the live lock.
    Live,
}

impl Services {
    pub(crate) fn writer(&self) -> Option<&Writer> {
        match &self.backend {
            Backend::Online(online) => online.writer.as_ref(),
            Backend::Offline => None,
        }
    }

    /// Run `request` with the client on the runtime and hand its result to
    /// `done` on the UI thread, which returns whether the view changed.
    /// Offline nothing runs; the return says whether `request` went out.
    #[cfg(target_arch = "wasm32")]
    pub fn spawn<T, F>(&self, _: impl FnOnce(Arc<TeamsClient>) -> F, _: impl FnOnce(&mut Teams, T, &mut Tx) -> bool) -> bool
    where
        F: Future<Output = T>,
    {
        false
    }

    #[cfg(not(target_arch = "wasm32"))]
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

    /// Whether the client takes `change`: an observer's refuses every one
    /// but a message in the notes chat (teams-core's gate, judged before
    /// anything is asked of it). Offline nothing goes out, and a change is
    /// judged as [`Services::offline_mode`] has it.
    pub fn permits(&self, change: teams_core::api::Change<'_>) -> bool {
        self.write_mode().permits(change)
    }

    pub fn write_mode(&self) -> &Mode {
        match &self.backend {
            Backend::Online(online) => online.client.mode(),
            Backend::Offline => &self.offline_mode,
        }
    }

    pub fn canary(&self) -> Option<&teams_core::api::gate::Canary> {
        match self.write_mode() {
            Mode::Canary(canary) => Some(canary),
            _ => None,
        }
    }

    /// Whether this is the live copy.
    pub fn live(&self) -> bool {
        matches!(&self.backend, Backend::Online(online) if online.role == Role::Live)
    }

    /// The meeting window's services beside these: the same client on the
    /// same runtime, its results coming back through `app` (that
    /// window's), the same cache read. The push channel, the notifier, the
    /// badge and the MCP server stay this window's; its network is already
    /// running, so the meeting window starts none.
    pub fn sibling(&self, app: AppHandle<Teams>) -> Services {
        let backend = match &self.backend {
            Backend::Offline => Backend::Offline,
            Backend::Online(online) => {
                let mut sibling = Online::new(app, online.rt.clone(), online.client.clone(), online.role.clone());
                sibling.writer = online.writer.clone();
                sibling.started = true;
                sibling.push_endpoint = online.push_endpoint.clone();
                Backend::Online(sibling)
            }
        };
        Services {
            backend,
            offline_mode: self.offline_mode.clone(),
            cache: self.cache.clone(),
            writes: Writes::default(),
            desktop: Default::default(),
            mcp: Default::default(),
            sign_out: Default::default(),
        }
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

/// Where the cached sidebar and transcripts are read from. Only the live
/// copy writes to it: its prefs.json (`prefs::write`) and the caches it
/// shares with teams-client (`Cache::save`, `sync::persist`).
#[derive(Clone)]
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

    /// The cache file `name`'s bytes: `None` when there is no such file,
    /// an error when it is there but couldn't be read.
    pub fn read(&self, name: &str) -> std::io::Result<Option<Vec<u8>>> {
        match self {
            Cache::Disk(dir) => match std::fs::read(dir.join(name)) {
                Ok(bytes) => Ok(Some(bytes)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(e),
            },
            Cache::Fixtures(files) => Ok(files.get(name).map(|text| text.clone().into_bytes())),
        }
    }

    /// Write `value` as the cache file `name`, whole or not at all (another
    /// process reading it finds the old file or the new, never half of
    /// one): only from a process that persists the state it shares
    /// (`TEAMS_NO_PERSIST`, or a read-only copy, never does). Fixtures in
    /// memory take the new text, as a file would.
    pub fn save<T: serde::Serialize + ?Sized>(&mut self, name: &str, value: &T) -> Result<(), SaveError> {
        let bytes = serde_json::to_vec(value).map_err(|e| SaveError::Io(std::io::Error::other(e)))?;
        match self {
            Cache::Disk(dir) => {
                if !store::persists() {
                    return Err(SaveError::NotPersisting);
                }
                store::write_atomic(&dir.join(name), &bytes).map_err(SaveError::Io)
            }
            Cache::Fixtures(files) => {
                files.insert(name.to_owned(), String::from_utf8_lossy(&bytes).into_owned());
                Ok(())
            }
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

/// Why a cache file wasn't written.
#[derive(Debug)]
pub enum SaveError {
    /// This process writes none of the files it shares with teams-client
    /// (`TEAMS_NO_PERSIST`, or a read-only copy).
    NotPersisting,
    Io(std::io::Error),
}

impl std::fmt::Display for SaveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SaveError::NotPersisting => write!(f, "this process writes none of the files it shares with teams-client (TEAMS_NO_PERSIST or a read-only copy)"),
            SaveError::Io(e) => write!(f, "couldn't be written ({e}); the file is as it was"),
        }
    }
}
