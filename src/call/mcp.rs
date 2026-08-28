//! Teams' media control plane (MCP): JSON messages exchanged with the SFU over
//! the `main-channel` WebRTC data channel, in the web client's data-channel
//! framing. This is how the web client subscribes to participants' video
//! ("source requests"); the SFU accepted but ignored the HTTP
//! `applyChannelParameters` fallback for that.
//!
//! Framing (per fragment): an 11-byte header, `n` 4-byte recipient ids, then
//! the payload.
//!
//! | byte  | meaning                                                      |
//! |-------|--------------------------------------------------------------|
//! | 0     | `0x10 \| (header_len >> 8)`: version 1 + header length high  |
//! | 1     | header length low byte                                       |
//! | 2     | `0x80 \| data_id`; bit 7 marks the first fragment            |
//! | 3..5  | sequence number, u16 BE                                      |
//! | 5     | fragments remaining after this one                           |
//! | 6..10 | source id, u32 BE (`0xFFFFFFFE` = the client)                |
//! | 10    | recipient count, then u32 BE ids (`0xFFFFFFFC` = the SFU)    |
//!
//! MCP payloads use data id 18: one version byte (`1`) then a JSON array of
//! messages. Handshake: we send `{"type":"syn","client_capabilities":[..]}`,
//! the SFU answers `{"type":"ack","send_capabilities":[..],
//! "receive_capabilities":[..]}`; `"sr"` in `receive_capabilities` means it
//! takes source requests here.

/// Data id of media-control-plane messages.
pub const MCP_DATA_ID: u8 = 18;
const SOURCE_CLIENT: u32 = 0xFFFF_FFFE;
const RECIPIENT_SFU: u32 = 0xFFFF_FFFC;
const HEADER: usize = 11;

/// Frames outgoing messages (keeps the sequence counter).
#[derive(Default)]
pub struct Packetizer {
    seq: u16,
}

impl Packetizer {
    /// Frame one payload as a single fragment addressed to the SFU.
    pub fn frame(&mut self, data_id: u8, payload: &[u8]) -> Vec<u8> {
        let hdr = HEADER + 4;
        let mut out = Vec::with_capacity(hdr + payload.len());
        out.push(0x10 | ((hdr >> 8) as u8));
        out.push((hdr & 0xff) as u8);
        out.push(0x80 | (data_id & 63));
        out.extend_from_slice(&self.seq.to_be_bytes());
        out.push(0);
        out.extend_from_slice(&SOURCE_CLIENT.to_be_bytes());
        out.push(1);
        out.extend_from_slice(&RECIPIENT_SFU.to_be_bytes());
        out.extend_from_slice(payload);
        self.seq = self.seq.wrapping_add(1);
        out
    }

    /// Frame a batch of MCP messages.
    pub fn frame_mcp(&mut self, msgs: &[serde_json::Value]) -> Vec<u8> {
        let mut payload = vec![1u8];
        payload.extend_from_slice(serde_json::Value::Array(msgs.to_vec()).to_string().as_bytes());
        self.frame(MCP_DATA_ID, &payload)
    }
}

/// Reassembles incoming fragments into `(data id, payload)`.
#[derive(Default)]
pub struct Depacketizer {
    pending: Vec<u8>,
    data_id: u8,
    remaining: u8,
    active: bool,
}

impl Depacketizer {
    /// Feed one fragment; returns a complete message when it has one.
    pub fn push(&mut self, buf: &[u8]) -> Option<(u8, Vec<u8>)> {
        if buf.len() < HEADER {
            return None;
        }
        let hdr = (((buf[0] & 0x0f) as usize) << 8) | buf[1] as usize;
        if hdr < HEADER || hdr > buf.len() {
            return None;
        }
        let data_id = buf[2] & 63;
        let first = buf[2] & 0x80 != 0;
        if first {
            self.pending.clear();
            self.data_id = data_id;
            self.remaining = buf[5];
            self.active = true;
        } else {
            if !self.active || data_id != self.data_id {
                return None;
            }
            self.remaining = self.remaining.saturating_sub(1);
        }
        self.pending.extend_from_slice(&buf[hdr..]);
        if self.remaining == 0 {
            self.active = false;
            return Some((data_id, std::mem::take(&mut self.pending)));
        }
        None
    }
}

/// Decode an MCP payload (data id 18) into its messages.
pub fn parse_mcp(payload: &[u8]) -> Option<Vec<serde_json::Value>> {
    let Some((&1, json)) = payload.split_first() else {
        return None;
    };
    serde_json::from_slice::<serde_json::Value>(json).ok()?.as_array().cloned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn frame_matches_the_web_clients_layout() {
        let mut p = Packetizer::default();
        let f = p.frame_mcp(&[json!({"type": "syn", "client_capabilities": ["sr"]})]);
        assert_eq!(&f[..3], &[0x10, 15, 0x80 | 18]);
        assert_eq!(&f[3..6], &[0, 0, 0]);
        assert_eq!(&f[6..10], &0xFFFF_FFFEu32.to_be_bytes());
        assert_eq!(f[10], 1);
        assert_eq!(&f[11..15], &0xFFFF_FFFCu32.to_be_bytes());
        assert_eq!(f[15], 1);
        let body: serde_json::Value = serde_json::from_slice(&f[16..]).expect("json");
        assert_eq!(body, json!([{"type": "syn", "client_capabilities": ["sr"]}]));
        assert_eq!(p.frame(MCP_DATA_ID, b"")[3..5], [0, 1]);
    }

    #[test]
    fn depacketizer_round_trips_and_reassembles() {
        let mut p = Packetizer::default();
        let mut d = Depacketizer::default();
        let msgs = vec![json!({"type": "ack", "receive_capabilities": ["sr"]})];
        let f = p.frame_mcp(&msgs);
        let (id, payload) = d.push(&f).expect("complete");
        assert_eq!(id, MCP_DATA_ID);
        assert_eq!(parse_mcp(&payload), Some(msgs));

        // Two fragments: first flagged with 1 remaining, second unflagged.
        let mut a = p.frame(7, b"hel");
        a[5] = 1;
        let mut b = p.frame(7, b"lo");
        b[2] &= !0x80;
        assert!(d.push(&a).is_none());
        assert_eq!(d.push(&b), Some((7, b"hello".to_vec())));
    }
}
