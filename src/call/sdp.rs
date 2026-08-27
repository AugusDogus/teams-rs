//! SDP shaping between `webrtc-rs` and Teams' NGC dialect.
//!
//! Teams keys media with standard DTLS-SRTP (`a=setup`/`a=fingerprint`) but
//! labels the m-line profile `RTP/SAVP` instead of the modern
//! `UDP/TLS/RTP/SAVPF` that `webrtc-rs` emits. It also carries a session-level
//! `b=CT` bandwidth cap. These transforms convert between the two; anything
//! Teams additionally requires we'll learn from a live join and add here.

/// A real, routable IPv4 usable in candidates/connection — not `0.0.0.0`, an
/// IPv6 literal, or CGNAT/Tailscale (`100.64.0.0/10`).
fn usable_ipv4(ip: &str) -> bool {
    let o: Vec<u8> = ip.split('.').filter_map(|p| p.parse().ok()).collect();
    o.len() == 4 && ip != "0.0.0.0" && !(o[0] == 100 && (64..=127).contains(&o[1]))
}

/// A global (non-link-local) IPv6 literal.
fn is_global_ipv6(ip: &str) -> bool {
    ip.contains(':') && !ip.starts_with("fe80") && !ip.starts_with("::")
}

/// The m-line media-transport token Teams expects.
const TEAMS_PROTO: &str = "RTP/SAVP";
/// The token `webrtc-rs` emits for DTLS-SRTP media.
const WEBRTC_PROTO: &str = "UDP/TLS/RTP/SAVPF";

/// Split into lines regardless of CRLF/LF, preserving the original terminator
/// for reassembly.
fn line_sep(sdp: &str) -> &'static str {
    if sdp.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    }
}

/// Rewrite a WebRTC offer into Teams' NGC shape: swap the m-line profile token,
/// add the session bandwidth cap, lowercase the Opus codec name (NGC is
/// case-sensitive), and inject the Teams-specific audio attributes
/// (`x-signaling-fb`, `x-ssrc-range`, `label`, per-payload `rrtr` feedback) the
/// media controller expects.
pub fn to_teams_offer(webrtc_sdp: &str) -> String {
    let sep = line_sep(webrtc_sdp);
    let lines: Vec<&str> = webrtc_sdp.split(sep).collect();

    let ssrc = lines
        .iter()
        .find_map(|l| l.strip_prefix("a=ssrc:"))
        .and_then(|s| s.split_whitespace().next())
        .map(|s| s.to_string());
    // First usable UDP IPv4 candidate, to replace `0.0.0.0` in the connection
    // line (Teams' controller wants a real, routable address there).
    let host_ip = lines.iter().find_map(|l| {
        let f: Vec<&str> = l.strip_prefix("a=candidate:")?.split_whitespace().collect();
        (f.len() >= 6 && f[2].eq_ignore_ascii_case("udp") && usable_ipv4(f[4]))
            .then(|| f[4].to_string())
    });
    let has_opus_fmtp = webrtc_sdp.contains("a=fmtp:111");

    // GStreamer names mids `audio0`/`video1`; Teams (and our join's
    // mediaDescriptions) use numeric mids the controller correlates by. Map each
    // original mid to its m-line index and rewrite `a=mid` + the BUNDLE group.
    let mid_map: std::collections::HashMap<String, String> = lines
        .iter()
        .filter_map(|l| l.strip_prefix("a=mid:"))
        .enumerate()
        .map(|(i, m)| (m.trim().to_string(), i.to_string()))
        .collect();

    let mut out: Vec<String> = Vec::new();
    let mut in_audio = false;
    let mut fmtp_added = has_opus_fmtp;
    for line in lines {
        if let Some(rest) = line.strip_prefix("m=") {
            in_audio = rest.starts_with("audio");
            let mut m = format!("m={}", rest.replacen(WEBRTC_PROTO, TEAMS_PROTO, 1));
            // Match Teams' audio codec set: append comfort-noise, telephone-event
            // and PCMU/PCMA payloads (declared for negotiation; we send Opus).
            if in_audio && m.contains(" 111") && !m.contains(" 13 ") {
                m.push_str(" 13 126 0 8");
            }
            out.push(m);
            continue;
        }
        if let Some(m) = line.strip_prefix("a=mid:") {
            if let Some(num) = mid_map.get(m.trim()) {
                out.push(format!("a=mid:{num}"));
                continue;
            }
        }
        if let Some(g) = line.strip_prefix("a=group:BUNDLE") {
            let mids: Vec<String> = g
                .split_whitespace()
                .map(|m| mid_map.get(m).cloned().unwrap_or_else(|| m.to_string()))
                .collect();
            out.push(format!("a=group:BUNDLE {}", mids.join(" ")));
            continue;
        }
        // Drop attributes Teams' NGC controller doesn't accept, and the
        // transport-cc feedback we can't back with a matching header extension.
        if line == "a=rtcp-mux-only"
            || line == "a=rtcp-rsize"
            || line.ends_with("transport-cc")
        {
            continue;
        }
        // Keep only usable UDP candidates (IPv4/global-IPv6, not TCP, link-local,
        // or CGNAT/Tailscale) — the reference offer used UDP host/srflx; the rest
        // just add rejection risk.
        if let Some(c) = line.strip_prefix("a=candidate:") {
            let f: Vec<&str> = c.split_whitespace().collect();
            let ip_ok = f.get(4).is_some_and(|ip| usable_ipv4(ip) || is_global_ipv6(ip));
            if f.len() >= 5 && (!f[2].eq_ignore_ascii_case("udp") || !ip_ok) {
                continue;
            }
        }
        // Trickle ICE option, right after the ICE credentials.
        if line.starts_with("a=ice-pwd:") {
            out.push(line.to_string());
            out.push("a=ice-options:trickle".to_string());
            continue;
        }
        // Teams' Opus fmtp.
        if line.starts_with("a=fmtp:111") {
            out.push("a=fmtp:111 minptime=10;useinbandfec=1".to_string());
            fmtp_added = true;
            continue;
        }
        // The connection line carries the real host IP, then the Teams audio
        // extensions right after it.
        if in_audio && line.starts_with("c=") {
            match (line.contains("0.0.0.0"), &host_ip) {
                (true, Some(ip)) => out.push(format!("c=IN IP4 {ip}")),
                _ => out.push(line.to_string()),
            }
            out.push("a=x-signaling-fb:* x-message app recv:dsh".to_string());
            if let Some(s) = &ssrc {
                out.push(format!("a=x-ssrc-range:{s}-{s}"));
            }
            out.push("a=label:main-audio".to_string());
            continue;
        }
        // NGC wants lowercase `opus`.
        let line = line.replace("OPUS/", "opus/");
        out.push(line.clone());
        if line.starts_with("s=") && !webrtc_sdp.contains("b=CT:") {
            out.push("b=CT:4000".to_string());
        }
        // Reduced-size RTCP feedback, Opus fmtp, and the extra codecs' rtpmaps,
        // matching Teams' offer.
        if in_audio && line.starts_with("a=rtpmap:111 opus") {
            out.push("a=rtcp-fb:111 rrtr".to_string());
            if !fmtp_added {
                out.push("a=fmtp:111 minptime=10;useinbandfec=1".to_string());
                fmtp_added = true;
            }
            out.push("a=rtpmap:13 CN/8000".to_string());
            out.push("a=rtpmap:126 telephone-event/8000".to_string());
            out.push("a=rtpmap:0 PCMU/8000".to_string());
            out.push("a=rtpmap:8 PCMA/8000".to_string());
        }
    }
    out.join(sep)
}

