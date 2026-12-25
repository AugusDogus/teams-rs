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
    as_one_endpoint(&shape(webrtc_sdp, None))
}

/// A meeting's offer, for the meeting server: [`to_teams_offer`], with its
/// video sections written as the web client writes them.
pub fn to_meeting_offer(webrtc_sdp: &str) -> String {
    as_the_web_client_writes_video(&to_teams_offer(webrtc_sdp))
}

/// The feedback the web client offers on a video section, in its order.
const VIDEO_FEEDBACK: [&str; 5] = ["goog-remb", "transport-cc", "ccm fir", "nack", "nack pli"];

/// The header extensions of the web client's video sections, in its order
/// (its join of 2026-11-30): the number, the address as the engine names
/// it, and as the offer spells it. Two are spelt with backslashes, as the
/// meeting server spells them (the client's `transformExtensions`). The
/// engine declares six of the twelve, under these same numbers, and uses
/// them; the rest are Chrome's, named because the web client names them:
/// what comes under their numbers is passed over.
const VIDEO_EXTENSIONS: [(&str, &str, &str); 12] = [
    ("14", "urn:ietf:params:rtp-hdrext:toffset", "urn:ietf:params:rtp-hdrext:toffset"),
    (
        "2",
        "http://www.webrtc.org/experiments/rtp-hdrext/abs-send-time",
        "http:\\\\www.webrtc.org\\experiments\\rtp-hdrext\\abs-send-time",
    ),
    ("13", "urn:3gpp:video-orientation", "urn:3gpp:video-orientation"),
    (
        "3",
        "http://www.ietf.org/id/draft-holmer-rmcat-transport-wide-cc-extensions-01",
        "http:\\\\www.ietf.org\\id\\draft-holmer-rmcat-transport-wide-cc-extensions-01",
    ),
    (
        "6",
        "http://www.webrtc.org/experiments/rtp-hdrext/video-content-type",
        "http://www.webrtc.org/experiments/rtp-hdrext/video-content-type",
    ),
    ("7", "http://www.webrtc.org/experiments/rtp-hdrext/video-timing", "http://www.webrtc.org/experiments/rtp-hdrext/video-timing"),
    ("8", "http://www.webrtc.org/experiments/rtp-hdrext/color-space", "http://www.webrtc.org/experiments/rtp-hdrext/color-space"),
    ("4", "urn:ietf:params:rtp-hdrext:sdes:mid", "urn:ietf:params:rtp-hdrext:sdes:mid"),
    ("10", "urn:ietf:params:rtp-hdrext:sdes:rtp-stream-id", "urn:ietf:params:rtp-hdrext:sdes:rtp-stream-id"),
    ("11", "urn:ietf:params:rtp-hdrext:sdes:repaired-rtp-stream-id", "urn:ietf:params:rtp-hdrext:sdes:repaired-rtp-stream-id"),
    (
        "12",
        "https://aomediacodec.github.io/av1-rtp-spec/#dependency-descriptor-rtp-header-extension",
        "https://aomediacodec.github.io/av1-rtp-spec/#dependency-descriptor-rtp-header-extension",
    ),
    (
        "9",
        "http://www.webrtc.org/experiments/rtp-hdrext/video-layers-allocation00-non-advertised",
        "http://www.webrtc.org/experiments/rtp-hdrext/video-layers-allocation00-non-advertised",
    ),
];

/// How many further streams the web client's last receive-only camera
/// section stands for (`a=x-multi-stream:8 1 1 1`: so many, from ssrc 1, one
/// ssrc each, one to a group).
pub(crate) const MULTI_STREAMS: usize = 8;

/// What the web client's receive-only camera sections offer beyond the
/// others' codecs, Chrome's decode-only ones: (payload type, its
/// retransmission's, the codec, its parameters, the codec they are listed
/// after). The meeting server answers a camera section with its one kind of
/// H264 whatever is offered (every answer captured), so nothing comes on
/// these; they are named because the web client names them. OpenH264 has
/// no 4:4:4.
const RECEIVE_ONLY_CODECS: [(&str, &str, &str, &str, &str); 3] = [
    ("41", "42", "H264/90000", "level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=f4001f", "H264/90000"),
    ("43", "44", "H264/90000", "level-asymmetry-allowed=1;packetization-mode=0;profile-level-id=f4001f", "H264/90000"),
    ("47", "48", "AV1/90000", "level-idx=5;profile=1;tier=0", "AV1/90000"),
];

/// AV1's parameters in the web client's sections.
const AV1_FORMAT: &str = "level-idx=5;profile=0;tier=0";

/// What a video section of a meeting's offer is for.
#[derive(Clone, Copy, PartialEq)]
enum VideoSection {
    /// A camera section that sends and receives.
    Camera,
    /// A camera section that only receives.
    ReceiveOnly,
    /// The last of those, which stands for [`MULTI_STREAMS`] more.
    MultiStream,
    Share,
}

/// A meeting's offer as the web client writes it for the meeting server:
/// we sign in and are configured as the web client, and the offer is to
/// read as its offer does. The session lines and each video section are
/// written again in the web client's order with what its code puts there
/// (its `toMsSdp` and SDP modifiers, and its join of 2026-11-30):
/// - `o=- <id> 2 IN IP4 127.0.0.1`, and the session's attributes in its
///   order;
/// - the payload types on a section's `m=` line with the retransmissions
///   after the codecs, the codecs' lines first, then their parameters;
/// - what the section can receive on its first H264 payload (`max-fs`,
///   `max-mbps`, `max-fps`; a share at half the rate), and AV1's level;
/// - `a=rtcp:<port>`, the feedback once for every payload
///   (`a=rtcp-fb:* nack`), `a=rtcp-rsize`;
/// - its twelve header extensions ([`VIDEO_EXTENSIONS`]);
/// - a camera section that only receives names ssrc 1 under the cameras'
///   CNAME and the range 1 to 1 (the stack gives it a stream and ssrcs to
///   send on, as it gives every section), offers Chrome's decode-only
///   codecs too, and the last of them stands for [`MULTI_STREAMS`] more
///   instead of having a range.
///
/// Through 2026-11-30 the server answered our six camera sections with the
/// first alone, and that one with no feedback line at all, where the web
/// client's answer has every section and `a=rtcp-fb:*` in each.
///
/// - the mids from the section that stands for more streams on, which
///   leave room for those streams' own (9, then 17: see
///   `media::VideoSlots::mid`).
///
/// The audio and the data sections are in its order too, the audio with
/// its codecs (see [`as_the_web_client_writes_audio`]).
///
/// What still differs from the web client's, knowingly: three payload
/// type numbers (see `media::MEETING_H264`), its first camera section's
/// simulcast form (a hundred ssrcs and no stream lines), and in the audio
/// Satin, Microsoft's own codec, and the redundant audio that goes with
/// it, which nothing here decodes: an offer naming them is sent them.
///
/// An offer with one camera section is a direct call's, which goes to the
/// other person's client and works as it is: it is left alone.
fn as_the_web_client_writes_video(teams_sdp: &str) -> String {
    let labels = section_labels(teams_sdp);
    if labels.iter().filter(|l| *l == "main-video").count() < 2 {
        return teams_sdp.to_string();
    }
    let sep = line_sep(teams_sdp);
    let ends_with_break = teams_sdp.ends_with(sep);
    let mut sections: Vec<Vec<&str>> = vec![Vec::new()];
    for line in teams_sdp.split(sep) {
        if line.starts_with("m=") {
            sections.push(Vec::new());
        }
        if let (false, Some(last)) = (line.is_empty(), sections.last_mut()) {
            last.push(line);
        }
    }
    let session = sections.remove(0);
    // The camera sections that only receive, the last of which stands for
    // more streams, and the CNAME the cameras send under.
    let camera = |i: usize| labels.get(i).is_some_and(|l| l == "main-video");
    let receive_only: Vec<usize> = (0..sections.len()).filter(|i| camera(*i) && sections[*i].contains(&"a=recvonly")).collect();
    let camera_cname = sections
        .iter()
        .enumerate()
        .filter(|(i, _)| camera(*i))
        .flat_map(|(_, lines)| lines.iter())
        .find_map(|l| l.strip_prefix("a=ssrc:").and_then(|l| l.split_once(" cname:")).map(|(_, cname)| cname))
        .unwrap_or("-");

    let mut out: Vec<String> = Vec::new();
    // The session, in the web client's order.
    let mut rest: Vec<&str> = Vec::new();
    let (mut mixed, mut semantic, mut group) = (None, None, None);
    for line in session {
        if let Some(origin) = line.strip_prefix("o=") {
            let f: Vec<&str> = origin.split_whitespace().collect();
            match f.as_slice() {
                [_, id, version, ..] => out.push(format!("o=- {id} {version} IN IP4 127.0.0.1")),
                _ => out.push(line.to_string()),
            }
        } else if line == "a=extmap-allow-mixed" {
            mixed = Some(line);
        } else if line.starts_with("a=msid-semantic:") {
            semantic = Some(line);
        } else if line.starts_with("a=group:") {
            group = Some(line);
        } else if line.starts_with("a=") {
            rest.push(line);
        } else {
            out.push(line.to_string());
        }
    }
    // The mids: in order up to the section that stands for more streams,
    // which leaves room for theirs before its own.
    let skipped = receive_only.last().map(|root| (*root, MULTI_STREAMS - 1));
    let mid_of = |section: usize| match skipped {
        Some((root, room)) if section >= root => section + room,
        _ => section,
    };
    let group = group.map(|g| {
        let mids: Vec<String> = g.split_whitespace().skip(1).map(|m| m.parse().map_or(m.to_string(), |i: usize| mid_of(i).to_string())).collect();
        format!("a=group:BUNDLE {}", mids.join(" "))
    });
    out.extend([mixed, semantic].into_iter().flatten().map(String::from));
    out.extend(group);
    out.extend(rest.into_iter().map(String::from));

    for (i, lines) in sections.iter().enumerate() {
        let kind = match labels.get(i).map(String::as_str) {
            Some("main-video") if receive_only.last() == Some(&i) => VideoSection::MultiStream,
            Some("main-video") if receive_only.contains(&i) => VideoSection::ReceiveOnly,
            Some("main-video") => VideoSection::Camera,
            Some("applicationsharing-video") => VideoSection::Share,
            other => {
                let lines: Vec<String> = lines
                    .iter()
                    .map(|l| match l.starts_with("a=mid:") {
                        true => format!("a=mid:{}", mid_of(i)),
                        false => l.to_string(),
                    })
                    .collect();
                out.extend(match other {
                    Some("main-audio") => in_order(as_the_web_client_writes_audio(lines), &AUDIO_ORDER),
                    Some("data") => in_order(lines, &DATA_ORDER),
                    _ => lines,
                });
                continue;
            }
        };
        write_video_section(lines, kind, mid_of(i), camera_cname, &mut out);
    }
    let mut text = out.join(sep);
    if ends_with_break {
        text.push_str(sep);
    }
    text
}

/// The web client's order of an audio section's lines, by how each
/// begins; `*` is where a line of no listed kind goes.
const AUDIO_ORDER: [&str; 23] = [
    "m=", "c=", "a=x-signaling-fb:", "a=x-ssrc-range:", "a=rtpmap:", "a=fmtp:", "a=rtcp:", "a=rtcp-fb:", "a=extmap:", "a=setup:",
    "a=mid:", "a=msid:", "a=sendrecv", "a=ice-ufrag:", "a=ice-pwd:", "a=fingerprint:", "a=candidate:", "a=end-of-candidates", "*",
    "a=ice-options:", "a=ssrc:", "a=rtcp-mux", "a=label:",
];

/// And of the data section's.
const DATA_ORDER: [&str; 16] = [
    "m=", "c=", "a=x-data-protocol:", "a=x-ssrc-range:", "a=rtpmap:", "a=fmtp:", "a=setup:", "a=mid:", "a=sendrecv", "a=ice-ufrag:",
    "a=ice-pwd:", "a=fingerprint:", "a=ice-options:", "a=rtcp-mux", "a=label:", "*",
];

/// `lines` in `order`: the lines beginning as its first entry, then as
/// its second, and so on, each kind in the order it came; a line of no
/// listed kind where `*` is.
fn in_order(lines: Vec<String>, order: &[&str]) -> Vec<String> {
    let kind = |line: &str| order.iter().position(|p| *p != "*" && line.starts_with(p));
    let other = order.iter().position(|p| *p == "*").unwrap_or(order.len());
    let mut keyed: Vec<(usize, String)> = lines.into_iter().map(|l| (kind(&l).unwrap_or(other), l)).collect();
    keyed.sort_by_key(|(at, _)| *at);
    keyed.into_iter().map(|(_, l)| l).collect()
}

/// The codecs the web client's audio section names after Opus when Satin
/// (Microsoft's own codec, which nothing here decodes) and redundant
/// audio are off for it, as in its offer of 2026-09-17: each a payload
/// type the server knows by its number. We send Opus and are sent Opus.
const AUDIO_CODECS: [(&str, &str); 6] =
    [("9", "G722/8000"), ("0", "PCMU/8000"), ("8", "PCMA/8000"), ("13", "CN/8000"), ("110", "telephone-event/48000"), ("126", "telephone-event/8000")];

