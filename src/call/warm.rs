//! A warm calling session: the parts of call setup that don't depend on which
//! call you're joining, kept alive across the app session so a join is just
//! epconv + offer + answer (~2s, like the Electron client) instead of also
//! minting a Skype token, opening a calling Trouter, and registering (~4s).
//!
//! Holds: the calling authz (Skype token + region), the calling Trouter
//! connection (its `surl` and a broadcast of pushed frames), and the registrar
//! registration. Anything that dies or ages out is rebuilt on next use.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use tokio::sync::{broadcast, Mutex};

use crate::api::models::CallingAuth;
use crate::api::TeamsClient;
use crate::auth::TokenManager;

/// Re-mint the authz + registration after this long (registration TTL is 1h).
const MAX_AGE: Duration = Duration::from_secs(45 * 60);

/// What a call needs from the warm session.
#[derive(Clone)]
pub struct Warm {
    pub auth: CallingAuth,
    pub controller_region: String,
    pub surl: String,
    /// Every frame pushed over the calling Trouter; calls filter by their
    /// own callAgent guid.
    pub frames: broadcast::Sender<String>,
    obtained_at: Instant,
    trouter_alive: Arc<AtomicBool>,
}

impl Warm {
    fn is_fresh(&self) -> bool {
        self.trouter_alive.load(Ordering::Relaxed) && self.obtained_at.elapsed() < MAX_AGE
    }
}

/// Owner of the warm state. Cheap to clone/share; `get` rebuilds as needed.
#[derive(Default)]
pub struct CallingSession {
    inner: Mutex<Option<Warm>>,
}

impl CallingSession {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Establish the warm state in the background (call at app start).
    pub fn prewarm(self: &Arc<Self>, rt: &tokio::runtime::Handle, tokens: Arc<TokenManager>) {
        let me = self.clone();
        rt.spawn(async move {
            match me.get(&tokens).await {
                Ok(_) => log::info!("calling session warm"),
                Err(e) => log::warn!("calling session prewarm failed: {e:#}"),
            }
        });
    }

    /// The warm state, (re)built if missing, stale, or its Trouter died.
    pub async fn get(&self, tokens: &Arc<TokenManager>) -> Result<Warm> {
        let mut guard = self.inner.lock().await;
        if let Some(w) = guard.as_ref() {
            if w.is_fresh() {
                return Ok(w.clone());
            }
            log::info!("calling session stale; rebuilding");
        }
        let w = build(tokens).await?;
        *guard = Some(w.clone());
        Ok(w)
    }
}

async fn build(tokens: &Arc<TokenManager>) -> Result<Warm> {
    let client = TeamsClient::new(tokens.clone());
    let http = reqwest::Client::new();
    let (frames, _keep) = broadcast::channel::<String>(512);
    let alive = Arc::new(AtomicBool::new(true));
    let (auth, surl) = tokio::join!(
        client.authorize_calling(),
        super::session::connect_calling_trouter(tokens, frames.clone(), alive.clone()),
    );
    let auth = auth.context("authz")?;
    let surl = surl?;
    let controller_region = auth
        .call_controller_url
        .as_deref()
        .and_then(|u| u.strip_prefix("https://"))
        .and_then(|u| u.split('.').next())
        .unwrap_or("noam")
        .to_string();
    let registration_id = uuid::Uuid::new_v4().to_string();
    super::session::register(&http, tokens, &registration_id, &surl).await?;
    Ok(Warm {
        auth,
        controller_region,
        surl,
        frames,
        obtained_at: Instant::now(),
        trouter_alive: alive,
    })
}
