//! What the SFU asks of the camera's encoding, relayed from its viewers.

/// What the SFU's viewers can take of our camera, as its
/// `controlVideoStreaming` relays it: the frame size in macroblocks, the
/// rate in hundredths of a frame a second, the bitrate in kbit/s. The SFU
/// forwards nothing larger, so the encoder follows these.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoCaps {
    pub max_fs: u32,
    pub max_fps: u32,
    pub max_br_kbps: u32,
}

impl VideoCaps {
    /// `KeyFrame=1;max-br=208;max-fps=1500.000000;max-fs=240;...`; what isn't
    /// named is left uncapped.
    pub fn parse(fmt: &str) -> Self {
        let mut caps = Self { max_fs: u32::MAX, max_fps: u32::MAX, max_br_kbps: u32::MAX };
        for kv in fmt.split(';') {
            let Some((k, v)) = kv.split_once('=') else { continue };
            let v: Option<u32> = v.trim().parse::<f64>().ok().map(|f| f.max(0.) as u32);
            match (k.trim(), v) {
                ("max-fs", Some(v)) => caps.max_fs = v,
                ("max-fps", Some(v)) => caps.max_fps = v,
                ("max-br", Some(v)) => caps.max_br_kbps = v,
                _ => {}
            }
        }
        caps
    }

    /// The largest height of the usual ladder whose frame, at the source's
    /// own aspect, fits `max_fs` (and the source), with the bitrate that
    /// suits it (what the web client spends at each size when the SFU
    /// allows it), capped by `max_br`. A 4:3 camera stays 4:3.
    pub fn target(&self, src_w: usize, src_h: usize) -> (usize, usize, u32) {
        const LADDER: [(usize, u32); 7] = [(720, 2_500), (540, 1_500), (480, 1_000), (360, 700), (270, 400), (180, 250), (90, 100)];
        let aspect = if src_w > 0 && src_h > 0 { src_w as f64 / src_h as f64 } else { 16. / 9. };
        let width = |h: usize| (((h as f64 * aspect / 2.).round() as usize) * 2).max(2);
        let fits = |w: usize, h: usize| (w.div_ceil(16) * h.div_ceil(16)) as u32 <= self.max_fs;
        let (h, br) = LADDER.iter().copied().find(|&(h, _)| fits(width(h), h) && h <= src_h.max(90)).unwrap_or(LADDER[6]);
        (width(h), h, br.min(self.max_br_kbps.max(50)))
    }

    /// Frames a second, at most.
    pub fn fps(&self) -> f32 {
        (self.max_fps as f32 / 100.).clamp(1., 60.)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sfus_fmt_params_pick_a_size_from_the_ladder() {
        let caps = VideoCaps::parse("KeyFrame=1;max-br=208;max-fps=1500.000000;max-fs=240;max-mbps=3600;sequence-number=0;ssrc=2744723179;profile-level-id=42C02A;packetization-mode=1");
        assert_eq!(caps, VideoCaps { max_fs: 240, max_fps: 1500, max_br_kbps: 208 });
        assert_eq!(caps.target(1280, 720), (320, 180, 208), "the SFU's cap holds when it's the lower");
        assert_eq!(caps.fps(), 15.);
        let caps = VideoCaps::parse("max-fs=920;max-fps=3000;max-br=2000");
        assert_eq!(caps.target(1280, 720), (640, 360, 700));
        let caps = VideoCaps::parse("max-fs=3600;max-fps=3000;max-br=1000");
        assert_eq!(caps.target(1280, 720), (1280, 720, 1000));
        assert_eq!(caps.target(640, 360), (640, 360, 700), "never above the source");
        assert_eq!(VideoCaps::parse("nothing").target(1280, 720), (1280, 720, 2500));
        // A 4:3 camera keeps its aspect: the tallest rung that fits, at its own width.
        assert_eq!(VideoCaps::parse("max-fs=3600").target(640, 480), (640, 480, 1000));
        assert_eq!(VideoCaps::parse("max-fs=240").target(640, 480), (240, 180, 250));
    }
}
