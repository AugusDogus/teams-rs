//! A relay address of our own on the Teams media relay, offered beside the
//! host and server-reflexive ones as the official client offers one: when
//! neither side can reach the other directly, the relay forwards. TURN
//! (RFC 8656) is turn-client-proto's, sans-IO; this drives it over the
//! media socket, whose datagrams from the relay it takes and whose
//! datagrams to a peer from the relayed address it wraps.
//!
//! The relay's credentials come from the calling service (`trap/tokens`,
//! realm `rtcmedia`), valid a week; the warm calling session fetches them
//! and a media session reads them from here.

use std::net::{SocketAddr, UdpSocket};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use teams_core::expiry::Expiry;
use turn_client_proto::api::{TurnClientApi, TurnConfig, TurnEvent, TurnRecvRet};
use turn_client_proto::stun::agent::Transmit;
use turn_client_proto::types::{TransportType, TurnCredentials};
use turn_client_proto::udp::TurnClientUdp;

/// The Teams media relay (the web client's `MDN_TRAP` gateway).
pub const GATEWAY: &str = "gateway-world.az.relay.teams.cloud.microsoft:3478";
const TOKENS_URL: &str = "https://teams.cloud.microsoft/trap/tokens";

/// The relay's long-term credentials. Never logged.
#[derive(Clone)]
pub struct RelayCredentials {
    username: String,
    password: String,
}

static CREDENTIALS: Mutex<Option<(RelayCredentials, Expiry)>> = Mutex::new(None);

/// Keep credentials for a media session to use until they run out (an
/// hour short of what the service says, so none is used at its edge).
pub fn remember(credentials: RelayCredentials, lasts: Duration) {
    let until = Expiry::after(lasts.saturating_sub(Duration::from_secs(3600)));
    if let Ok(mut slot) = CREDENTIALS.lock() {
        *slot = Some((credentials, until));
    }
}

/// The credentials, while they last.
pub fn credentials() -> Option<RelayCredentials> {
    let slot = CREDENTIALS.lock().ok()?;
    slot.as_ref().filter(|(_, until)| until.outlasts(Duration::ZERO)).map(|(c, _)| c.clone())
}

/// Whether credentials are held and fresh, so the warm session asks again
/// only when they are not.
pub fn have_credentials() -> bool {
    credentials().is_some()
}

/// The relay's credentials from the calling service, and how long they last.
pub async fn fetch(http: &reqwest::Client, skype_token: &str) -> Result<(RelayCredentials, Duration)> {
    let resp = http
        .get(TOKENS_URL)
        .header("x-skypetoken", skype_token)
        .header("api-version", "2")
        .header("Accept", "application/json")
        .send()
        .await
        .context("relay credentials request")?;
    let status = resp.status();
    if !status.is_success() {
        bail!("relay credentials returned {status}");
    }
    let v: serde_json::Value = resp.json().await.context("parsing the relay credentials")?;
    let token = v.pointer("/tokens/0").context("the relay credentials name no token")?;
    let field = |k: &str| token.get(k).and_then(|x| x.as_str()).filter(|s| !s.is_empty()).map(str::to_string);
    let credentials = RelayCredentials {
        username: field("username").context("the relay token has no username")?,
        password: field("password").context("the relay token has no password")?,
    };
    let lasts = Duration::from_secs(v.get("expires").and_then(|x| x.as_u64()).unwrap_or(86_400));
    Ok((credentials, lasts))
}

/// The server to allocate at: the one a gateway redirects an allocation
/// to (its 300 Try Alternate answer's ALTERNATE-SERVER), else the gateway
/// that answered. Every gateway is asked with one unauthenticated
/// Allocate, three times over (a datagram may be lost); `None` when none
/// says anything within a second.
fn allocation_server(socket: &UdpSocket, gateways: &[SocketAddr]) -> Option<SocketAddr> {
    let mut tx = [0u8; 12];
    tx.copy_from_slice(&uuid::Uuid::new_v4().as_bytes()[..12]);
    let mut req = Vec::with_capacity(28);
    // Allocate request, 8 bytes of attributes: REQUESTED-TRANSPORT, UDP.
    req.extend_from_slice(&[0x00, 0x03, 0x00, 0x08, 0x21, 0x12, 0xA4, 0x42]);
    req.extend_from_slice(&tx);
    req.extend_from_slice(&[0x00, 0x19, 0x00, 0x04, 17, 0, 0, 0]);
    let _ = socket.set_read_timeout(Some(Duration::from_millis(50)));
    let started = Instant::now();
    let mut asks = [0u64, 200, 500].into_iter().peekable();
    let mut buf = [0u8; 1500];
    while started.elapsed() < Duration::from_secs(1) {
        if asks.next_if(|at| started.elapsed() >= Duration::from_millis(*at)).is_some() {
            for gateway in gateways {
                let _ = socket.send_to(&req, gateway);
            }
        }
        let Ok((n, from)) = socket.recv_from(&mut buf) else { continue };
        if !gateways.contains(&from) || n < 20 || buf[8..20] != tx {
            continue;
        }
        return Some(redirect_target(&buf[..n]).unwrap_or(from));
    }
    None
}

