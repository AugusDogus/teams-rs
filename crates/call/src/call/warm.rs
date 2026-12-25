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
use std::time::Duration;

use anyhow::{Context, Result};
use tokio::sync::{broadcast, Mutex};

use crate::api::models::CallingAuth;
use crate::api::TeamsClient;
use crate::auth::TokenManager;
use teams_core::expiry::Expiry;

/// Re-mint the authz + registration after this long (registration TTL is 1h).
const MAX_AGE: Duration = Duration::from_secs(45 * 60);

/// What a call needs from the warm session.
#[derive(Clone)]
pub struct Warm {
    pub auth: CallingAuth,
    pub controller_region: String,
    pub surl: String,
    /// The registrar registration's id: the endpoint a call placed to us
    /// rings, which we then answer as.
    pub registration_id: String,
    /// Every frame pushed over the calling Trouter; calls filter by their
    /// own callAgent guid.
    pub frames: broadcast::Sender<String>,
    expires: Expiry,
    trouter_alive: Arc<AtomicBool>,
}

impl Warm {
    fn is_fresh(&self) -> bool {
        self.trouter_alive.load(Ordering::Relaxed) && self.expires.outlasts(Duration::ZERO)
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

    /// Calls placed to us, as their pushes arrive on the calling Trouter
    /// (kept registered as the web app between calls, so the service rings
    /// this endpoint). The watcher follows the session through rebuilds.
    pub fn watch_incoming(self: &Arc<Self>, rt: &tokio::runtime::Handle, tokens: Arc<TokenManager>) -> tokio::sync::mpsc::UnboundedReceiver<super::IncomingCall> {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let me = self.clone();
        rt.spawn(async move {
            loop {
                let warm = match me.get(&tokens).await {
                    Ok(w) => w,
                    Err(e) => {
                        log::warn!("calling session for incoming calls: {e:#}");
                        tokio::time::sleep(Duration::from_secs(30)).await;
                        continue;
                    }
                };
                let mut frames = warm.frames.subscribe();
                loop {
                    // A quiet minute: look again, in case the session went
                    // stale and was rebuilt with a new socket.
                    match tokio::time::timeout(Duration::from_secs(60), frames.recv()).await {
                        Ok(Ok(frame)) => {
                            if let Some(invite) = super::session::parse_incoming(&frame) {
                                log::info!("incoming call from {} ({})", invite.caller_name, invite.caller_mri);
                                if tx.send(invite).is_err() {
                                    return;
                                }
                            }
                        }
                        Ok(Err(tokio::sync::broadcast::error::RecvError::Lagged(_))) => continue,
                        Ok(Err(_)) => break,
                        Err(_) if warm.is_fresh() => continue,
                        Err(_) => break,
                    }
                }
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
        });
        rx
    }

    /// A fresh warm state whatever the current one's age: for a request the
    /// service refused as unauthorized with the current one.
    pub async fn rebuild(&self, tokens: &Arc<TokenManager>) -> Result<Warm> {
        let mut guard = self.inner.lock().await;
        log::info!("calling session rebuilt on request");
        let w = build(tokens).await?;
        *guard = Some(w.clone());
        Ok(w)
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

/// A new session. Whoever wants one waits for it, a ring included, so it is
/// given up if the service is silent.
async fn build(tokens: &Arc<TokenManager>) -> Result<Warm> {
    tokio::time::timeout(Duration::from_secs(60), build_within(tokens)).await.context("the calling service did not answer for 60 s")?
}

async fn build_within(tokens: &Arc<TokenManager>) -> Result<Warm> {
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
    // The media relay's addresses, looked up while nothing waits on them:
    // a call answered when the name doesn't resolve has these.
    tokio::task::spawn_blocking(|| super::lookup::resolve(super::turn::GATEWAY));
    // The media relay's credentials, for each media session's relayed
    // address; a call without them still has its direct addresses.
    if !super::turn::have_credentials() {
        let fetched = tokio::time::timeout(Duration::from_secs(10), super::turn::fetch(&http, &auth.skype_token)).await;
        match fetched.unwrap_or_else(|_| Err(anyhow::anyhow!("unanswered for 10 s"))) {
            Ok((credentials, lasts)) => {
                super::turn::remember(credentials, lasts);
                log::info!("media relay credentials obtained (for {}h)", lasts.as_secs() / 3600);
            }
            Err(e) => log::warn!("media relay credentials: {e:#}; calls offer no relayed address"),
        }
    }
    Ok(Warm {
        auth,
        controller_region,
        surl,
        registration_id,
        frames,
        expires: Expiry::after(MAX_AGE),
        trouter_alive: alive,
    })
}
