//! SDP shaping between `webrtc-rs` and Teams' NGC dialect.
//!
//! Teams keys media with standard DTLS-SRTP (`a=setup`/`a=fingerprint`) but
//! labels the m-line profile `RTP/SAVP` instead of the modern
//! `UDP/TLS/RTP/SAVPF` that `webrtc-rs` emits. It also carries a session-level
//! `b=CT` bandwidth cap. These transforms convert between the two; anything
//! Teams additionally requires we'll learn from a live join and add here.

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

/// Rewrite a `webrtc-rs` offer into Teams' NGC shape: swap the m-line profile
/// token and add the session bandwidth cap Teams sends.
pub fn to_teams_offer(webrtc_sdp: &str) -> String {
    let sep = line_sep(webrtc_sdp);
    let mut out: Vec<String> = Vec::new();
    for line in webrtc_sdp.split(sep) {
        if let Some(rest) = line.strip_prefix("m=") {
            out.push(format!("m={}", rest.replacen(WEBRTC_PROTO, TEAMS_PROTO, 1)));
        } else {
            out.push(line.to_string());
            // The bandwidth cap sits right after the session name line.
            if line.starts_with("s=") && !webrtc_sdp.contains("b=CT:") {
                out.push("b=CT:4000".to_string());
            }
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