/// The ALTERNATE-SERVER of an Allocate error answer that is a 300.
fn redirect_target(msg: &[u8]) -> Option<SocketAddr> {
    // An Allocate error response.
    if msg.len() < 20 || msg[0..2] != [0x01, 0x13] {
        return None;
    }
    let mut attrs = &msg[20..];
    let (mut code, mut alternate) = (None, None);
    while attrs.len() >= 4 {
        let kind = u16::from_be_bytes([attrs[0], attrs[1]]);
        let len = u16::from_be_bytes([attrs[2], attrs[3]]) as usize;
        let value = attrs.get(4..4 + len)?;
        match kind {
            0x0009 if value.len() >= 4 => code = Some(u16::from(value[2] & 0x07) * 100 + u16::from(value[3])),
            0x8023 if value.len() >= 8 && value[1] == 0x01 => {
                alternate = Some(SocketAddr::from(([value[4], value[5], value[6], value[7]], u16::from_be_bytes([value[2], value[3]]))));
            }
            _ => {}
        }
        attrs = attrs.get(4 + (len + 3) / 4 * 4..).unwrap_or_default();
    }
    (code == Some(300)).then_some(alternate).flatten()
}

/// What a datagram from the network was.
pub enum Received {
    /// A peer's datagram the relay forwarded to us.
    Peer { from: SocketAddr, data: Vec<u8> },
    /// The relay's own business (a refresh's answer, a permission's).
    Handled,
    /// Not the relay's: the caller's to handle.
    NotOurs,
}

/// Why a relayed address was not had.
#[derive(Debug)]
pub enum NoRelay {
    /// The gateway's name gave no address, now or at any earlier lookup.
    NoGateway,
    /// Neither gateway nor relay said anything in time.
    Unanswered,
    /// The relay answered, and not with an allocation.
    Refused(String),
    /// The media socket would not say where it is.
    Socket(std::io::Error),
}

impl NoRelay {
    /// Whether asking again may fare better: the relay or the resolver
    /// was out of reach, where one that refused will refuse again.
    pub fn may_pass(&self) -> bool {
        matches!(self, NoRelay::NoGateway | NoRelay::Unanswered)
    }
}

impl std::fmt::Display for NoRelay {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NoRelay::NoGateway => write!(f, "the relay's name ({GATEWAY}) did not resolve, and no earlier lookup's address is kept"),
            NoRelay::Unanswered => write!(f, "the relay gave no allocation within 3 s"),
            NoRelay::Refused(why) => write!(f, "the relay refused an allocation ({why})"),
            NoRelay::Socket(e) => write!(f, "the media socket's address: {e}"),
        }
    }
}

impl std::error::Error for NoRelay {}

/// An allocation on the relay, over the media socket.
pub struct Relay {
    client: TurnClientUdp,
    /// The clock turn-client-proto counts from.
    base: Instant,
    relayed: SocketAddr,
}

impl Relay {
    /// Allocate a relayed address through one of `gateways` (the
    /// addresses of `GATEWAY`, see `lookup`), waiting for it up to three
    /// seconds: done on the media socket before its loop starts, so
    /// nothing else reads from it meanwhile.
    pub fn allocate(socket: &UdpSocket, credentials: &RelayCredentials, gateways: &[SocketAddr]) -> Result<Self, NoRelay> {
        let local = socket.local_addr().map_err(NoRelay::Socket)?;
        let first = *gateways.first().ok_or(NoRelay::NoGateway)?;
        // The world gateway answers an allocation with 300 Try Alternate
        // and the regional relay to use, a redirect turn-client-proto
        // doesn't follow (RFC 8656 §10); ask it first, and allocate there.
        let server = allocation_server(socket, gateways).unwrap_or(first);
        log::debug!("relay: allocating at {server}");
        let config = TurnConfig::new(TurnCredentials::new(&credentials.username, &credentials.password));
        let mut relay = Relay { client: TurnClientUdp::allocate(local, server, config), base: Instant::now(), relayed: local };
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut buf = [0u8; 1500];
        while Instant::now() < deadline {
            relay.flush(socket);
            while let Some(event) = relay.client.poll_event() {
                match event {
                    TurnEvent::AllocationCreated(_, addr) => {
                        relay.relayed = addr;
                        return Ok(relay);
                    }
                    TurnEvent::AllocationCreateFailed(family) => return Err(NoRelay::Refused(format!("{family:?}"))),
                    other => log::debug!("relay: {other:?}"),
                }
            }
            let _ = socket.set_read_timeout(Some(Duration::from_millis(100)));
            if let Ok((n, from)) = socket.recv_from(&mut buf) {
                let now = relay.now();
                let _ = relay.client.recv(Transmit::new(&buf[..n], TransportType::Udp, from, local), now);
            }
        }
        Err(NoRelay::Unanswered)
    }

