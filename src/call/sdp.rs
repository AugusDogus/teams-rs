//! SDP shaping between standard WebRTC (str0m) and Teams' NGC dialect.
//!
//! Teams keys media with standard DTLS-SRTP (`a=setup`/`a=fingerprint`) but
//! labels the m-line profile `RTP/SAVP` instead of the modern
//! `UDP/TLS/RTP/SAVPF`, wants real ports on every bundled m-line, its own audio
//! attributes (`x-signaling-fb`, `x-ssrc-range`, `label`), and a session-level
//! `b=CT` cap. Its answer likewise needs templating onto our offer before a
//! strict stack will accept it. Everything here was learned against the live
//! media controller.

/// A real, routable IPv4 usable in candidates/connection — not `0.0.0.0`, an
/// IPv6 literal, or CGNAT/Tailscale (`100.64.0.0/10`).
fn usable_ipv4(ip: &str) -> bool {
    let o: Vec<u8> = ip.split('.').filter_map(|p| p.parse().ok()).collect();
    o.len() == 4 && ip != "0.0.0.0" && !(o[0] == 100 && (64..=127).contains(&o[1]))
}

/// A globally-routable IPv6 literal — global unicast (`2000::/3`) only. Excludes
/// link-local (`fe80::`), unique-local/ULA (`fc00::/7`, i.e. `fc`/`fd`, which
/// includes Tailscale's `fd7a:115c::`), and unspecified (`::`). The media
/// controller can't reach non-global addresses, and offering them just adds
/// dead candidates that risk rejection.
fn is_global_ipv6(ip: &str) -> bool {
    if !ip.contains(':') {
        return false;
    }
    let first = ip.split(':').next().unwrap_or("");
    // 2000::/3 → first hextet's high 3 bits are 001 → starts with hex 2 or 3.
    first
        .chars()
        .next()
        .is_some_and(|c| c == '2' || c == '3')
}