/// A meeting's audio section with what the web client's has: its codecs
/// after Opus, Opus's parameters as it gives them, `a=rtcp:<port>`, the
/// transport feedback and no other, and its four header extensions (two
/// spelt with backslashes). A section that does not lead with Opus on 111
/// is left as it is.
fn as_the_web_client_writes_audio(lines: Vec<String>) -> Vec<String> {
    let m: Vec<&str> = lines.first().map(|l| l.split_whitespace().collect()).unwrap_or_default();
    let ["m=audio", port, proto, "111", ..] = m.as_slice() else { return lines };
    let (port, proto) = (port.to_string(), proto.to_string());
    let codecs: Vec<&str> = AUDIO_CODECS.iter().map(|(pt, _)| *pt).collect();
    let mut out = vec![format!("m=audio {port} {proto} 111 {}", codecs.join(" "))];
    for line in lines.iter().skip(1) {
        if line.starts_with("a=rtcp-fb:") || line.starts_with("a=rtpmap:") && !line.starts_with("a=rtpmap:111 ") {
            continue;
        }
        if line.starts_with("a=fmtp:111 ") {
            out.push("a=fmtp:111 minptime=10;useinbandfec=1".to_string());
            continue;
        }
        if let Some((id, address)) = line.strip_prefix("a=extmap:").and_then(|l| l.split_once(' ')) {
            // Its audio names the level, the two times and the mid.
            if !["1", "2", "3", "4"].contains(&id) {
                continue;
            }
            let spelt = VIDEO_EXTENSIONS.iter().find(|(_, plain, _)| *plain == address.trim()).map_or(address, |(_, _, spelt)| *spelt);
            out.push(format!("a=extmap:{id} {spelt}"));
            continue;
        }
        out.push(line.clone());
        if line.starts_with("a=rtpmap:111 ") {
            out.extend(AUDIO_CODECS.iter().map(|(pt, codec)| format!("a=rtpmap:{pt} {codec}")));
        }
    }
    out.push(format!("a=rtcp:{port}"));
    out.push("a=rtcp-fb:111 transport-cc".to_string());
    out
}

/// One video section of a meeting's offer, in the web client's order (see
/// [`as_the_web_client_writes_video`]).
fn write_video_section(lines: &[&str], kind: VideoSection, mid: usize, camera_cname: &str, out: &mut Vec<String>) {
    write_video_section_as(lines, kind, mid, camera_cname, None, out)
}

/// [`write_video_section`]; with `offered` (the lines of the section of
/// the conference server's offer this one answers) the section is our
/// answer to it, as the web client writes its own
/// ([`as_the_web_client_answers`]).
fn write_video_section_as(lines: &[&str], kind: VideoSection, mid: usize, camera_cname: &str, offered_section: Option<&[&str]>, out: &mut Vec<String>) {
    let answers = offered_section.is_some();
    let receives_only = matches!(kind, VideoSection::ReceiveOnly | VideoSection::MultiStream);
    let first = |prefix: &str| lines.iter().copied().find(|l| l.starts_with(prefix));
    let m: Vec<&str> = lines.first().map(|l| l.split_whitespace().collect()).unwrap_or_default();
    let [_, port, proto, offered @ ..] = m.as_slice() else {
        out.extend(lines.iter().map(|l| l.to_string()));
        return;
    };
    let named = |prefix: &str| -> Vec<(&str, &str)> {
        lines.iter().filter_map(|l| l.strip_prefix(prefix)).filter_map(|l| l.split_once(' ')).collect()
    };
    let (rtpmaps, formats) = (named("a=rtpmap:"), named("a=fmtp:"));
    let codec_of = |pt: &str| rtpmaps.iter().find(|(p, _)| *p == pt).map(|(_, codec)| *codec).unwrap_or("");
    let format_of = |pt: &str| formats.iter().find(|(p, _)| *p == pt).map(|(_, f)| *f);
    let resend_of = |pt: &str| formats.iter().find(|(_, f)| f.strip_prefix("apt=") == Some(pt)).map(|(p, _)| *p);

    // The codecs: (payload type, its retransmission's, codec, parameters).
    let mut codecs: Vec<(String, Option<String>, String, Option<String>)> = offered
        .iter()
        .filter(|pt| !codec_of(pt).starts_with("rtx/"))
        .map(|pt| (pt.to_string(), resend_of(pt).map(String::from), codec_of(pt).to_string(), format_of(pt).map(String::from)))
        .collect();
    let max_fps = if kind == VideoSection::Share { 1500 } else { 3000 };
    if let Some((_, _, _, Some(format))) = codecs.iter_mut().find(|c| c.2.starts_with("H264/")) {
        if !format.contains("max-fs=") {
            format.push_str(&format!(";max-fs=8160;max-mbps=244800;max-fps={max_fps}"));
        }
    }
    for av1 in codecs.iter_mut().filter(|c| c.2.starts_with("AV1/")) {
        av1.3 = Some(AV1_FORMAT.to_string());
    }
    if receives_only && !answers {
        for (pt, resend, codec, format, after) in RECEIVE_ONLY_CODECS {
            if offered.contains(&pt) || offered.contains(&resend) {
                continue;
            }
            let Some(at) = codecs.iter().rposition(|c| c.2 == after) else { continue };
            codecs.insert(at + 1, (pt.to_string(), Some(resend.to_string()), codec.to_string(), Some(format.to_string())));
        }
    }
    let resends = || codecs.iter().filter_map(|c| c.1.as_deref());

    let pts: Vec<&str> = codecs.iter().map(|c| c.0.as_str()).chain(resends()).collect();
    out.push(format!("m=video {port} {proto} {}", pts.join(" ")));
    out.extend(first("c=").map(String::from));
    if kind == VideoSection::MultiStream {
        // (An answer's stands for the one stream: the web client's own.)
        out.push(format!("a=x-multi-stream:{} 1 1 1", if answers { 1 } else { MULTI_STREAMS }));
    }
    out.extend(first("a=x-signaling-fb:").map(String::from));
    match kind {
        VideoSection::ReceiveOnly => out.push("a=x-ssrc-range:1-1".to_string()),
        VideoSection::MultiStream => {}
        VideoSection::Camera | VideoSection::Share => out.extend(first("a=x-ssrc-range:").map(String::from)),
    }
    out.extend(codecs.iter().map(|c| format!("a=rtpmap:{} {}", c.0, c.2)));
    out.extend(resends().map(|pt| format!("a=rtpmap:{pt} rtx/90000")));
    for (pt, resend, _, format) in &codecs {
        out.extend(format.iter().map(|f| format!("a=fmtp:{pt} {f}")));
        out.extend(resend.iter().map(|r| format!("a=fmtp:{r} apt={pt}")));
    }
    if !answers {
        out.push(format!("a=rtcp:{port}"));
    }
    out.extend(VIDEO_FEEDBACK.iter().map(|f| format!("a=rtcp-fb:* {f}")));
    // The web client's extensions, where ours are among them under its
    // numbers (they are, by the engine's own numbering); else ours alone.
    let ours = named("a=extmap:");
    let among = ours.iter().all(|(id, address)| VIDEO_EXTENSIONS.iter().any(|(i, plain, _)| i == id && *plain == address.trim()));
    match (offered_section, among) {
        // An answer's are the offer's own numbers: ours, each spelt as the
        // offer spells it, and the layers' allocation where it is offered.
        (Some(offered), _) => out.extend(extensions_as_offered(&ours, offered, true)),
        (None, true) => out.extend(VIDEO_EXTENSIONS.iter().map(|(id, _, spelt)| format!("a=extmap:{id} {spelt}"))),
        (None, false) => out.extend(ours.iter().map(|(id, address)| {
            let spelt = VIDEO_EXTENSIONS.iter().find(|(_, plain, _)| *plain == address.trim()).map_or(*address, |(_, _, spelt)| *spelt);
            format!("a=extmap:{id} {spelt}")
        })),
    }
    out.extend(first("a=setup:").map(String::from));
    out.push(format!("a=mid:{mid}"));
    if !receives_only {
        out.extend(first("a=msid:").map(String::from));
    }
    match answers && receives_only {
        // (The stack answers every section as one that sends too.)
        true => out.push("a=recvonly".to_string()),
        false => out.extend(lines.iter().copied().find(|l| matches!(*l, "a=sendrecv" | "a=recvonly" | "a=sendonly" | "a=inactive")).map(String::from)),
    }
    out.extend(first("a=ice-ufrag:").map(String::from));
    out.extend(first("a=ice-pwd:").map(String::from));
    out.extend(first("a=fingerprint:").map(String::from));
    out.extend(first("a=ice-options:").map(String::from));
    // Anything else the stack wrote for the section (its candidates, were
    // it to list them here) is kept.
    const WRITTEN: [&str; 17] = [
        "m=", "c=", "a=x-signaling-fb:", "a=x-ssrc-range:", "a=rtpmap:", "a=fmtp:", "a=rtcp-fb:", "a=extmap:", "a=setup:", "a=mid:",
        "a=msid:", "a=ice-ufrag:", "a=ice-pwd:", "a=fingerprint:", "a=ice-options:", "a=ssrc", "a=label:",
    ];
    const WRITTEN_WHOLE: [&str; 7] = ["a=sendrecv", "a=recvonly", "a=sendonly", "a=inactive", "a=rtcp-mux", "a=rtcp-rsize", "a=bundle-only"];
    out.extend(
        lines
            .iter()
            .filter(|l| !WRITTEN.iter().any(|p| l.starts_with(p)) && !WRITTEN_WHOLE.contains(l) && !l.starts_with("a=rtcp:"))
            .map(|l| l.to_string()),
    );
    match receives_only {
        true => out.push(format!("a=ssrc:1 cname:{camera_cname}")),
        false => out.extend(lines.iter().filter(|l| l.starts_with("a=ssrc") && !(answers && names_a_stream(l))).map(|l| l.to_string())),
    }
    out.push("a=rtcp-mux".to_string());
    out.push("a=rtcp-rsize".to_string());
    out.extend(first("a=label:").map(String::from));
}

/// Whether an `a=ssrc:` line names its stream (`a=ssrc:<n> msid:…`), which
/// the web client's answer says in the section's `a=msid:` alone.
fn names_a_stream(line: &str) -> bool {
    line.strip_prefix("a=ssrc:").and_then(|l| l.split_once(' ')).is_some_and(|(_, said)| said.starts_with("msid:"))
}

/// The address of the web client's own extension that its answer to the
/// conference server names beside the ones it mirrors.
const LAYERS_ALLOCATION: &str = "http://www.webrtc.org/experiments/rtp-hdrext/video-layers-allocation00-non-advertised";

/// An answer's header extensions: `ours` (number, address), each spelt as
/// the section it answers spells that number's (the conference server
/// writes some addresses with backslashes, and the web client's answer
/// gives them back so); with `layers`, the layers' allocation too where
/// it is offered, under the offer's number and spelt plain, as the web
/// client's answer has it.
fn extensions_as_offered(ours: &[(&str, &str)], offered: &[&str], layers: bool) -> Vec<String> {
    let plain = |address: &str| address.trim().replace('\\', "/");
    let theirs: Vec<(&str, &str)> = offered.iter().filter_map(|l| l.strip_prefix("a=extmap:")).filter_map(|l| l.split_once(' ')).collect();
    let mut out: Vec<String> = ours
        .iter()
        .map(|(id, address)| {
            let spelt = theirs.iter().find(|(i, a)| i == id && plain(a) == address.trim()).map_or(*address, |(_, a)| a.trim());
            format!("a=extmap:{id} {spelt}")
        })
        .collect();
    if let (true, Some((id, _))) = (layers, theirs.iter().find(|(_, a)| plain(a) == LAYERS_ALLOCATION)) {
        if !ours.iter().any(|(i, _)| i == id) {
            out.push(format!("a=extmap:{id} {LAYERS_ALLOCATION}"));
        }
    }
    out
}

/// The codecs the web client's answer to the conference server names
/// after Opus, of those the server offered and by the server's numbers,
/// less Satin and the redundant audio that goes with it (which nothing
/// here decodes, and an answer naming them is sent them).
const ANSWERED_AUDIO: [&str; 5] = ["G722/8000", "PCMU/8000", "PCMA/8000", "telephone-event/8000", "CN/8000"];

/// Our answer's audio section as the web client answers the conference
/// server: each codec under the name the offer gives its number (`OPUS`,
/// where the stack writes `opus`), the offer's plain codecs after ours,
/// the transport feedback on ours, the extensions spelt as offered, and
/// no stream named on an `a=ssrc:` line.
fn answer_audio(lines: &[&str], offered: &[&str]) -> Vec<String> {
    let m: Vec<&str> = lines.first().map(|l| l.split_whitespace().collect()).unwrap_or_default();
    let ["m=audio", port, proto, ours @ ..] = m.as_slice() else { return lines.iter().map(|l| l.to_string()).collect() };
    let offered_as = |pt: &str| offered.iter().filter_map(|l| l.strip_prefix("a=rtpmap:")).filter_map(|l| l.split_once(' ')).find(|(p, _)| *p == pt).map(|(_, codec)| codec.trim());
    let offered_pts: Vec<&str> = offered.first().map(|l| l.split_whitespace().skip(3).collect()).unwrap_or_default();
    let more: Vec<&str> = ANSWERED_AUDIO.iter().filter_map(|codec| offered_pts.iter().copied().find(|pt| !ours.contains(pt) && offered_as(pt) == Some(*codec))).collect();
    let pts: Vec<&str> = ours.iter().copied().chain(more.iter().copied()).collect();
    let mut out = vec![format!("m=audio {port} {proto} {}", pts.join(" "))];
    let extensions: Vec<(&str, &str)> = lines.iter().filter_map(|l| l.strip_prefix("a=extmap:")).filter_map(|l| l.split_once(' ')).collect();
    for line in lines.iter().skip(1) {
        if line.starts_with("a=rtcp-fb:") || line.starts_with("a=extmap:") || names_a_stream(line) {
            continue;
        }
        if let Some((pt, codec)) = line.strip_prefix("a=rtpmap:").and_then(|l| l.split_once(' ')) {
            out.push(format!("a=rtpmap:{pt} {}", offered_as(pt).unwrap_or(codec)));
            continue;
        }
        out.push(line.to_string());
    }
    out.extend(more.iter().filter_map(|pt| Some(format!("a=rtpmap:{pt} {}", offered_as(pt)?))));
    out.extend(ours.first().map(|pt| format!("a=rtcp-fb:{pt} transport-cc")));
    out.extend(extensions_as_offered(&extensions, offered, false));
    out
}

/// A Teams-dialect SDP's lines by section: the session's first, then each
/// `m=` section's.
fn by_section<'a>(teams_sdp: &'a str, sep: &str) -> Vec<Vec<&'a str>> {
    let mut sections: Vec<Vec<&str>> = vec![Vec::new()];
    for line in teams_sdp.split(sep) {
        if line.starts_with("m=") {
            sections.push(Vec::new());
        }
        if let (false, Some(last)) = (line.is_empty(), sections.last_mut()) {
            last.push(line);
        }
    }
    sections
}