    /// The address the relay forwards to us from.
    pub fn relayed(&self) -> SocketAddr {
        self.relayed
    }

    fn now(&self) -> turn_client_proto::stun::Instant {
        turn_client_proto::stun::Instant::from_std(self.base)
    }

    /// Send whatever the client has queued (its requests, refreshes and
    /// permissions) to the relay.
    fn flush(&mut self, socket: &UdpSocket) {
        let now = self.now();
        while let Some(t) = self.client.poll_transmit(now) {
            if let Err(e) = socket.send_to(t.data.as_ref(), t.to) {
                log::debug!("relay send to {}: {e}", t.to);
            }
        }
    }

    /// Send `data` to `peer` through the relay, asking for a permission
    /// for the peer first if it has none (ICE resends what is lost while
    /// one is made).
    pub fn send(&mut self, socket: &UdpSocket, peer: SocketAddr, data: &[u8]) {
        let now = self.now();
        if !self.client.have_permission(TransportType::Udp, peer.ip()) {
            if let Err(e) = self.client.create_permission(TransportType::Udp, peer.ip(), now) {
                log::debug!("relay permission for {}: {e:?}", peer.ip());
            }
        }
        match self.client.send_to(TransportType::Udp, peer, data, now) {
            Ok(Some(t)) => {
                let t = t.build();
                if let Err(e) = socket.send_to(&t.data, t.to) {
                    log::debug!("relay send to {}: {e}", t.to);
                }
            }
            Ok(None) => {}
            Err(e) => log::debug!("relay send to {peer}: {e:?}"),
        }
        self.flush(socket);
    }

    /// Take a datagram that came to the media socket.
    pub fn recv(&mut self, socket: &UdpSocket, from: SocketAddr, data: &[u8]) -> Received {
        let now = self.now();
        let local = self.client.local_addr();
        let received = match self.client.recv(Transmit::new(data, TransportType::Udp, from, local), now) {
            TurnRecvRet::PeerData(d) => Received::Peer { from: d.peer, data: d.data().to_vec() },
            TurnRecvRet::Handled => Received::Handled,
            TurnRecvRet::Ignored(_) => Received::NotOurs,
            TurnRecvRet::PeerIcmp { .. } => Received::Handled,
        };
        self.tick(socket);
        received
    }

    /// Keep the allocation and its permissions alive: run the client's
    /// timers, send what they queue, and log what fails.
    pub fn tick(&mut self, socket: &UdpSocket) {
        let now = self.now();
        let _ = self.client.poll(now);
        self.flush(socket);
        while let Some(event) = self.client.poll_event() {
            match event {
                TurnEvent::PermissionCreateFailed(_, ip) => log::info!("relay: no permission for {ip}"),
                TurnEvent::AllocationCreateFailed(_) => log::warn!("relay: the allocation was lost"),
                other => log::debug!("relay: {other:?}"),
            }
        }
    }

    /// Give the allocation back.
    pub fn release(&mut self, socket: &UdpSocket) {
        let now = self.now();
        if self.client.delete(now).is_ok() {
            self.flush(socket);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::redirect_target;

    #[test]
    fn a_gateways_try_alternate_names_the_relay_to_use() {
        // 300 Try Alternate, as the Teams gateway answered on 2026-10-30
        // (its nonce and realm left out), naming 52.112.1.2:3478.
        let mut msg = vec![0x01, 0x13, 0x00, 0x24, 0x21, 0x12, 0xA4, 0x42];
        msg.extend_from_slice(&[7; 12]);
        msg.extend_from_slice(&[0x00, 0x09, 0x00, 0x11, 0, 0, 3, 0]);
        msg.extend_from_slice(b"Try Alternate\0\0\0");
        msg.extend_from_slice(&[0x80, 0x23, 0x00, 0x08, 0x00, 0x01, 0x0D, 0x96, 52, 112, 1, 2]);
        assert_eq!(redirect_target(&msg), Some("52.112.1.2:3478".parse().expect("address")));
        // Any other answer is not a redirect.
        msg[26] = 4;
        assert_eq!(redirect_target(&msg), None);
        assert_eq!(redirect_target(&[0x01, 0x03, 0, 0]), None);
    }
}