/// Rewrite a Teams answer back into the profile `webrtc-rs` accepts, so it can
/// be handed to `set_remote_description`.
pub fn from_teams_answer(teams_sdp: &str) -> String {
    let sep = line_sep(teams_sdp);
    teams_sdp
        .split(sep)
        .map(|line| {
            if line.starts_with("m=") {
                line.replacen(TEAMS_PROTO, WEBRTC_PROTO, 1)
            } else {
                line.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(sep)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CAPTURED_OFFER: &str = include_str!("../../tests/fixtures/offer.sdp");

    #[test]
    fn captured_teams_offer_uses_the_savp_profile() {
        // Ground-truth: confirm the token we translate to is what Teams sends.
        assert!(CAPTURED_OFFER.contains("m=audio"));
        for line in CAPTURED_OFFER.lines().filter(|l| l.starts_with("m=")) {
            assert!(
                line.contains(TEAMS_PROTO),
                "captured m-line missing Teams proto: {line}"
            );
            assert!(!line.contains(WEBRTC_PROTO));
        }
        assert!(CAPTURED_OFFER.contains("b=CT:"));
    }

    #[test]
    fn transform_swaps_profile_and_adds_bandwidth() {
        let webrtc = "v=0\r\no=- 1 2 IN IP4 127.0.0.1\r\ns=-\r\nt=0 0\r\n\
             m=audio 9 UDP/TLS/RTP/SAVPF 111\r\na=rtpmap:111 opus/48000/2\r\n";
        let teams = to_teams_offer(webrtc);
        assert!(teams.contains("m=audio 9 RTP/SAVP 111"));
        assert!(!teams.contains("UDP/TLS/RTP/SAVPF"));
        assert!(teams.contains("b=CT:4000"));
    }

    #[test]
    fn answer_transform_round_trips_the_profile() {
        let teams_answer = "m=audio 9 RTP/SAVP 111\r\na=setup:active\r\n";
        let webrtc = from_teams_answer(teams_answer);
        assert!(webrtc.contains("m=audio 9 UDP/TLS/RTP/SAVPF 111"));
    }
}