/// Our answer to the conference server's offer (a group call's ring, a
/// meeting's), written as the web client writes its answer to the same
/// offer (its acceptance of a group call's ring, captured 2026-12-01):
/// - the session as in a meeting's offer (`o=- …`, the attributes in its
///   order, one stream group);
/// - the audio under the offer's codec names with its plain codecs after
///   ours ([`answer_audio`]);
/// - each video section in the web client's order, with what it can
///   receive on its H264, the feedback once for every payload,
///   `a=rtcp-rsize`, and the extensions spelt as offered;
/// - of the ten camera sections the last four receive only, as in the
///   web client's own layout ([`crate::call::media::VideoSlots::MEETING`]):
///   ssrc 1 under the cameras' CNAME, the range 1 to 1, and the last of
///   them one stream of many instead of a range;
/// - the data section in its order, without the message size.
///
/// The stack's own answer, with a few Teams lines, the server ended the
/// call on within a second, 410 SdpParsingFailure (2026-12-01, and again
/// on 2026-12-04 with the DTLS role already the web client's): every
/// camera section said it sends, Opus was `opus` where the offer has
/// `OPUS`, and the lines were the stack's. Which of those the server
/// would not parse was not told apart.
///
/// An offer with one camera section is a person's client's, which takes
/// the answer as it is: that answer is left alone.
fn as_the_web_client_answers(teams_answer: &str, offer: &str) -> String {
    let labels = section_labels(offer);
    let cameras: Vec<usize> = (0..labels.len()).filter(|i| labels[*i] == "main-video").collect();
    if cameras.len() < 2 {
        return teams_answer.to_string();
    }
    let sep = line_sep(teams_answer);
    let ends_with_break = teams_answer.ends_with(sep);
    let mut sections = by_section(teams_answer, sep);
    let session = sections.remove(0);
    let offer_sep = line_sep(offer);
    let mut offered = by_section(offer, offer_sep);
    offered.remove(0);
    if offered.len() != sections.len() {
        return teams_answer.to_string();
    }
    // The web client's layout over the offer's camera sections: the last
    // is one stream of many, the ones before it that only receive.
    let layout = crate::call::media::VideoSlots::of_sections(cameras.len() + 1);
    let sending = if layout.for_meeting() { cameras.len().saturating_sub(layout.receive_only + layout.spare) } else { cameras.len() };
    let kind_of = |section: usize| match (labels[section].as_str(), cameras.iter().position(|c| *c == section)) {
        ("main-video", Some(at)) if layout.for_meeting() && at + 1 == cameras.len() => Some(VideoSection::MultiStream),
        ("main-video", Some(at)) if at >= sending => Some(VideoSection::ReceiveOnly),
        ("main-video", _) => Some(VideoSection::Camera),
        ("applicationsharing-video", _) => Some(VideoSection::Share),
        _ => None,
    };
    let camera_cname = sections
        .iter()
        .enumerate()
        .filter(|(i, _)| labels[*i] == "main-video")
        .flat_map(|(_, lines)| lines.iter())
        .find_map(|l| l.strip_prefix("a=ssrc:").and_then(|l| l.split_once(" cname:")).map(|(_, cname)| cname))
        .unwrap_or("-");

    let mut out: Vec<String> = Vec::new();
    let mut rest: Vec<&str> = Vec::new();
    let (mut mixed, mut group) = (None, None);
    for line in session {
        if let Some(origin) = line.strip_prefix("o=") {
            let f: Vec<&str> = origin.split_whitespace().collect();
            match f.as_slice() {
                [_, id, version, ..] => out.push(format!("o=- {id} {version} IN IP4 127.0.0.1")),
                _ => out.push(line.to_string()),
            }
        } else if line == "a=extmap-allow-mixed" {
            mixed = Some(line);
        } else if line.starts_with("a=msid-semantic:") {
            // (One group of streams, as its offers say.)
        } else if line.starts_with("a=group:") {
            group = Some(line);
        } else if line.starts_with("a=") {
            rest.push(line);
        } else {
            out.push(line.to_string());
        }
    }
    out.extend(mixed.map(String::from));
    out.push("a=msid-semantic: WMS *".to_string());
    out.extend(group.into_iter().chain(rest).map(String::from));

    for (i, lines) in sections.iter().enumerate() {
        let mid = lines.iter().find_map(|l| l.strip_prefix("a=mid:")).and_then(|m| m.trim().parse::<usize>().ok());
        match (kind_of(i), mid, labels[i].as_str()) {
            (Some(kind), Some(mid), _) => write_video_section_as(lines, kind, mid, camera_cname, Some(offered[i].as_slice()), &mut out),
            (_, _, "main-audio") => out.extend(in_order(answer_audio(lines, &offered[i]), &AUDIO_ORDER)),
            (_, _, "data") => out.extend(in_order(lines.iter().filter(|l| !l.starts_with("a=max-message-size:")).map(|l| l.to_string()).collect(), &DATA_ORDER)),
            _ => out.extend(lines.iter().map(|l| l.to_string())),
        }
    }
    let mut text = out.join(sep);
    if ends_with_break {
        text.push_str(sep);
    }
    text
}

/// The camera sections under one CNAME, the first's, as the web client
/// offers them: one endpoint (str0m names each section's after its track).
/// The meeting server granted only the first of our six camera sections
/// while each had its own CNAME and stream (2026-10-14 to 10-29), and all
/// ten of the web client's, which share one. Only the first camera section
/// ever sends, so no RTCP report contradicts the others.
fn as_one_endpoint(teams_sdp: &str) -> String {
    let sep = line_sep(teams_sdp);
    let labels = section_labels(teams_sdp);
    let mut section: Option<usize> = None;
    let mut camera_cname: Option<String> = None;
    let mut out: Vec<String> = Vec::new();
    for line in teams_sdp.split(sep) {
        if line.starts_with("m=") {
            section = Some(section.map_or(0, |i| i + 1));
        }
        if line.starts_with("a=msid-semantic:") {
            out.push("a=msid-semantic: WMS *".to_string());
            continue;
        }
        let camera = section.and_then(|i| labels.get(i)).is_some_and(|l| l == "main-video");
        if let (true, Some((head, cname))) = (camera, line.strip_prefix("a=ssrc:").and_then(|l| l.split_once(" cname:"))) {
            let cname = camera_cname.get_or_insert_with(|| cname.to_string());
            out.push(format!("a=ssrc:{head} cname:{cname}"));
            continue;
        }
        out.push(line.to_string());
    }
    out.join(sep)
}

/// The `a=label:` of each m-section of a Teams-dialect SDP, in order (an
/// empty string where a section has none).
fn section_labels(teams_sdp: &str) -> Vec<String> {
    let mut labels: Vec<String> = Vec::new();
    for line in teams_sdp.lines() {
        if line.starts_with("m=") {
            labels.push(String::new());
        } else if let (Some(l), Some(last)) = (line.strip_prefix("a=label:"), labels.last_mut()) {
            *last = l.trim().to_string();
        }
    }
    labels
}