/// The m-line media-transport token Teams expects.
const TEAMS_PROTO: &str = "RTP/SAVP";
/// The token standard WebRTC stacks emit for DTLS-SRTP media.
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
    // Take the IP *and* port from the first usable UDP host candidate. Teams'
    // `RTP/SAVP` dialect puts the real RTP port on every (bundled) m-line and a
    // real IP on every c-line — unlike modern WebRTC, which uses port 9 on the
    // BUNDLE-tag m-line and port 0 (`a=bundle-only`) on the rest. A port-0 m-line
    // reads as *disabled*, which contradicts the recvonly channels we declare in
    // the join's `mediaDescriptions` and makes the media controller reject the
    // offer (MediaCreationFailure / "resolve ownership").
    let host = lines.iter().find_map(|l| {
        let f: Vec<&str> = l.strip_prefix("a=candidate:")?.split_whitespace().collect();
        (f.len() >= 6 && f[2].eq_ignore_ascii_case("udp") && usable_ipv4(f[4]))
            .then(|| (f[4].to_string(), f[5].to_string()))
    });
    let host_ip = host.as_ref().map(|(ip, _)| ip.clone());
    let host_port = host.as_ref().map(|(_, p)| p.clone());
    let has_opus_fmtp = webrtc_sdp.contains("a=fmtp:111");

    // WebRTC stacks pick their own mid names (str0m: random tokens); Teams (and our join's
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
            // Rewrite the m-line port to the real host RTP port (Teams wants a
            // live port on every bundled m-line, never 0/9).
            let rest = match &host_port {
                Some(port) => {
                    let mut parts: Vec<&str> = rest.split_whitespace().collect();
                    if parts.len() >= 2 {
                        parts[1] = port;
                    }
                    parts.join(" ")
                }
                None => rest.to_string(),
            };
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
        // `a=bundle-only` goes with port-0 m-lines, which we've replaced with the
        // real port, so drop it too.
        if line == "a=rtcp-mux-only"
            || line == "a=rtcp-rsize"
            || line == "a=bundle-only"
            || line.ends_with("transport-cc")
        {
            continue;
        }
        // Every m-line's connection line carries the real host IP (Teams rejects
        // `0.0.0.0`, and bundled video m-lines otherwise keep it).
        if line.starts_with("c=") && !in_audio {
            match (line.contains("0.0.0.0"), &host_ip) {
                (true, Some(ip)) => out.push(format!("c=IN IP4 {ip}")),
                _ => out.push(line.to_string()),
            }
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
            out.push("a=fmtp:111 minptime=10;useinbandfec=1;usedtx=1".to_string());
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
                out.push("a=fmtp:111 minptime=10;useinbandfec=1;usedtx=1".to_string());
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

/// Build the SDP answer `webrtcbin` will accept for `set-remote-description`.
///
/// `webrtcbin` validates the answer strictly against *its own* offer (matching
/// DTLS `setup`, media direction, mids, codecs). Teams' answer follows its NGC
/// dialect and does not line up attribute-for-attribute, so feeding it directly
/// fails with "Cannot intersect dtls setup/direction attributes". Instead we use
/// `webrtcbin`'s offer as the template and graft in only the negotiated transport
/// from Teams' answer: remote ICE credentials, DTLS fingerprint, the relay
/// connection address/port, and the (sanitized) relay ICE candidates. Everything
/// else (setup, direction, mid, codecs, BUNDLE) is kept from the offer so the
/// intersection is trivial.
///
/// Teams' UDP relay candidates carry a trailing non-standard `MTURNID <n>` token
/// and it also offers `tcp-pass` (TURN-TCP) candidates — both of which
/// strict candidate parsers reject — so drop the TCP ones and strip the
/// `MTURNID` suffix.
pub fn from_teams_answer(local_offer: &str, teams_sdp: &str) -> String {
    let sep = line_sep(local_offer);
    let field = |key: &str| {
        teams_sdp
            .lines()
            .find_map(|l| l.strip_prefix(key))
            .map(|s| s.trim().to_string())
    };
    let r_ufrag = field("a=ice-ufrag:").unwrap_or_default();
    let r_pwd = field("a=ice-pwd:").unwrap_or_default();
    let r_fingerprint = field("a=fingerprint:").unwrap_or_default();
    // Teams' DTLS role (`passive` = it's the server, so we're the client). Our
    // offer is `actpass`; webrtcbin needs the answer to pin one side, and
    // `actpass` + `actpass` is rejected as illegal.
    let r_setup = field("a=setup:").unwrap_or_else(|| "passive".into());
    let relay_ip = teams_sdp
        .lines()
        .find_map(|l| l.strip_prefix("c=IN IP4 ").map(|s| s.trim().to_string()));
    let relay_port = teams_sdp.lines().find_map(|l| {
        l.strip_prefix("m=audio ")
            .and_then(|m| m.split_whitespace().next())
            .map(String::from)
    });
    // Teams declares the SSRCs it will send with `a=x-ssrc-range:lo-hi` (for
    // audio a single value, e.g. `1000-1000`) instead of `a=ssrc` lines, and
    // its SFU doesn't put the `mid` header extension on RTP. A standards-based
    // stack (str0m) can only map an undeclared SSRC via that extension, so
    // without this it silently drops every incoming packet: no remote audio.
    // Translate the range into explicit `a=ssrc` declarations.
    let remote_ssrcs: Vec<u32> = teams_sdp
        .lines()
        .filter_map(|l| l.strip_prefix("a=x-ssrc-range:"))
        .filter_map(|r| {
            let (lo, hi) = r.trim().split_once('-')?;
            let (lo, hi): (u32, u32) = (lo.parse().ok()?, hi.parse().ok()?);
            Some((lo..=hi.min(lo + 15)).collect::<Vec<u32>>())
        })
        .flatten()
        .collect();

    // Teams' ICE candidates, sanitized: UDP only, `MTURNID` stripped.
    let candidates: Vec<String> = teams_sdp
        .lines()
        .filter_map(|l| {
            let c = l.strip_prefix("a=candidate:")?;
            let f: Vec<&str> = c.split_whitespace().collect();
            if f.get(2).is_some_and(|t| !t.eq_ignore_ascii_case("udp")) {
                return None;
            }
            match f.iter().position(|x| *x == "MTURNID") {
                Some(pos) => Some(format!("a=candidate:{}", f[..pos].join(" "))),
                None => Some(l.to_string()),
            }
        })
        .collect();

    let mut out: Vec<String> = Vec::new();
    for line in local_offer.split(sep) {
        if let Some(rest) = line.strip_prefix("m=") {
            // Keep the offer's m-line (codecs/profile) but point it at the relay port.
            match &relay_port {
                Some(port) => {
                    let mut parts: Vec<&str> = rest.split_whitespace().collect();
                    if parts.len() >= 2 {
                        parts[1] = port;
                    }
                    out.push(format!("m={}", parts.join(" ")));
                }
                None => out.push(line.to_string()),
            }
            continue;
        }
        if line.starts_with("c=") {
            match &relay_ip {
                Some(ip) => out.push(format!("c=IN IP4 {ip}")),
                None => out.push(line.to_string()),
            }
            continue;
        }
        if line.starts_with("a=ice-ufrag:") {
            out.push(format!("a=ice-ufrag:{r_ufrag}"));
            continue;
        }
        if line.starts_with("a=ice-pwd:") {
            out.push(format!("a=ice-pwd:{r_pwd}"));
            continue;
        }
        if line.starts_with("a=fingerprint:") && !r_fingerprint.is_empty() {
            out.push(format!("a=fingerprint:{r_fingerprint}"));
            continue;
        }
        if line.starts_with("a=setup:") {
            out.push(format!("a=setup:{r_setup}"));
            continue;
        }
        // Drop our local transport-specific lines; Teams' replace them below.
        if line.starts_with("a=candidate:")
            || line == "a=end-of-candidates"
            || line.starts_with("a=ssrc")
        {
            continue;
        }
        out.push(line.to_string());
    }
    // Append Teams' relay candidates, then mark the set complete.
    out.extend(candidates);
    out.push("a=end-of-candidates".to_string());
    for ssrc in remote_ssrcs {
        out.push(format!("a=ssrc:{ssrc} cname:teams-sfu"));
    }
    out.join(sep)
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
    fn answer_uses_offer_template_with_teams_transport() {
        // webrtcbin's own offer (actpass, sendrecv, mid 0, opus/111).
        let offer = "v=0\r\no=- 1 2 IN IP4 127.0.0.1\r\ns=-\r\nt=0 0\r\n\
             a=group:BUNDLE 0\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\nc=IN IP4 0.0.0.0\r\n\
             a=setup:actpass\r\na=ice-ufrag:LOCALUFRAG\r\na=ice-pwd:LOCALPWD\r\n\
             a=fingerprint:sha-256 AA:BB\r\na=mid:0\r\na=sendrecv\r\na=rtcp-mux\r\n\
             a=rtpmap:111 opus/48000/2\r\na=ssrc:1 cname:x\r\n\
             a=candidate:1 1 UDP 1 192.168.1.5 40000 typ host\r\na=end-of-candidates\r\n";
        let teams = "m=audio 3480 RTP/SAVP 111 13\r\nc=IN IP4 52.115.206.68\r\n\
             a=setup:passive\r\na=ice-ufrag:fx01\r\na=ice-pwd:REMOTEPWD\r\n\
             a=fingerprint:sha-256 09:47\r\n\
             a=candidate:1 1 UDP 54001663 52.115.206.68 3480 typ relay raddr 10.0.0.1 rport 3480 MTURNID 42\r\n\
             a=candidate:3 1 tcp-pass 18 52.115.206.68 3478 typ relay\r\n";
        let out = from_teams_answer(offer, teams);
        // DTLS role grafted from Teams (passive = Teams is server, we're client);
        // media direction kept from the offer so it intersects.
        assert!(out.contains("a=setup:passive"));
        assert!(out.contains("a=sendrecv"));
        assert!(out.contains("a=mid:0"));
        // Transport grafted from Teams' answer.
        assert!(out.contains("a=ice-ufrag:fx01"));
        assert!(out.contains("a=ice-pwd:REMOTEPWD"));
        assert!(out.contains("a=fingerprint:sha-256 09:47"));
        assert!(out.contains("c=IN IP4 52.115.206.68"));
        assert!(out.contains("m=audio 3480 UDP/TLS/RTP/SAVPF 111"));
        // Relay candidate sanitized; TCP dropped; local candidate/ssrc gone.
        assert!(out.contains(
            "a=candidate:1 1 UDP 54001663 52.115.206.68 3480 typ relay raddr 10.0.0.1 rport 3480"
        ));
        assert!(!out.contains("MTURNID"));
        assert!(!out.contains("tcp-pass"));
        assert!(!out.contains("192.168.1.5"));
        assert!(!out.contains("a=ssrc:1 cname:x"));
        assert!(!out.contains("LOCALUFRAG"));
    }

    #[test]
    fn answer_declares_teams_ssrc_range_as_ssrc_lines() {
        let offer = "v=0\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\nc=IN IP4 0.0.0.0\r\n\
             a=setup:actpass\r\na=ice-ufrag:L\r\na=ice-pwd:P\r\na=mid:0\r\na=sendrecv\r\n";
        let teams = "m=audio 3480 RTP/SAVP 111\r\nc=IN IP4 52.115.206.68\r\n\
             a=setup:passive\r\na=ice-ufrag:R\r\na=ice-pwd:RP\r\na=x-ssrc-range:1000-1000\r\n";
        let out = from_teams_answer(offer, teams);
        assert!(out.contains("a=ssrc:1000 cname:teams-sfu"), "{out}");
    }

    #[test]
    fn offer_gets_real_port_and_ip_on_every_mline() {
        // A bundled offer: audio on the BUNDLE tag (port 9), a rejected video
        // m-line (port 0 + bundle-only). Teams wants the real RTP port on both.
        let webrtc = "v=0\r\no=- 1 2 IN IP4 127.0.0.1\r\ns=-\r\nt=0 0\r\n\
             m=audio 9 UDP/TLS/RTP/SAVPF 111\r\nc=IN IP4 0.0.0.0\r\n\
             a=rtpmap:111 opus/48000/2\r\na=mid:0\r\n\
             a=candidate:1 1 UDP 2122129151 192.168.1.5 51234 typ host\r\n\
             m=video 0 UDP/TLS/RTP/SAVPF 102\r\nc=IN IP4 0.0.0.0\r\n\
             a=bundle-only\r\na=mid:1\r\n";
        let teams = to_teams_offer(webrtc);
        assert!(teams.contains("m=audio 51234 RTP/SAVP"), "audio port: {teams}");
        assert!(teams.contains("m=video 51234 RTP/SAVP"), "video port: {teams}");
        assert!(!teams.contains("bundle-only"));
        assert!(!teams.contains("0.0.0.0"));
        assert!(teams.contains("c=IN IP4 192.168.1.5"));
    }

}
