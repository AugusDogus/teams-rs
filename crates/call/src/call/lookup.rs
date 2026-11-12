//! The names a call's addresses are asked of (the media relay's gateway, a
//! public STUN server), looked up without a call hanging on the answer:
//! the lookups run together and are waited for only so long, and a name
//! that gives nothing in that time has the addresses its last lookup gave.
//! On 2026-11-12, in a Microsoft outage, the gateway's name did not
//! resolve as a call was answered: the answer offered a LAN address alone
//! and the call never connected.

use std::net::{SocketAddr, ToSocketAddrs};
use std::sync::{mpsc, Mutex};
use std::time::{Duration, Instant};

/// What the last lookup of each name gave.
static KNOWN: Mutex<Vec<(&'static str, Vec<SocketAddr>)>> = Mutex::new(Vec::new());
/// The names being looked up: a resolver that doesn't answer holds its
/// thread for as long as it likes, and a call asking again every few
/// seconds is not to stack one more behind it each time.
static ASKING: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

/// Take `host`'s lookup, unless one is running.
fn begin(host: &'static str) -> bool {
    let Ok(mut asking) = ASKING.lock() else { return false };
    let free = !asking.contains(&host);
    if free {
        asking.push(host);
    }
    free
}

fn end(host: &str) {
    if let Ok(mut asking) = ASKING.lock() {
        asking.retain(|name| *name != host);
    }
}

fn remember(host: &'static str, addrs: Vec<SocketAddr>) {
    let Ok(mut known) = KNOWN.lock() else { return };
    match known.iter_mut().find(|(name, _)| *name == host) {
        Some((_, kept)) => *kept = addrs,
        None => known.push((host, addrs)),
    }
}

fn remembered(host: &str) -> Vec<SocketAddr> {
    let Ok(known) = KNOWN.lock() else { return Vec::new() };
    known.iter().find(|(name, _)| *name == host).map(|(_, addrs)| addrs.clone()).unwrap_or_default()
}

/// Look `host` (`name:port`) up, for as long as the resolver takes: its
/// IPv4 addresses (the media socket is an IPv4 one), kept for the next
/// lookup that fails. Empty when it has none or the lookup fails.
pub fn resolve(host: &'static str) -> Vec<SocketAddr> {
    match host.to_socket_addrs() {
        Ok(addrs) => {
            let addrs: Vec<SocketAddr> = addrs.filter(SocketAddr::is_ipv4).collect();
            if !addrs.is_empty() {
                remember(host, addrs.clone());
            }
            addrs
        }
        Err(e) => {
            log::warn!("lookup of {host}: {e}");
            Vec::new()
        }
    }
}

/// Each name's addresses: looked up now, all at once, and for a name whose
/// lookup gives nothing within `wait`, those its last lookup gave (none
/// when it never had any).
pub fn addrs<const N: usize>(hosts: [&'static str; N], wait: Duration) -> [Vec<SocketAddr>; N] {
    let pending = hosts.map(|host| {
        let (tx, rx) = mpsc::channel();
        // A lookup that can't be started, or is running already, gives
        // nothing here (its sender is dropped), and what is kept is used
        // at once: the one running keeps its answer for the next asking.
        if begin(host) {
            let started = std::thread::Builder::new().name("teams-lookup".into()).spawn(move || {
                let found = resolve(host);
                end(host);
                let _ = tx.send(found);
            });
            if started.is_err() {
                end(host);
            }
        }
        (host, rx)
    });
    let until = Instant::now() + wait;
    pending.map(|(host, rx)| match rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
        Ok(found) if !found.is_empty() => found,
        _ => {
            let kept = remembered(host);
            log::warn!("lookup of {host} gave nothing (waited up to {wait:?}); its last lookup's {} address(es) are used", kept.len());
            kept
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_that_does_not_resolve_has_its_last_lookups_addresses() {
        // (`.invalid` never resolves, RFC 6761.)
        const GONE: &str = "relay.invalid:3478";
        let wait = Duration::from_millis(300);
        assert_eq!(addrs([GONE], wait), [Vec::new()], "none before any lookup gave one");
        let kept: SocketAddr = "192.0.2.7:3478".parse().expect("address");
        remember(GONE, vec![kept]);
        assert_eq!(addrs([GONE], wait), [vec![kept]]);
    }

    #[test]
    fn a_name_that_resolves_is_kept_for_later() {
        const HERE: &str = "localhost:3478";
        let [found] = addrs([HERE], Duration::from_secs(2));
        assert!(found.contains(&"127.0.0.1:3478".parse::<SocketAddr>().expect("address")), "{found:?}");
        assert_eq!(remembered(HERE), found);
    }
}