/// Shape a WebRTC SDP into Teams' dialect. `answer_to` is the caller's offer
/// (in the dialect) when the SDP is our answer to it: the mids and section
/// labels are then the caller's, kept as they are, and a section the stack
/// rejected stays at port 0 (with a placeholder format, as the web client
/// answers) instead of being given a live port.
fn shape(webrtc_sdp: &str, answer_to: Option<&str>) -> String {
    let sep = line_sep(webrtc_sdp);
    let lines: Vec<&str> = webrtc_sdp.split(sep).collect();
    let labels: Vec<String> = answer_to.map(section_labels).unwrap_or_default();
    let keep_mids = answer_to.is_some();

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
    // The default address is the most reachable candidate, as ICE's
    // default-candidate rule and the web client's offers (a relay's port
    // there) have it: the server-reflexive one when there is one, else
    // the host.
    let candidate_of = |typ: &str| {
        lines.iter().find_map(|l| {
            let f: Vec<&str> = l.strip_prefix("a=candidate:")?.split_whitespace().collect();
            (f.len() >= 8 && f[2].eq_ignore_ascii_case("udp") && usable_ipv4(f[4]) && f[6] == "typ" && f[7] == typ)
                .then(|| (f[4].to_string(), f[5].to_string()))
        })
    };
    let host = candidate_of("srflx").or_else(|| candidate_of("host"));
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
        .map(|(i, m)| (m.trim().to_string(), if keep_mids { m.trim().to_string() } else { i.to_string() }))
        .collect();

    // Per video section: the ssrcs it declares (first is the primary; the
    // second, if any, is RTX). Video sections are those after the audio one.
    let section_ssrcs: Vec<Vec<String>> = {
        let mut v: Vec<Vec<String>> = Vec::new();
        let mut in_video = false;
        for l in &lines {
            if let Some(rest) = l.strip_prefix("m=") {
                in_video = rest.starts_with("video");
                if in_video {
                    v.push(Vec::new());
                }
            } else if in_video {
                if let Some(ssrc) = l.strip_prefix("a=ssrc:").and_then(|x| x.split_whitespace().next()) {
                    if let Some(cur) = v.last_mut() {
                        if !cur.iter().any(|x| x == ssrc) {
                            cur.push(ssrc.to_string());
                        }
                    }
                }
            }
        }
        v
    };
    let video_sections = section_ssrcs.len();
    let mut video_index = 0usize;

    // Pseudo-ssrc for the data section's `x-ssrc-range` (Teams wants one on
    // every section; nothing is ever sent on it).
    let data_ssrc = ssrc
        .as_deref()
        .and_then(|s| s.parse::<u32>().ok())
        .map(|s| s.wrapping_add(7))
        .unwrap_or(3_849_862_538);

    let mut out: Vec<String> = Vec::new();
    let mut in_audio = false;
    let mut in_data = false;
    let mut fmtp_added = has_opus_fmtp;
    // The m-section's index, and whether the stack rejected it (port 0):
    // a rejected section is kept as its m-line and label only.
    let mut section_index: Option<usize> = None;
    let mut rejected = false;
    for line in lines {
        if let Some(rest) = line.strip_prefix("m=") {
            section_index = Some(section_index.map_or(0, |i| i + 1));
            let parts: Vec<&str> = rest.split_whitespace().collect();
            rejected = answer_to.is_some() && parts.get(1) == Some(&"0");
            if rejected {
                let kind = parts.first().copied().unwrap_or("video");
                let kind = if kind == "application" { "x-data" } else { kind };
                let fmts = if parts.len() > 3 { parts[3..].join(" ") } else { "34".to_string() };
                out.push(format!("m={kind} 0 {TEAMS_PROTO} {fmts}"));
                if let Some(label) = section_index.and_then(|i| labels.get(i)).filter(|l| !l.is_empty()) {
                    out.push(format!("a=label:{label}"));
                }
                if rest.starts_with("video") {
                    video_index += 1;
                }
                continue;
            }
            in_audio = rest.starts_with("audio");
            in_data = rest.starts_with("application");
            // The data channel, in Teams' dialect: an `x-data` section with
            // pseudo payload types (the SCTP association still rides DTLS).
            if in_data {
                let port = host_port.as_deref().unwrap_or("9");
                out.push(format!("m=x-data {port} RTP/SAVP 127 126"));
                continue;
            }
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
            let offers = |pt: &str| rest.split_whitespace().skip(3).any(|p| p == pt);
            if in_audio && offers("111") && !offers("13") {
                m.push_str(" 13 126 0 8");
            }
            out.push(m);
            continue;
        }
        if rejected {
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
        // `0.0.0.0`, and bundled video m-lines otherwise keep it). Video sections
        // also get Teams' NGC video attributes right after it: the video
        // signaling-feedback channel, the section's ssrc range, and the label
        // that tells the media controller what the channel is for (the last
        // video section is the screen-share channel).
        if line.starts_with("c=") && in_data {
            match (line.contains("0.0.0.0"), &host_ip) {
                (true, Some(ip)) => out.push(format!("c=IN IP4 {ip}")),
                _ => out.push(line.to_string()),
            }
            out.push("a=x-data-protocol:sctp".to_string());
            out.push(format!("a=x-ssrc-range:{data_ssrc}-{data_ssrc}"));
            out.push("a=rtpmap:127 x-data/90000".to_string());
            out.push("a=rtpmap:126 rtx/90000".to_string());
            out.push("a=fmtp:126 apt=127".to_string());
            out.push("a=sendrecv".to_string());
            out.push("a=rtcp-mux".to_string());
            out.push("a=label:data".to_string());
            continue;
        }
        if line.starts_with("c=") && !in_audio {
            match (line.contains("0.0.0.0"), &host_ip) {
                (true, Some(ip)) => out.push(format!("c=IN IP4 {ip}")),
                _ => out.push(line.to_string()),
            }
            out.push("a=x-signaling-fb:* x-message app send:src recv:src,vc".to_string());
            if let Some(s) = section_ssrcs.get(video_index).and_then(|s| s.first()) {
                out.push(format!("a=x-ssrc-range:{s}-{s}"));
            }
            video_index += 1;
            let callers = section_index.and_then(|i| labels.get(i)).filter(|l| !l.is_empty()).cloned();
            out.push(match callers {
                Some(label) => format!("a=label:{label}"),
                None if video_sections > 1 && video_index == video_sections => "a=label:applicationsharing-video".to_string(),
                None => "a=label:main-video".to_string(),
            });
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
        // Trickle ICE option, right after the ICE credentials (unless the
        // stack already declares it).
        if line.starts_with("a=ice-pwd:") {
            out.push(line.to_string());
            if !webrtc_sdp.contains("a=ice-options:trickle") {
                out.push("a=ice-options:trickle".to_string());
            }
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

/// Rewrite a caller's offer, in Teams' NGC dialect, into the standard shape a
/// WebRTC stack parses: the profile token back, the `x-data` section as an
/// SCTP data channel, the `x-` attributes, labels and reduced-size feedback
/// gone, only UDP candidates (`tcp-act` is Teams' own) and only the first
/// section's when the sections are bundled, the header extension URIs'
/// backslashes made slashes again, and a direction and a DTLS role given to
/// each section that names none.
pub fn from_teams_offer(teams_sdp: &str) -> String {
    let sep = line_sep(teams_sdp);
    let mut out: Vec<String> = Vec::new();
    let mut in_data = false;
    // Bundled sections share the first one's transport: the candidates of
    // the others (the desktop client lists a set for each, under ICE
    // credentials of its own) lead nowhere once the answer bundles.
    let bundled = teams_sdp.split(sep).any(|l| l.starts_with("a=group:BUNDLE"));
    let mut sections = 0;
    // A section with no direction line gets `a=sendrecv`, SDP's default:
    // a strict parser wants exactly one per section, and a caller's offer
    // (Iris Halden's, 2026-09-29) came without one on its audio.
    let mut section_has_direction = true;
    let is_direction = |l: &str| matches!(l.trim_end(), "a=sendrecv" | "a=sendonly" | "a=recvonly" | "a=inactive");
    // A section that names no DTLS role gets `a=setup:passive`, so that the
    // answer says `active` as it does to `actpass` (below). The conference
    // server rings a group call with an offer that names none (2026-12-01):
    // the engine then answered `passive`, and the service ended the call
    // within a second, 410 SdpParsingFailure. A desktop client's offer
    // names none either, and the web client answers it `active` too.
    let session_names_role = teams_sdp.split(sep).take_while(|l| !l.starts_with("m=")).any(|l| l.starts_with("a=setup:"));
    let mut section_has_role = true;
    let close_section = |out: &mut Vec<String>, has_direction: bool, has_role: bool| {
        // After the section's own `a=mid:`, or at its end where it has
        // none (a rejected section: `m=video 0 RTP/SAVP 34` and no more),
        // never in the section before it: the web client's offer with its
        // share section rejected gave the camera's two roles and two
        // directions, and was not answered (2026-12-09).
        let from = out.iter().rposition(|l| l.starts_with("m=")).unwrap_or(0);
        let at = out[from..].iter().rposition(|l| l.starts_with("a=mid:")).map(|i| from + i + 1).unwrap_or(out.len());
        if !has_role {
            out.insert(at, "a=setup:passive".to_string());
        }
        if !has_direction {
            out.insert(at, "a=sendrecv".to_string());
        }
    };
    for line in teams_sdp.split(sep) {
        if let Some(rest) = line.strip_prefix("m=") {
            close_section(&mut out, section_has_direction, section_has_role);
            section_has_direction = false;
            section_has_role = session_names_role;
            sections += 1;
            in_data = rest.starts_with("x-data");
            if in_data {
                let port = rest.split_whitespace().nth(1).unwrap_or("9");
                out.push(format!("m=application {port} UDP/DTLS/SCTP webrtc-datachannel"));
            } else {
                // The service's own offers (a call moved onto its media
                // relay) say `RTP/AVP`; either profile is the one transport.
                out.push(format!("m={}", rest.replacen(TEAMS_PROTO, WEBRTC_PROTO, 1).replacen(" RTP/AVP ", &format!(" {WEBRTC_PROTO} "), 1)));
            }
            continue;
        }
        if line.starts_with("b=CT:")
            || line.starts_with("a=x-")
            || line.starts_with("a=label:")
            || line.starts_with("a=rtcp:")
            || line.ends_with(" rrtr")
        {
            continue;
        }
        if in_data && (line.starts_with("a=rtpmap:") || line.starts_with("a=fmtp:")) {
            continue;
        }
        if let Some(c) = line.strip_prefix("a=candidate:") {
            let f: Vec<&str> = c.split_whitespace().collect();
            if f.get(2).is_some_and(|t| !t.eq_ignore_ascii_case("udp")) || (bundled && sections > 1) {
                continue;
            }
            // The desktop client's relay candidates end in `MTURNID <n>`,
            // which a standard parser takes for no candidate at all: the
            // line is dropped whole, and the caller's relay, the one
            // address of theirs that needs no way through their network,
            // is never tried (every call answered before 2026-11-12).
            if let Some(at) = f.iter().position(|x| *x == "MTURNID") {
                out.push(format!("a=candidate:{}", f[..at].join(" ")));
                continue;
            }
        }
        if line.starts_with("a=extmap:") {
            out.push(line.replace("http:\\\\", "http://").replace('\\', "/"));
            continue;
        }
        // The DTLS role: the web client answers every offer from the calling
        // service as the DTLS client (`a=setup:active`, captured 2026-09-22,
        // an incoming call and the renegotiations after someone was added),
        // and the mixer expects it. str0m takes the passive role against an
        // `actpass` offer and only inverts a definite one, so the offer is
        // given as `passive` here: our answer then says `active`, and our
        // DTLS engine opens the handshake.
        if line.starts_with("a=setup:") {
            section_has_role = true;
        }
        if line.trim_end() == "a=setup:actpass" {
            out.push("a=setup:passive".to_string());
            continue;
        }
        if is_direction(line) {
            section_has_direction = true;
        }
        out.push(line.to_string());
    }
    close_section(&mut out, section_has_direction, section_has_role);
    out.join(sep)
}

/// The mid of each `m=` section of an SDP, in order (empty where a section
/// names none).
pub fn section_mids(sdp: &str) -> Vec<String> {
    let mut mids: Vec<String> = Vec::new();
    for line in sdp.lines() {
        if line.starts_with("m=") {
            mids.push(String::new());
        } else if let (Some(mid), Some(last)) = (line.strip_prefix("a=mid:"), mids.last_mut()) {
            *last = mid.trim().to_string();
        }
    }
    mids
}

/// A peer's offer (standard SDP) with each section it rejects (port 0: the
/// web client's share section in every offer it makes while it shares
/// nothing, with no mid) given to the engine as an inactive one under the
/// mid the engine has there (`mids`, by section), written after the
/// offer's first live video section: the engine stops a rejected section
/// for good, and the share's must stay ours to offer later. The sections
/// so revived, by index: the answer rejects them again
/// ([`reject_sections`]).
pub fn revive_rejected(standard: &str, mids: &[String]) -> (String, Vec<usize>) {
    let sep = line_sep(standard);
    let mut sections = by_section(standard, sep);
    let session = sections.remove(0);
    let rejected = |lines: &[&str]| lines.first().is_some_and(|m| m.split_whitespace().nth(1) == Some("0"));
    let Some(template) = sections.iter().find(|lines| lines.first().is_some_and(|m| m.starts_with("m=video ")) && !rejected(lines)).cloned() else {
        return (standard.to_string(), Vec::new());
    };
    let revived: Vec<usize> = (0..sections.len()).filter(|i| rejected(&sections[*i]) && sections[*i][0].starts_with("m=video ") && mids.get(*i).is_some_and(|m| !m.is_empty())).collect();
    if revived.is_empty() {
        return (standard.to_string(), revived);
    }
    let mut out: Vec<String> = Vec::new();
    for line in session {
        match line.strip_prefix("a=group:BUNDLE") {
            Some(listed) => {
                let mut group: Vec<&str> = listed.split_whitespace().collect();
                group.extend(revived.iter().map(|i| mids[*i].as_str()).filter(|mid| !listed.split_whitespace().any(|m| m == *mid)));
                out.push(format!("a=group:BUNDLE {}", group.join(" ")));
            }
            None => out.push(line.to_string()),
        }
    }
    const NOT_COPIED: [&str; 7] = ["a=mid:", "a=ssrc", "a=msid:", "a=candidate:", "a=end-of-candidates", "a=sendrecv", "a=sendonly"];
    for (i, lines) in sections.iter().enumerate() {
        if !revived.contains(&i) {
            out.extend(lines.iter().map(|l| l.to_string()));
            continue;
        }
        out.extend(template.iter().filter(|l| !NOT_COPIED.iter().any(|p| l.starts_with(p)) && !matches!(l.trim_end(), "a=recvonly" | "a=inactive")).map(|l| l.to_string()));
        out.push(format!("a=mid:{}", mids[i]));
        out.push("a=inactive".to_string());
    }
    let mut text = out.join(sep);
    if standard.ends_with(sep) {
        text.push_str(sep);
    }
    (text, revived)
}

/// Our answer (in the dialect) with the sections `rejected` (by index)
/// rejected as the offer rejects them: each as the offer has it, and out of
/// the bundle. See [`revive_rejected`].
pub fn reject_sections(teams_answer: &str, teams_offer: &str, rejected: &[usize]) -> String {
    if rejected.is_empty() {
        return teams_answer.to_string();
    }
    let sep = line_sep(teams_answer);
    let mut sections = by_section(teams_answer, sep);
    let session = sections.remove(0);
    let mut offered = by_section(teams_offer, line_sep(teams_offer));
    offered.remove(0);
    let gone: Vec<&str> = rejected.iter().filter_map(|i| sections.get(*i)?.iter().find_map(|l| l.strip_prefix("a=mid:"))).map(str::trim).collect();
    let mut out: Vec<String> = Vec::new();
    for line in session {
        match line.strip_prefix("a=group:BUNDLE") {
            Some(listed) => out.push(format!("a=group:BUNDLE {}", listed.split_whitespace().filter(|m| !gone.contains(m)).collect::<Vec<_>>().join(" "))),
            None => out.push(line.to_string()),
        }
    }
    for (i, lines) in sections.iter().enumerate() {
        match (rejected.contains(&i), offered.get(i)) {
            (true, Some(theirs)) => out.extend(theirs.iter().map(|l| l.to_string())),
            _ => out.extend(lines.iter().map(|l| l.to_string())),
        }
    }
    let mut text = out.join(sep);
    if teams_answer.ends_with(sep) {
        text.push_str(sep);
    }
    text
}

/// The ssrcs each section of a description in the dialect says it sends
/// on (`a=x-ssrc-range:lo-hi`), by section; `(u32::MAX, 0)`, which holds
/// none, where a section gives no range.
pub fn ssrc_ranges(teams_sdp: &str) -> Vec<(u32, u32)> {
    let mut ranges: Vec<(u32, u32)> = Vec::new();
    for line in teams_sdp.lines() {
        if line.starts_with("m=") {
            ranges.push((u32::MAX, 0));
        } else if let (Some(range), Some(last)) = (line.strip_prefix("a=x-ssrc-range:"), ranges.last_mut()) {
            if let Some((Ok(lo), Ok(hi))) = range.trim().split_once('-').map(|(lo, hi)| (lo.parse::<u32>(), hi.parse::<u32>())) {
                *last = (lo, hi);
            }
        }
    }
    ranges
}

/// `sdp` with each section's mid set to `mids`' for its place (a section
/// with no mid, or an empty name for it, is left), and the bundle's names
/// with them. A call we place has two names for a section: the engine's
/// own (it makes them up, and nothing lets us choose them) and the number
/// our offer gives it on the wire, as every Teams client's offer does. A
/// description is put in the engine's names before the engine reads it and
/// in the wire's before it is sent (`RustMedia::for_engine`,
/// `RustMedia::on_the_wire`).
pub fn with_section_mids(sdp: &str, mids: &[String]) -> String {
    let sep = line_sep(sdp);
    let mut renames: Vec<(String, String)> = Vec::new();
    let mut section: Option<usize> = None;
    let mut out: Vec<String> = Vec::new();
    for line in sdp.split(sep) {
        if line.starts_with("m=") {
            section = Some(section.map_or(0, |i| i + 1));
        }
        match (line.strip_prefix("a=mid:"), section.and_then(|i| mids.get(i)).filter(|m| !m.is_empty())) {
            (Some(old), Some(new)) => {
                renames.push((old.trim().to_string(), new.clone()));
                out.push(format!("a=mid:{new}"));
            }
            _ => out.push(line.to_string()),
        }
    }
    for line in out.iter_mut() {
        if let Some(listed) = line.strip_prefix("a=group:BUNDLE") {
            let named: Vec<&str> = listed.split_whitespace().map(|mid| renames.iter().find(|(old, _)| old == mid).map_or(mid, |(_, new)| new.as_str())).collect();
            *line = format!("a=group:BUNDLE {}", named.join(" "));
        }
    }
    out.join(sep)
}

/// `sdp` without the header extension that names a packet's section (its
/// mid): what the engine is shown where its names are not the wire's, so
/// that it sends none. A browser drops a packet that names a section it
/// does not know, and takes one that names none by its ssrc: before
/// 2026-12-09 every packet of a call we placed named the engine's own
/// section, and the other person heard nothing.
pub fn without_mid_extension(sdp: &str) -> String {
    let sep = line_sep(sdp);
    sdp.split(sep).filter(|l| !(l.starts_with("a=extmap:") && l.trim_end().ends_with(" urn:ietf:params:rtp-hdrext:sdes:mid"))).collect::<Vec<_>>().join(sep)
}

/// The answer made for the engine from our own offer
/// ([`from_teams_answer`], which keeps our directions: a meeting's server
/// is told what we send by other means) with each video section's
/// direction as the other person's client answered it (`teams_answer`, in
/// the dialect). A person's client answers our camera's section
/// `inactive` while neither camera is on, and the engine has to know: an
/// offer of ours for the camera is made only where it changes something.
pub fn with_answered_directions(templated: &str, teams_answer: &str) -> String {
    let sep = line_sep(templated);
    let direction = |l: &str| matches!(l.trim_end(), "a=sendrecv" | "a=sendonly" | "a=recvonly" | "a=inactive");
    let mut theirs = by_section(teams_answer, line_sep(teams_answer));
    theirs.remove(0);
    let mut section: Option<usize> = None;
    let mut video = false;
    let mut out: Vec<String> = Vec::new();
    for line in templated.split(sep) {
        if line.starts_with("m=") {
            section = Some(section.map_or(0, |i| i + 1));
            video = line.starts_with("m=video ");
        }
        let answered = section.and_then(|i| theirs.get(i)).and_then(|lines| lines.iter().copied().find(|l| direction(l)));
        match (video && direction(line), answered) {
            (true, Some(theirs)) => out.push(theirs.trim_end().to_string()),
            _ => out.push(line.to_string()),
        }
    }
    out.join(sep)
}

/// Our answer to a caller's offer, in Teams' NGC dialect: the offer's
/// shaping, with the caller's mids and section labels kept and rejected
/// sections left at port 0 (see `shape`).
///
/// An answer to the conference server's offer is then written as the web
/// client writes its own ([`as_the_web_client_answers`]).
pub fn to_teams_answer(webrtc_answer: &str, callers_offer: &str) -> String {
    as_the_web_client_answers(&shape(webrtc_answer, Some(callers_offer)), callers_offer)
}

/// Build the SDP answer our WebRTC stack will accept for `set-remote-description`.
///
/// A strict stack validates the answer against *its own* offer (DTLS `setup`,
/// media direction, mids, codecs), and Teams' NGC answer does not line up
/// attribute-for-attribute. So we use our offer as the template and graft in
/// only what Teams negotiated, section by section (the audio m-line first,
/// then each video m-line in order):
/// - remote ICE credentials, DTLS fingerprint and `setup` (Teams is `passive`;
///   our offer is `actpass`, and `actpass`+`actpass` is rejected as illegal);
/// - the relay address/port on every m-line and c-line (a section Teams
///   rejected keeps port 0);
/// - Teams' relay ICE candidates, sanitized (its UDP relays carry a trailing
///   non-standard `MTURNID <n>` token and it offers `tcp-pass` relays, both of
///   which standard parsers reject), placed in the first section;
/// - the SSRCs Teams will send per section, declared as `a=ssrc` lines. Teams
///   only gives `a=x-ssrc-range:lo-hi` and its SFU never sets the `mid` RTP
///   extension, so without explicit declarations every packet is dropped.
pub fn from_teams_answer(local_offer: &str, teams_sdp: &str) -> String {
    let sep = line_sep(local_offer);

    // ---- What Teams negotiated ----
    let field = |key: &str| {
        teams_sdp
            .lines()
            .find_map(|l| l.strip_prefix(key))
            .map(|s| s.trim().to_string())
    };
    let r_ufrag = field("a=ice-ufrag:").unwrap_or_default();
    let r_pwd = field("a=ice-pwd:").unwrap_or_default();
    let r_fingerprint = field("a=fingerprint:").unwrap_or_default();
    let r_setup = field("a=setup:").unwrap_or_else(|| "passive".into());
    let relay_ip = teams_sdp
        .lines()
        .find_map(|l| l.strip_prefix("c=IN IP4 ").map(|s| s.trim().to_string()));
    // Per Teams m-section: (port, ssrcs from x-ssrc-range, FID pairs).
    // The data section gets a pseudo range too; nothing is declared for it.
    struct RemoteSection {
        port: String,
        ssrcs: Vec<u32>,
        fids: Vec<(u32, u32)>,
    }
    let mut remote: Vec<RemoteSection> = Vec::new();
    for l in teams_sdp.lines() {
        if let Some(rest) = l.strip_prefix("m=") {
            let port = rest.split_whitespace().nth(1).unwrap_or("0").to_string();
            remote.push(RemoteSection { port, ssrcs: Vec::new(), fids: Vec::new() });
        } else if let Some(r) = l.strip_prefix("a=x-ssrc-range:") {
            if let (Some(cur), Some((lo, hi))) = (remote.last_mut(), r.trim().split_once('-')) {
                if let (Ok(lo), Ok(hi)) = (lo.parse::<u32>(), hi.parse::<u32>()) {
                    cur.ssrcs.extend(lo..=hi.min(lo + 127));
                }
            }
        } else if let Some(pair) = l.strip_prefix("a=ssrc-group:FID ") {
            let named: Vec<u32> = pair.split_whitespace().filter_map(|n| n.parse().ok()).collect();
            if let (Some(cur), [main, resend]) = (remote.last_mut(), named.as_slice()) {
                cur.fids.push((*main, *resend));
            }
        }
    }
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

    // ---- Walk our offer, section by section ----
    let mut out: Vec<String> = Vec::new();
    let mut section: Option<usize> = None; // index into `remote` for the current m-section
    let flush_transport = |out: &mut Vec<String>, idx: usize, is_data: bool| {
        if idx == 0 {
            out.extend(candidates.iter().cloned());
            out.push("a=end-of-candidates".to_string());
        }
        if is_data {
            return;
        }
        if let Some(r) = remote.get(idx) {
            for &(main, resend) in &r.fids {
                out.push(format!("a=ssrc-group:FID {main} {resend}"));
            }
            if !r.fids.is_empty() {
                // Keep primary and RTX SSRCs from explicit FID pairs so str0m
                // pairs RTX/NACK cleanly instead of declaring the RTX half of a
                // 100-wide SFU range as primary streams.
                let mut emitted = Vec::new();
                for &(main, resend) in &r.fids {
                    for ssrc in [main, resend] {
                        if !emitted.contains(&ssrc) {
                            emitted.push(ssrc);
                            out.push(format!("a=ssrc:{ssrc} cname:teams-sfu"));
                        }
                    }
                }
            } else {
                for ssrc in &r.ssrcs {
                    out.push(format!("a=ssrc:{ssrc} cname:teams-sfu"));
                }
            }
        }
    };
    let mut in_data = false;
    for line in local_offer.split(sep) {
        if let Some(rest) = line.strip_prefix("m=") {
            if let Some(prev) = section {
                flush_transport(&mut out, prev, in_data);
            }
            in_data = rest.starts_with("application");
            let idx = section.map(|i| i + 1).unwrap_or(0);
            section = Some(idx);
            let port = remote.get(idx).map(|r| r.port.as_str()).unwrap_or("0");
            let mut parts: Vec<&str> = rest.split_whitespace().collect();
            if parts.len() >= 2 {
                parts[1] = port;
            }
            // The template is our own offer, so the profile token is already the
            // standard one; only the port changes.
            out.push(format!("m={}", parts.join(" ")));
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
        // The template is our offer, so a section offered one way is
        // answered the other way round.
        if line == "a=recvonly" || line == "a=sendonly" {
            out.push(if line == "a=recvonly" { "a=sendonly" } else { "a=recvonly" }.to_string());
            continue;
        }
        // Our local transport/stream lines are replaced by Teams' (flushed at
        // the end of each section).
        if line.starts_with("a=candidate:")
            || line == "a=end-of-candidates"
            || line.starts_with("a=ssrc")
        {
            continue;
        }
        if line.is_empty() {
            continue;
        }
        out.push(line.to_string());
    }
    if let Some(prev) = section {
        flush_transport(&mut out, prev, in_data);
    }
    out.push(String::new());
    out.join(sep)
}

/// The DTLS certificate fingerprint an SDP names (its first; Teams repeats
/// the one in every section), uppercased: the same peer re-offering keeps
/// it, a new peer (the conference server taking a call over) brings its own.
pub fn fingerprint(sdp: &str) -> Option<String> {
    sdp.lines()
        .find_map(|l| l.trim().strip_prefix("a=fingerprint:"))
        .map(|f| f.trim().to_ascii_uppercase())
}

/// The `a=x-source-streamid` Teams assigns to one of our m-sections in its
/// answer: the `streamMsid` a video source request must name.
pub fn source_stream_id(teams_sdp: &str, mid: &str) -> Option<String> {
    let want = format!("a=mid:{mid}");
    teams_sdp
        .split("\nm=")
        .find(|section| section.lines().any(|l| l.trim_end() == want))
        .and_then(|section| {
            section
                .lines()
                .find_map(|l| l.trim_end().strip_prefix("a=x-source-streamid:").map(str::to_string))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_camera_sections_are_offered_as_one_endpoint() {
        let shaped = [
            "v=0",
            "a=msid-semantic: WMS aud - -",
            "m=audio 1 RTP/SAVP 111",
            "a=label:main-audio",
            "a=ssrc:1 cname:aud",
            "m=video 1 RTP/SAVP 107 99",
            "a=label:main-video",
            "a=ssrc:2 cname:cam1",
            "a=ssrc:3 cname:cam1",
            "a=ssrc-group:FID 2 3",
            "m=video 1 RTP/SAVP 107 99",
            "a=label:main-video",
            "a=ssrc:4 cname:cam2",
            "a=ssrc:4 msid:- cam2",
            "m=video 1 RTP/SAVP 107 99",
            "a=label:applicationsharing-video",
            "a=ssrc:6 cname:share",
            "",
        ]
        .join("\r\n");
        let out = as_one_endpoint(&shaped);
        assert!(out.contains("a=msid-semantic: WMS *\r\n"));
        assert!(out.contains("a=ssrc:1 cname:aud\r\n"), "audio keeps its own");
        assert!(out.contains("a=ssrc:4 cname:cam1\r\n"), "the second camera section takes the first's");
        assert!(out.contains("a=ssrc:4 msid:- cam2\r\n"), "only the cname changes");
        assert!(out.contains("a=ssrc:6 cname:share\r\n"), "the share sends under its own");
        assert_eq!(out.matches("cname:cam2").count(), 0);
        assert!(out.ends_with("\r\n"));
    }

    #[test]
    fn a_meetings_sections_are_written_as_the_web_client_writes_them() {
        let camera = |mid: u8, ssrc: u32, direction: &str| {
            [
                "m=video 43433 RTP/SAVP 107 99 45 46".to_string(),
                "c=IN IP4 10.1.2.3".to_string(),
                "a=x-signaling-fb:* x-message app send:src recv:src,vc".to_string(),
                format!("a=x-ssrc-range:{ssrc}-{ssrc}"),
                "a=label:main-video".to_string(),
                "a=ice-ufrag:U".to_string(),
                "a=setup:actpass".to_string(),
                format!("a=mid:{mid}"),
                "a=extmap:2 http://www.webrtc.org/experiments/rtp-hdrext/abs-send-time".to_string(),
                "a=extmap:3 http://www.ietf.org/id/draft-holmer-rmcat-transport-wide-cc-extensions-01".to_string(),
                "a=extmap:4 urn:ietf:params:rtp-hdrext:sdes:mid".to_string(),
                format!("a={direction}"),
                "a=msid:- track".to_string(),
                "a=rtcp-mux".to_string(),
                "a=rtpmap:107 H264/90000".to_string(),
                "a=rtcp-fb:107 goog-remb".to_string(),
                "a=rtcp-fb:107 nack pli".to_string(),
                "a=fmtp:107 level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=64001f".to_string(),
                "a=rtpmap:99 rtx/90000".to_string(),
                "a=fmtp:99 apt=107".to_string(),
                "a=rtpmap:45 AV1/90000".to_string(),
                "a=rtpmap:46 rtx/90000".to_string(),
                "a=fmtp:46 apt=45".to_string(),
                format!("a=ssrc:{ssrc} cname:cam"),
            ]
            .join("\r\n")
        };
        let session = "v=0\r\no=str0m-0.23.1 77 2 IN IP4 0.0.0.0\r\ns=-\r\nb=CT:4000\r\nt=0 0\r\na=group:BUNDLE 0 1 2 3 4 5 6\r\na=extmap-allow-mixed\r\na=msid-semantic: WMS *";
        let audio = "m=audio 43433 RTP/SAVP 111 13 126 0 8\r\nc=IN IP4 10.1.2.3\r\na=label:main-audio\r\na=mid:0\r\na=extmap:1 urn:ietf:params:rtp-hdrext:ssrc-audio-level\r\na=extmap:2 http://www.webrtc.org/experiments/rtp-hdrext/abs-send-time\r\na=extmap:10 urn:ietf:params:rtp-hdrext:sdes:rtp-stream-id\r\na=sendrecv\r\na=rtcp-mux\r\na=rtpmap:111 opus/48000/2\r\na=rtcp-fb:111 rrtr\r\na=rtpmap:13 CN/8000\r\na=fmtp:111 minptime=10;useinbandfec=1;usedtx=1";
        let share = camera(5, 50, "sendrecv").replace("main-video", "applicationsharing-video");
        let data = "m=x-data 43433 RTP/SAVP 127 126\r\na=rtcp-mux\r\na=label:data\r\na=mid:6\r\n";
        let cameras = [camera(1, 10, "sendrecv"), camera(2, 20, "sendrecv"), camera(3, 30, "recvonly"), camera(4, 40, "recvonly")];
        let meeting = [session, audio, &cameras[0], &cameras[1], &cameras[2], &cameras[3], &share, data].join("\r\n");
        let out = as_the_web_client_writes_video(&meeting);
        let sections: Vec<&str> = out.split("\r\nm=").collect();
        assert_eq!(sections.len(), 8);

        // The session: the origin as Chrome writes it, the attributes in
        // its order, and the mids making room after the cameras for the
        // streams the last receive-only section stands for.
        assert_eq!(
            sections[0],
            "v=0\r\no=- 77 2 IN IP4 127.0.0.1\r\ns=-\r\nb=CT:4000\r\nt=0 0\r\na=extmap-allow-mixed\r\na=msid-semantic: WMS *\r\na=group:BUNDLE 0 1 2 3 11 12 13"
        );
        // The audio: the web client's codecs after Opus, its parameters,
        // its feedback and its extensions, in its order.
        assert_eq!(
            sections[1],
            "audio 43433 RTP/SAVP 111 9 0 8 13 110 126\r\nc=IN IP4 10.1.2.3\r\na=rtpmap:111 opus/48000/2\r\na=rtpmap:9 G722/8000\r\na=rtpmap:0 PCMU/8000\r\na=rtpmap:8 PCMA/8000\r\na=rtpmap:13 CN/8000\r\na=rtpmap:110 telephone-event/48000\r\na=rtpmap:126 telephone-event/8000\r\na=fmtp:111 minptime=10;useinbandfec=1\r\na=rtcp:43433\r\na=rtcp-fb:111 transport-cc\r\na=extmap:1 urn:ietf:params:rtp-hdrext:ssrc-audio-level\r\na=extmap:2 http:\\\\www.webrtc.org\\experiments\\rtp-hdrext\\abs-send-time\r\na=mid:0\r\na=sendrecv\r\na=rtcp-mux\r\na=label:main-audio"
        );
        assert_eq!(sections[7], "x-data 43433 RTP/SAVP 127 126\r\na=mid:13\r\na=rtcp-mux\r\na=label:data\r\n");

        // A camera that sends, whole.
        let extensions: String = VIDEO_EXTENSIONS.iter().map(|(id, _, spelt)| format!("a=extmap:{id} {spelt}\r\n")).collect();
        let sends = |mid: u8, ssrc: u32, max_fps: u32, label: &str| {
            format!(
                "video 43433 RTP/SAVP 107 45 99 46\r\nc=IN IP4 10.1.2.3\r\na=x-signaling-fb:* x-message app send:src recv:src,vc\r\na=x-ssrc-range:{ssrc}-{ssrc}\r\n\
                 a=rtpmap:107 H264/90000\r\na=rtpmap:45 AV1/90000\r\na=rtpmap:99 rtx/90000\r\na=rtpmap:46 rtx/90000\r\n\
                 a=fmtp:107 level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=64001f;max-fs=8160;max-mbps=244800;max-fps={max_fps}\r\na=fmtp:99 apt=107\r\n\
                 a=fmtp:45 level-idx=5;profile=0;tier=0\r\na=fmtp:46 apt=45\r\na=rtcp:43433\r\n\
                 a=rtcp-fb:* goog-remb\r\na=rtcp-fb:* transport-cc\r\na=rtcp-fb:* ccm fir\r\na=rtcp-fb:* nack\r\na=rtcp-fb:* nack pli\r\n\
                 {extensions}a=setup:actpass\r\na=mid:{mid}\r\na=msid:- track\r\na=sendrecv\r\na=ice-ufrag:U\r\na=ssrc:{ssrc} cname:cam\r\na=rtcp-mux\r\na=rtcp-rsize\r\na=label:{label}"
            )
        };
        assert_eq!(sections[2], sends(1, 10, 3000, "main-video"));
        assert_eq!(sections[3], sends(2, 20, 3000, "main-video"));
        assert_eq!(sections[6], sends(12, 50, 1500, "applicationsharing-video"));

        // One that only receives: Chrome's decode-only codecs too, ssrc 1
        // under the cameras' CNAME, no stream of its own; the last stands
        // for more streams where the other has the range 1 to 1.
        let receives = |mid: u8, range: &str| {
            format!(
                "video 43433 RTP/SAVP 107 41 43 45 47 99 42 44 46 48\r\nc=IN IP4 10.1.2.3\r\n{range}\
                 a=rtpmap:107 H264/90000\r\na=rtpmap:41 H264/90000\r\na=rtpmap:43 H264/90000\r\na=rtpmap:45 AV1/90000\r\na=rtpmap:47 AV1/90000\r\n\
                 a=rtpmap:99 rtx/90000\r\na=rtpmap:42 rtx/90000\r\na=rtpmap:44 rtx/90000\r\na=rtpmap:46 rtx/90000\r\na=rtpmap:48 rtx/90000\r\n\
                 a=fmtp:107 level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=64001f;max-fs=8160;max-mbps=244800;max-fps=3000\r\na=fmtp:99 apt=107\r\n\
                 a=fmtp:41 level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=f4001f\r\na=fmtp:42 apt=41\r\n\
                 a=fmtp:43 level-asymmetry-allowed=1;packetization-mode=0;profile-level-id=f4001f\r\na=fmtp:44 apt=43\r\n\
                 a=fmtp:45 level-idx=5;profile=0;tier=0\r\na=fmtp:46 apt=45\r\na=fmtp:47 level-idx=5;profile=1;tier=0\r\na=fmtp:48 apt=47\r\na=rtcp:43433\r\n\
                 a=rtcp-fb:* goog-remb\r\na=rtcp-fb:* transport-cc\r\na=rtcp-fb:* ccm fir\r\na=rtcp-fb:* nack\r\na=rtcp-fb:* nack pli\r\n\
                 {extensions}a=setup:actpass\r\na=mid:{mid}\r\na=recvonly\r\na=ice-ufrag:U\r\na=ssrc:1 cname:cam\r\na=rtcp-mux\r\na=rtcp-rsize\r\na=label:main-video"
            )
        };
        assert_eq!(sections[4], receives(3, "a=x-signaling-fb:* x-message app send:src recv:src,vc\r\na=x-ssrc-range:1-1\r\n"));
        assert_eq!(sections[5], receives(11, "a=x-multi-stream:8 1 1 1\r\na=x-signaling-fb:* x-message app send:src recv:src,vc\r\n"));

        // What is sent comes back as the stack wrote it.
        assert!(from_teams_offer(&out).contains("a=extmap:3 http://www.ietf.org/id/draft-holmer-rmcat-transport-wide-cc-extensions-01"));

        // One camera section is a direct call's offer, left as it is.
        let direct = [session, audio, &cameras[0], &share, data].join("\r\n");
        assert_eq!(as_the_web_client_writes_video(&direct), direct);
    }

    #[test]
    fn a_fingerprint_is_read_whatever_its_case() {
        let a = "v=0\r\nm=audio 1 RTP/SAVP 102\r\na=fingerprint:sha-256 72:9b:33\r\na=setup:active\r\n";
        let b = "v=0\nm=audio 1 RTP/SAVP 102\na=fingerprint:sha-256 72:9B:33\nm=video 1 RTP/SAVP 107\na=fingerprint:sha-256 72:9B:33\n";
        assert_eq!(fingerprint(a).as_deref(), Some("SHA-256 72:9B:33"));
        assert_eq!(fingerprint(a), fingerprint(b));
        assert_eq!(fingerprint("v=0\nm=audio 1 RTP/SAVP 102\n"), None);
    }

    #[test]
    fn data_channel_section_becomes_teams_x_data() {
        let offer = "v=0\r\ns=-\r\na=group:BUNDLE a v d\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\nc=IN IP4 0.0.0.0\r\na=candidate:1 1 udp 2 10.1.2.3 5000 typ host\r\na=mid:a\r\na=ssrc:1000 cname:x\r\nm=video 9 UDP/TLS/RTP/SAVPF 107 99\r\nc=IN IP4 0.0.0.0\r\na=mid:v\r\na=ssrc:2000 cname:x\r\nm=application 9 UDP/DTLS/SCTP webrtc-datachannel\r\nc=IN IP4 0.0.0.0\r\na=mid:d\r\na=sctp-port:5000\r\na=max-message-size:262144\r\n";
        let teams = to_teams_offer(offer);
        assert!(teams.contains("m=x-data 5000 RTP/SAVP 127 126\r\nc=IN IP4 10.1.2.3\r\na=x-data-protocol:sctp\r\na=x-ssrc-range:1007-1007\r\na=rtpmap:127 x-data/90000\r\na=rtpmap:126 rtx/90000\r\na=fmtp:126 apt=127\r\na=sendrecv\r\na=rtcp-mux\r\na=label:data\r\na=mid:2\r\na=sctp-port:5000"), "{teams}");
        assert!(teams.contains("a=group:BUNDLE 0 1 2"));
        // The data section is not a video section: exactly one main-video label.
        assert_eq!(teams.matches("a=label:").count(), 3);
        assert!(teams.contains("a=label:main-video"));

        // Coming back, the application m-line keeps its standard form with
        // Teams' port and gets no ssrc declarations.
        let answer = "v=0\r\nc=IN IP4 52.1.1.1\r\nm=audio 3480 RTP/SAVP 111\r\na=x-ssrc-range:26-26\r\na=setup:passive\r\nm=video 3480 RTP/SAVP 107 99\r\na=x-ssrc-range:27-27\r\nm=x-data 3480 RTP/SAVP 127 126\r\na=x-ssrc-range:99-99\r\n";
        let ours = from_teams_answer(offer, answer);
        assert!(ours.contains("m=application 3480 UDP/DTLS/SCTP webrtc-datachannel"), "{ours}");
        assert!(!ours.contains("a=ssrc:99 "), "{ours}");
        assert!(ours.contains("a=ssrc:27 cname:teams-sfu"));
    }

    #[test]
    fn source_stream_id_is_per_section() {
        let sdp = "v=0\r\nm=audio 1 RTP/SAVP 111\r\na=x-source-streamid:5674\r\na=mid:0\r\nm=video 1 RTP/SAVP 107\r\na=x-source-streamid:5675\r\na=mid:1\r\nm=video 1 RTP/SAVP 107\r\na=x-source-streamid:5676\r\na=mid:2\r\n";
        assert_eq!(source_stream_id(sdp, "1").as_deref(), Some("5675"));
        assert_eq!(source_stream_id(sdp, "2").as_deref(), Some("5676"));
        assert_eq!(source_stream_id(sdp, "7"), None);
    }

    const CAPTURED_OFFER: &str = include_str!("../../../../tests/fixtures/offer.sdp");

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
        assert!(out.contains("a=candidate:1 1 UDP 54001663 52.115.206.68 3480 typ relay raddr 10.0.0.1 rport 3480"));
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
    fn answer_preserves_fid_pairs_without_registering_rtx_as_primary() {
        let offer = "v=0\r\ns=-\r\nt=0 0\r\na=group:BUNDLE 0 1\r\n\
             m=audio 9 UDP/TLS/RTP/SAVPF 111\r\nc=IN IP4 0.0.0.0\r\na=setup:actpass\r\n\
             a=ice-ufrag:L\r\na=ice-pwd:P\r\na=mid:0\r\na=sendrecv\r\na=ssrc:1 cname:x\r\n\
             m=video 9 UDP/TLS/RTP/SAVPF 107 99\r\nc=IN IP4 0.0.0.0\r\na=setup:actpass\r\n\
             a=ice-ufrag:L\r\na=ice-pwd:P\r\na=mid:1\r\na=sendrecv\r\na=ssrc:2 cname:x\r\n";
        let teams = "m=audio 3478 RTP/SAVP 111\r\nc=IN IP4 52.1.1.1\r\na=setup:passive\r\n\
             a=ice-ufrag:R\r\na=ice-pwd:RP\r\na=x-ssrc-range:23001-23001\r\n\
             m=video 3478 RTP/SAVP 107 99\r\nc=IN IP4 52.1.1.1\r\n\
             a=ssrc-group:FID 23002 23052\r\na=x-ssrc-range:23002-23101\r\n";
        let out = from_teams_answer(offer, teams);
        assert!(out.contains("a=ssrc-group:FID 23002 23052"), "{out}");
        assert!(out.contains("a=ssrc:23002 cname:teams-sfu"), "{out}");
        assert!(out.contains("a=ssrc:23052 cname:teams-sfu"), "{out}");
        assert!(!out.contains("a=ssrc:23053 cname:teams-sfu"), "unpaired RTX range must not flood primary SSRCs: {out}");
    }

    #[test]
    fn answer_maps_video_sections_by_order() {
        // Audio + one video section; Teams accepts the video (real port) and
        // declares its ssrc range. The video ssrcs must land in the video section.
        let offer = "v=0\r\ns=-\r\nt=0 0\r\na=group:BUNDLE 0 1\r\n\
             m=audio 9 UDP/TLS/RTP/SAVPF 111\r\nc=IN IP4 0.0.0.0\r\na=setup:actpass\r\n\
             a=ice-ufrag:L\r\na=ice-pwd:P\r\na=mid:0\r\na=sendrecv\r\na=ssrc:1 cname:x\r\n\
             m=video 9 UDP/TLS/RTP/SAVPF 108\r\nc=IN IP4 0.0.0.0\r\na=setup:actpass\r\n\
             a=ice-ufrag:L\r\na=ice-pwd:P\r\na=mid:1\r\na=sendrecv\r\na=ssrc:2 cname:x\r\n";
        let teams = "m=audio 3480 RTP/SAVP 111\r\nc=IN IP4 52.1.1.1\r\na=setup:passive\r\n\
             a=ice-ufrag:R\r\na=ice-pwd:RP\r\na=x-ssrc-range:1000-1000\r\n\
             a=candidate:1 1 UDP 1 52.1.1.1 3480 typ relay raddr 10.0.0.1 rport 3480\r\n\
             m=video 3480 RTP/SAVP 108\r\nc=IN IP4 52.1.1.1\r\na=x-ssrc-range:2000-2001\r\n";
        let out = from_teams_answer(offer, teams);
        let video_start = out.find("m=video").unwrap();
        let (audio_part, video_part) = out.split_at(video_start);
        assert!(audio_part.contains("a=ssrc:1000 cname:teams-sfu"));
        assert!(audio_part.contains("a=candidate:1 1 UDP 1 52.1.1.1 3480"));
        assert!(video_part.contains("m=video 3480 UDP/TLS/RTP/SAVPF 108"));
        assert!(video_part.contains("a=ssrc:2000 cname:teams-sfu"));
        assert!(video_part.contains("a=ssrc:2001 cname:teams-sfu"));
        assert!(!video_part.contains("a=candidate"));
        assert!(!video_part.contains("a=ssrc:2 cname:x"));
    }

    #[test]
    fn offer_labels_video_sections_for_teams() {
        let webrtc = "v=0\r\ns=-\r\nt=0 0\r\n\
             m=audio 9 UDP/TLS/RTP/SAVPF 111\r\nc=IN IP4 0.0.0.0\r\na=mid:0\r\n\
             a=candidate:1 1 UDP 1 192.168.1.5 40000 typ host\r\n\
             m=video 9 UDP/TLS/RTP/SAVPF 108\r\nc=IN IP4 0.0.0.0\r\na=mid:1\r\na=ssrc:77 cname:x\r\n\
             m=video 9 UDP/TLS/RTP/SAVPF 108\r\nc=IN IP4 0.0.0.0\r\na=mid:2\r\na=ssrc:88 cname:x\r\n";
        let teams = to_teams_offer(webrtc);
        assert!(teams.contains("a=x-ssrc-range:77-77"));
        assert!(teams.contains("a=x-ssrc-range:88-88"));
        assert_eq!(teams.matches("a=label:main-video").count(), 1);
        assert_eq!(teams.matches("a=label:applicationsharing-video").count(), 1);
        assert!(teams.contains("a=x-signaling-fb:* x-message app send:src recv:src,vc"));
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


    /// A caller's offer as Teams relays it (trimmed from the 2026-09-17
    /// capture): the dialect's profile, `x-` attributes, `tcp-act`
    /// candidates, backslashed extension URIs and an `x-data` section.
    const CALLER_OFFER: &str = "v=0\r\no=- 6973714250154289410 2 IN IP4 127.0.0.1\r\ns=-\r\nb=CT:4000\r\nt=0 0\r\na=extmap-allow-mixed\r\na=msid-semantic: WMS *\r\na=group:BUNDLE 0 1 3\r\n\
m=audio 58642 RTP/SAVP 111 9 0 8 13 110 126\r\nc=IN IP4 52.115.62.117\r\na=x-signaling-fb:* x-message app recv:dsh\r\na=x-ssrc-range:2486741748-2486741748\r\na=rtpmap:111 opus/48000/2\r\na=rtpmap:9 G722/8000\r\na=rtpmap:0 PCMU/8000\r\na=rtpmap:8 PCMA/8000\r\na=rtpmap:13 CN/8000\r\na=rtpmap:110 telephone-event/48000\r\na=rtpmap:126 telephone-event/8000\r\na=fmtp:111 minptime=10;useinbandfec=1\r\na=rtcp:58642\r\na=rtcp-fb:111 rrtr\r\na=rtcp-fb:111 transport-cc\r\na=extmap:1 urn:ietf:params:rtp-hdrext:ssrc-audio-level\r\na=extmap:2 http:\\\\www.webrtc.org\\experiments\\rtp-hdrext\\abs-send-time\r\na=extmap:4 urn:ietf:params:rtp-hdrext:sdes:mid\r\na=setup:actpass\r\na=mid:0\r\na=msid:00000000-0000-4000-8000-000000000070 00000000-0000-4000-8000-000000000071\r\na=sendrecv\r\na=ice-ufrag:fx02\r\na=ice-pwd:fixtureIcePassword000004\r\na=fingerprint:sha-256 AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:04\r\na=candidate:1247993177 1 tcp-act 1518285567 fd72:6cda:224a:6a60:516e:41b9:8a5b:604e 9 typ host\r\na=candidate:1898879929 1 udp 1685987071 203.0.113.72 38307 typ srflx raddr 192.0.2.10 rport 38307\r\na=candidate:3610850517 1 udp 58597887 52.115.62.117 58642 typ relay raddr 203.0.113.72 rport 38307\r\na=candidate:3731126919 1 udp 2122194687 192.0.2.10 38307 typ host\r\na=ice-options:trickle\r\na=ssrc:2486741748 cname:caller00\r\na=ssrc:2486741748 msid:00000000-0000-4000-8000-000000000070 00000000-0000-4000-8000-000000000071\r\na=rtcp-mux\r\na=label:main-audio\r\n\
m=video 58642 RTP/SAVP 108 109\r\nc=IN IP4 52.115.62.117\r\na=x-signaling-fb:* x-message app send:src recv:src,vc\r\na=rtpmap:108 H264/90000\r\na=rtpmap:109 rtx/90000\r\na=fmtp:108 level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=42e01f\r\na=fmtp:109 apt=108\r\na=rtcp:58642\r\na=rtcp-fb:108 rrtr\r\na=rtcp-fb:* goog-remb\r\na=rtcp-fb:* transport-cc\r\na=rtcp-fb:* ccm fir\r\na=rtcp-fb:* nack\r\na=rtcp-fb:* nack pli\r\na=extmap:2 http:\\\\www.webrtc.org\\experiments\\rtp-hdrext\\abs-send-time\r\na=extmap:4 urn:ietf:params:rtp-hdrext:sdes:mid\r\na=setup:actpass\r\na=mid:1\r\na=recvonly\r\na=ice-ufrag:fx02\r\na=ice-pwd:fixtureIcePassword000004\r\na=fingerprint:sha-256 AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:04\r\na=ice-options:trickle\r\na=rtcp-mux\r\na=rtcp-rsize\r\na=label:main-video\r\n\
m=x-data 58642 RTP/SAVP 127 126\r\nc=IN IP4 52.115.62.117\r\na=x-data-protocol:sctp\r\na=x-ssrc-range:2232096070-2232096070\r\na=rtpmap:127 x-data/90000\r\na=rtpmap:126 rtx/90000\r\na=fmtp:126 apt=127\r\na=setup:actpass\r\na=mid:3\r\na=sendrecv\r\na=ice-ufrag:fx02\r\na=ice-pwd:fixtureIcePassword000004\r\na=fingerprint:sha-256 AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:04\r\na=ice-options:trickle\r\na=rtcp-mux\r\na=label:data\r\na=sctp-port:5000\r\na=max-message-size:262144\r\n";

    #[test]
    fn a_server_reflexive_candidate_is_the_default_address() {
        let offer = "v=0\r\ns=-\r\na=group:BUNDLE a\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\nc=IN IP4 0.0.0.0\r\na=candidate:1 1 udp 2 192.168.1.9 40000 typ host\r\na=candidate:2 1 udp 1 203.0.113.72 40000 typ srflx raddr 192.168.1.9 rport 40000\r\na=mid:a\r\na=ssrc:1000 cname:x\r\n";
        let shaped = to_teams_offer(offer);
        assert!(shaped.contains("m=audio 40000 RTP/SAVP 111"), "{shaped}");
        assert!(shaped.contains("c=IN IP4 203.0.113.72"), "{shaped}");
        assert!(shaped.contains("typ srflx raddr 192.168.1.9"), "the candidate itself is kept: {shaped}");
        // Without one, the host as before.
        let host_only = offer.replace("a=candidate:2 1 udp 1 203.0.113.72 40000 typ srflx raddr 192.168.1.9 rport 40000\r\n", "");
        assert!(to_teams_offer(&host_only).contains("c=IN IP4 192.168.1.9"));
    }

    #[test]
    fn a_desktop_callers_relay_candidates_reach_the_engine() {
        // The candidates of a desktop client's offer (2026-11-12, the
        // addresses changed): a set for each section, its relays marked
        // `MTURNID`, RTCP's (component 2) beside RTP's, TCP ones among them.
        let audio = "a=candidate:4 1 UDP 1258289663 198.51.100.84 3480 typ relay raddr 203.0.113.245 rport 50002 MTURNID 2594730216787075781\r\n\
a=candidate:4 2 UDP 1258289150 198.51.100.84 3481 typ relay raddr 203.0.113.245 rport 50003 MTURNID 5721140700279818113\r\n\
a=candidate:2 1 UDP 2130705919 172.29.2.95 50002 typ host\r\n\
a=candidate:3 1 UDP 1694497791 203.0.113.245 50002 typ srflx raddr 172.29.2.95 rport 50002\r\n\
a=candidate:7 1 TCP-PASS 1248195070 198.51.100.5 52386 typ relay raddr 203.0.113.245 rport 50019\r\n";
        let video = "a=candidate:4 1 UDP 1258289663 198.51.100.152 3480 typ relay raddr 203.0.113.245 rport 50030 MTURNID 14667891558871361780\r\n\
a=candidate:2 1 UDP 2130705919 172.29.2.95 50030 typ host\r\n";
        let offer = CALLER_OFFER
            .replacen("a=candidate:1898879929 1 udp 1685987071 203.0.113.72 38307 typ srflx raddr 192.0.2.10 rport 38307\r\n", audio, 1)
            .replacen("a=mid:1\r\n", &format!("{video}a=mid:1\r\n"), 1);
        assert!(offer.contains(audio) && offer.contains(video), "the candidates were put in");
        let standard = from_teams_offer(&offer);
        assert!(!standard.contains("MTURNID"), "{standard}");
        assert!(!standard.contains("198.51.100.152") && !standard.contains(" 50030 "), "a bundled section's own candidates are left out: {standard}");
        // What str0m parsed as a candidate it writes back its own way
        // (`udp`); a line it could not parse it keeps as it came.
        let parsed = str0m::change::SdpOffer::from_sdp_string(&standard).expect("str0m parses the offer").to_sdp_string();
        assert!(parsed.contains(" 1 udp 1258289663 198.51.100.84 3480 typ relay raddr 203.0.113.245 rport 50002"), "the relay is a candidate: {parsed}");
        assert!(parsed.contains(" 1 udp 1694497791 203.0.113.245 50002 typ srflx"), "{parsed}");
        assert!(!parsed.contains("TCP-PASS"), "{parsed}");
    }

    #[test]
    fn a_relay_offer_on_the_plain_profile_is_converted() {
        let offer = CALLER_OFFER.replace("RTP/SAVP", "RTP/AVP");
        let standard = from_teams_offer(&offer);
        assert!(standard.contains("m=audio 58642 UDP/TLS/RTP/SAVPF 111"), "{standard}");
        assert!(!standard.contains("RTP/AVP "), "{standard}");
    }

    #[test]
    fn a_section_without_a_direction_gets_sendrecv() {
        // The captured offer with its audio direction taken out, as a
        // caller's offer came on 2026-09-29 ("Expected exactly one of
        // a=sendrecv … for mid").
        let offer = CALLER_OFFER.replacen("a=mid:0\r\na=msid:00000000-0000-4000-8000-000000000070 00000000-0000-4000-8000-000000000071\r\na=sendrecv\r\n", "a=mid:0\r\na=msid:00000000-0000-4000-8000-000000000070 00000000-0000-4000-8000-000000000071\r\n", 1);
        assert_ne!(offer, CALLER_OFFER, "the direction was taken out");
        let standard = from_teams_offer(&offer);
        let audio = standard.split("\r\nm=").nth(1).expect("audio section");
        assert_eq!(audio.matches("a=sendrecv").count(), 1, "{audio}");
        assert!(audio.contains("a=mid:0\r\na=sendrecv\r\n"), "after the mid: {audio}");
        str0m::change::SdpOffer::from_sdp_string(&standard).expect("str0m parses the offer");
        // One with directions keeps them as they are.
        let kept = from_teams_offer(CALLER_OFFER);
        assert_eq!(kept.matches("a=sendrecv").count(), 2);
        assert_eq!(kept.matches("a=recvonly").count(), 1);
    }

    /// The offer the conference server rang a group call with (2026-12-01,
    /// its addresses and keys replaced): thirteen sections, none naming a
    /// direction or a DTLS role.
    const SERVER_RING_OFFER: &str = include_str!("../../../../tests/fixtures/server-ring-offer.sdp");

    #[test]
    fn an_offer_that_names_no_role_is_answered_as_the_dtls_client() {
        assert!(!SERVER_RING_OFFER.contains("a=setup:"), "the offer names no role");
        let standard = from_teams_offer(SERVER_RING_OFFER);
        assert_eq!(standard.matches("a=setup:passive").count(), 13, "{standard}");
        let offer = str0m::change::SdpOffer::from_sdp_string(&standard).expect("str0m parses the server's offer");
        let mut cfg = str0m::Rtc::builder().clear_codecs().enable_opus(true);
        cfg.codec_config().add_h264(str0m::media::Pt::from(107u8), Some(str0m::media::Pt::from(99u8)), true, 0x42e01f);
        let mut rtc = cfg.build(std::time::Instant::now());
        let addr: std::net::SocketAddr = "192.168.1.9:40000".parse().unwrap();
        rtc.add_local_candidate(str0m::Candidate::host(addr, "udp").unwrap());
        let answer = rtc.sdp_api().accept_offer(offer).expect("str0m answers").to_sdp_string();
        let teams = to_teams_answer(&answer, SERVER_RING_OFFER);
        // Every section as the web client answers the server: the client.
        assert_eq!(teams.matches("a=setup:active").count(), 13, "{teams}");
        assert!(!teams.contains("a=setup:passive") && !teams.contains("a=setup:actpass"), "{teams}");
        assert!(teams.contains("a=group:BUNDLE 1 2 5 6 7 8 9 10 11 12 13 3 4"), "the server's mids, in its order: {teams}");
        // An offer that names its roles is given none.
        assert_eq!(from_teams_offer(CALLER_OFFER).matches("a=setup:").count(), CALLER_OFFER.matches("a=setup:").count());
    }

    /// The server's ring is answered in the web client's form (its
    /// acceptance of this ring, captured 2026-12-01, held against ours
    /// section by section on 2026-12-04; the capture is not kept here).
    #[test]
    fn the_conference_servers_ring_is_answered_as_the_web_client_answers_it() {
        let standard = from_teams_offer(SERVER_RING_OFFER);
        let offer = str0m::change::SdpOffer::from_sdp_string(&standard).expect("str0m parses the server's offer");
        let mut cfg = str0m::Rtc::builder().clear_codecs().enable_opus(true);
        cfg.codec_config().add_h264(str0m::media::Pt::from(107u8), Some(str0m::media::Pt::from(99u8)), true, 0x42e01f);
        let mut rtc = cfg.build(std::time::Instant::now());
        let addr: std::net::SocketAddr = "192.168.1.9:40000".parse().unwrap();
        rtc.add_local_candidate(str0m::Candidate::host(addr, "udp").unwrap());
        let answer = rtc.sdp_api().accept_offer(offer).expect("str0m answers").to_sdp_string();
        let teams = to_teams_answer(&answer, SERVER_RING_OFFER);
        let sections: Vec<&str> = teams.split("\nm=").collect();
        assert_eq!(sections.len(), 14, "{teams}");
        let section = |mid: usize| sections.iter().copied().find(|s| s.lines().any(|l| l.trim() == format!("a=mid:{mid}"))).unwrap_or_else(|| panic!("no section with mid {mid}: {teams}"));
        let has = |text: &str, line: &str| text.lines().any(|l| l.trim() == line);

        // The session: its origin, one group of streams, the server's mids.
        assert!(sections[0].contains("o=- ") && sections[0].contains(" IN IP4 127.0.0.1"), "{}", sections[0]);
        assert!(has(sections[0], "a=msid-semantic: WMS *") && has(sections[0], "a=group:BUNDLE 1 2 5 6 7 8 9 10 11 12 13 3 4"), "{}", sections[0]);

        // The audio: Opus under the offer's name for it, the offer's plain
        // codecs after it by the offer's numbers, and neither Satin nor
        // the redundant audio.
        let audio = section(1);
        assert!(audio.starts_with("audio 40000 RTP/SAVP 102 9 0 8 101 13"), "{audio}");
        for line in ["a=rtpmap:102 OPUS/48000/2", "a=rtpmap:9 G722/8000", "a=rtpmap:101 telephone-event/8000", "a=rtpmap:13 CN/8000", "a=rtcp-fb:102 transport-cc", "a=sendrecv", "a=label:main-audio"] {
            assert!(has(audio, line), "{line}: {audio}");
        }
        assert!(!audio.contains("opus/") && !audio.contains("SATIN") && !audio.contains("RED/"), "{audio}");
        assert!(has(audio, "a=extmap:1 http:\\\\www.webrtc.org\\experiments\\rtp-hdrext\\abs-send-time"), "spelt as the offer spells it: {audio}");
        assert!(!teams.contains(" msid:"), "no a=ssrc line names a stream: {teams}");

        // Six cameras that send and receive.
        for mid in [2, 5, 6, 7, 8, 9] {
            let camera = section(mid);
            assert!(camera.starts_with("video 40000 RTP/SAVP 107 99"), "{camera}");
            for line in ["a=sendrecv", "a=rtcp-fb:* goog-remb", "a=rtcp-fb:* transport-cc", "a=rtcp-fb:* nack pli", "a=rtcp-rsize", "a=rtcp-mux", "a=label:main-video"] {
                assert!(has(camera, line), "mid {mid}, {line}: {camera}");
            }
            assert!(camera.contains("a=fmtp:107 ") && camera.contains(";max-fs=8160;max-mbps=244800;max-fps=3000"), "{camera}");
            assert!(camera.contains("a=x-ssrc-range:") && camera.contains("a=msid:") && !camera.contains("a=rtcp-fb:107"), "{camera}");
            assert!(has(camera, &format!("a=extmap:11 {LAYERS_ALLOCATION}")), "{camera}");
            assert!(has(camera, "a=extmap:5 http:\\\\www.ietf.org\\id\\draft-holmer-rmcat-transport-wide-cc-extensions-01"), "{camera}");
        }
        // Three that only receive, and the one that is a stream of many.
        for mid in [10, 11, 12, 13] {
            let camera = section(mid);
            assert!(has(camera, "a=recvonly") && !has(camera, "a=sendrecv") && !camera.contains("a=msid:"), "mid {mid}: {camera}");
            assert_eq!(camera.lines().filter(|l| l.starts_with("a=ssrc")).count(), 1, "mid {mid}: {camera}");
            assert!(camera.lines().any(|l| l.starts_with("a=ssrc:1 cname:")), "mid {mid}: {camera}");
            assert_eq!(has(camera, "a=x-ssrc-range:1-1"), mid != 13, "mid {mid}: {camera}");
            assert_eq!(has(camera, "a=x-multi-stream:1 1 1 1"), mid == 13, "mid {mid}: {camera}");
        }
        // The share sends and receives; the data section says no size.
        assert!(has(section(3), "a=sendrecv") && has(section(3), "a=label:applicationsharing-video") && has(section(3), "a=rtcp-rsize"), "{}", section(3));
        assert!(section(4).starts_with("x-data 40000 RTP/SAVP 127 126") && !section(4).contains("a=max-message-size") && has(section(4), "a=sctp-port:5000"), "{}", section(4));
        assert_eq!(teams.matches("a=setup:active").count(), 13, "{teams}");
    }

    /// The web client's offer once its camera is on, as it reaches the
    /// engine: the share's section rejected, with no mid, direction or
    /// role (its one to one call of 2026-12-09, cut down).
    const CAMERA_REOFFER: &str = "v=0\r\no=- 1 3 IN IP4 127.0.0.1\r\ns=-\r\nt=0 0\r\na=group:BUNDLE 0 1 3\r\n\
        m=audio 50000 RTP/SAVP 111\r\nc=IN IP4 10.0.0.1\r\na=rtpmap:111 opus/48000/2\r\na=setup:actpass\r\na=mid:0\r\na=sendrecv\r\na=ice-ufrag:u\r\na=ice-pwd:pppppppppppppppppppppp\r\na=fingerprint:sha-256 AA\r\na=label:main-audio\r\n\
        m=video 50000 RTP/SAVP 108 109\r\nc=IN IP4 10.0.0.1\r\na=rtpmap:108 H264/90000\r\na=rtpmap:109 rtx/90000\r\na=fmtp:109 apt=108\r\na=setup:actpass\r\na=mid:1\r\na=msid:s t\r\na=sendrecv\r\na=ice-ufrag:u\r\na=ice-pwd:pppppppppppppppppppppp\r\na=fingerprint:sha-256 AA\r\na=ssrc:7 cname:c\r\na=label:main-video\r\n\
        m=video 0 RTP/SAVP 34\r\nc=IN IP4 0.0.0.0\r\na=label:applicationsharing-video\r\n\
        m=x-data 50000 RTP/SAVP 127 126\r\nc=IN IP4 10.0.0.1\r\na=setup:actpass\r\na=mid:3\r\na=sendrecv\r\na=label:data\r\n";

    #[test]
    fn a_rejected_section_with_no_mid_leaves_the_section_before_it_alone() {
        let standard = from_teams_offer(CAMERA_REOFFER);
        let sections: Vec<&str> = standard.split("\r\nm=").collect();
        // One role and one direction a section, the camera's among them:
        // the rejected section's had been written after the camera's mid.
        for section in &sections[1..] {
            assert_eq!(section.matches("a=setup:").count(), 1, "{section}");
            assert_eq!(section.lines().filter(|l| matches!(*l, "a=sendrecv" | "a=recvonly" | "a=sendonly" | "a=inactive")).count(), 1, "{section}");
        }
        assert!(sections[3].starts_with("video 0 ") && !sections[3].contains("a=mid:"), "{}", sections[3]);
    }

    #[test]
    fn a_section_the_peer_rejects_stays_the_engines_and_is_rejected_in_the_answer() {
        let standard = from_teams_offer(CAMERA_REOFFER);
        let mids: Vec<String> = ["0", "1", "2", "3"].iter().map(|m| m.to_string()).collect();
        let (revived, rejected) = revive_rejected(&standard, &mids);
        assert_eq!(rejected, vec![2]);
        let sections: Vec<&str> = revived.split("\r\nm=").collect();
        assert!(sections[0].contains("a=group:BUNDLE 0 1 3 2"), "{}", sections[0]);
        // The share's, as the camera's is written, inactive under the
        // engine's mid for it, with no stream of the camera's.
        let share = sections[3];
        assert!(share.starts_with("video 50000 ") && share.contains("a=rtpmap:108 H264/90000") && share.contains("a=fingerprint:sha-256 AA"), "{share}");
        assert!(share.contains("a=mid:2") && share.contains("a=inactive") && !share.contains("a=ssrc") && !share.contains("a=msid") && !share.contains("a=sendrecv"), "{share}");
        assert!(sections[2].contains("a=mid:1") && sections[2].contains("a=sendrecv"), "the camera's is as it was: {}", sections[2]);
        // The engine takes it, and the media it had there is not stopped.
        str0m::change::SdpOffer::from_sdp_string(&revived).expect("the engine parses the offer");
        // An offer that rejects nothing is given as it is.
        assert_eq!(revive_rejected(&from_teams_offer(CALLER_OFFER), &mids).1, Vec::<usize>::new());

        // Our answer rejects what the offer rejected, as the offer has it.
        let answer = "v=0\r\na=group:BUNDLE 0 1 2 3\r\nm=audio 4 RTP/SAVP 111\r\na=mid:0\r\nm=video 4 RTP/SAVP 108\r\na=mid:1\r\nm=video 4 RTP/SAVP 108\r\na=mid:2\r\na=inactive\r\nm=x-data 4 RTP/SAVP 127\r\na=mid:3\r\n";
        let on_the_wire = reject_sections(answer, CAMERA_REOFFER, &rejected);
        assert!(on_the_wire.contains("a=group:BUNDLE 0 1 3\r\n"), "{on_the_wire}");
        assert!(on_the_wire.contains("m=video 0 RTP/SAVP 34\r\nc=IN IP4 0.0.0.0\r\na=label:applicationsharing-video\r\nm=x-data 4 "), "{on_the_wire}");
        assert!(!on_the_wire.contains("a=mid:2"), "{on_the_wire}");
        assert_eq!(reject_sections(answer, CAMERA_REOFFER, &[]), answer);
        assert_eq!(section_mids(answer), mids);
    }

    #[test]
    fn a_port_that_starts_with_opus_number_is_not_its_payload() {
        let answer = "v=0\r\nm=audio 9 UDP/TLS/RTP/SAVPF 102\r\na=candidate:1 1 udp 1694498815 203.0.113.9 11134 typ srflx raddr 0.0.0.0 rport 0\r\n";
        let teams = to_teams_answer(answer, CALLER_OFFER);
        assert!(teams.contains("m=audio 11134 "), "{teams}");
        assert!(!teams.contains(" 13 126 0 8"), "{teams}");
    }

    #[test]
    fn a_description_changes_names_between_the_engine_and_the_wire() {
        let ours = "v=0\r\na=group:BUNDLE Mav q7x Zz1 d0c\r\nm=audio 4 RTP/SAVP 111\r\na=mid:Mav\r\na=extmap:4 urn:ietf:params:rtp-hdrext:sdes:mid\r\na=extmap:10 urn:ietf:params:rtp-hdrext:sdes:rtp-stream-id\r\nm=video 4 RTP/SAVP 108\r\na=mid:q7x\r\na=sendrecv\r\nm=video 4 RTP/SAVP 108\r\na=mid:Zz1\r\na=sendrecv\r\nm=x-data 4 RTP/SAVP 127\r\na=mid:d0c\r\n";
        let wire: Vec<String> = ["0", "1", "2", "3"].iter().map(|m| m.to_string()).collect();
        let sent = with_section_mids(ours, &wire);
        assert!(sent.contains("a=group:BUNDLE 0 1 2 3\r\n") && sent.contains("a=mid:0\r\n") && sent.contains("a=mid:3\r\n") && !sent.contains("Mav"), "{sent}");
        assert_eq!(with_section_mids(&sent, &section_mids(ours)), ours, "and back");
        // A section with no mid (one the peer rejects) is left, and the
        // sections after it keep their places.
        let theirs = "v=0\r\na=group:BUNDLE 0 1 3\r\nm=audio 4 RTP/SAVP 111\r\na=mid:0\r\nm=video 4 RTP/SAVP 108\r\na=mid:1\r\nm=video 0 RTP/SAVP 34\r\nm=x-data 4 RTP/SAVP 127\r\na=mid:3\r\n";
        let read = with_section_mids(theirs, &section_mids(ours));
        assert!(read.contains("a=group:BUNDLE Mav q7x d0c\r\n") && read.contains("m=video 0 RTP/SAVP 34\r\nm=x-data 4 RTP/SAVP 127\r\na=mid:d0c"), "{read}");
        assert_eq!(ssrc_ranges("v=0\r\nm=audio 4 RTP/AVP 102\r\na=x-ssrc-range:23001-23001\r\nm=video 4 RTP/AVP 107\r\nm=video 4 RTP/AVP 107\r\na=x-ssrc-range:43902-44001\r\n"), vec![(23001, 23001), (u32::MAX, 0), (43902, 44001)]);
        // The extension that names a packet's section goes, and no other.
        let quiet = without_mid_extension(ours);
        assert!(!quiet.contains("sdes:mid") && quiet.contains("a=extmap:10 urn:ietf:params:rtp-hdrext:sdes:rtp-stream-id"), "{quiet}");
        // The other person's answer to each video section, in the answer
        // the engine is given; the audio's is left.
        let answered = "v=0\r\nm=audio 9 RTP/SAVP 111\r\na=recvonly\r\nm=video 9 RTP/SAVP 108\r\na=inactive\r\nm=video 0 RTP/SAVP 34\r\nm=x-data 9 RTP/SAVP 127\r\n";
        let known = with_answered_directions(ours, answered);
        let sections: Vec<&str> = known.split("\r\nm=").collect();
        assert!(sections[2].contains("a=inactive") && !sections[2].contains("a=sendrecv"), "{}", sections[2]);
        assert!(sections[3].contains("a=sendrecv"), "a section they rejected keeps ours: {}", sections[3]);
        assert!(!sections[1].contains("a=recvonly"), "{}", sections[1]);
    }

    #[test]
    fn a_callers_offer_parses_and_is_answered_in_the_dialect() {
        let standard = from_teams_offer(CALLER_OFFER);
        assert!(standard.contains("m=audio 58642 UDP/TLS/RTP/SAVPF 111"), "{standard}");
        assert!(standard.contains("m=application 58642 UDP/DTLS/SCTP webrtc-datachannel"));
        assert!(standard.contains("a=extmap:2 http://www.webrtc.org/experiments/rtp-hdrext/abs-send-time"));
        assert!(!standard.contains("tcp-act") && !standard.contains("a=x-") && !standard.contains(" rrtr"));
        let offer = str0m::change::SdpOffer::from_sdp_string(&standard).expect("str0m parses the caller's offer");
        // The plane's codecs: Opus and the one H.264 entry it encodes.
        let mut cfg = str0m::Rtc::builder().clear_codecs().enable_opus(true);
        cfg.codec_config().add_h264(str0m::media::Pt::from(107u8), Some(str0m::media::Pt::from(99u8)), true, 0x42e01f);
        let mut rtc = cfg.build(std::time::Instant::now());
        let addr: std::net::SocketAddr = "192.168.1.9:40000".parse().unwrap();
        rtc.add_local_candidate(str0m::Candidate::host(addr, "udp").unwrap());
        let answer = rtc.sdp_api().accept_offer(offer).expect("str0m answers").to_sdp_string();
        let teams = to_teams_answer(&answer, CALLER_OFFER);
        eprintln!("--- str0m answer ---\n{answer}\n--- teams answer ---\n{teams}");
        assert!(teams.contains("m=audio 40000 RTP/SAVP 111"), "{teams}");
        // The answer takes the DTLS client role, as the web client's does.
        assert!(teams.contains("a=setup:active"), "{teams}");
        assert!(teams.contains("a=mid:0") && teams.contains("a=mid:3"), "the caller's mids are kept");
        assert!(!teams.contains("a=mid:2"), "no renumbering");
        assert!(teams.contains("a=label:main-audio") && teams.contains("a=x-ssrc-range:"));
        // The video section: answered on the caller's payload type when the
        // codec matches, else rejected at port 0 with the caller's label.
        assert!(teams.contains("m=video 40000 RTP/SAVP 108") || teams.contains("m=video 0 RTP/SAVP"), "{teams}");
        assert!(teams.contains("a=label:main-video"));
        assert!(teams.contains("m=x-data 40000 RTP/SAVP 127 126"));
    }
}
