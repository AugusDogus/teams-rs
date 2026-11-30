//! AV1 as a meeting sends it. The web client offers to receive AV1 beside
//! H264 and so do we (a meeting's offer is the web client's, see
//! `sdp::to_meeting_offer`); the server takes it for the share, so a
//! screen someone shares may come as AV1. Decoded by dav1d, as Chrome
//! decodes it.

use anyhow::{bail, Context, Result};
use dav1d::pixel::{MatrixCoefficients, YUVRange};
use dav1d::{PixelLayout, PlanarImageComponent};

/// One stream's decoder: a picture out for each temporal unit in, with no
/// frames held back (a call wants the newest picture, not a smooth one).
pub struct Decoder {
    inner: dav1d::Decoder,
}

impl Decoder {
    pub fn new() -> Result<Self> {
        let mut settings = dav1d::Settings::new();
        settings.set_max_frame_delay(1);
        settings.set_n_threads(2);
        let inner = dav1d::Decoder::with_settings(&settings).map_err(|e| anyhow::anyhow!("dav1d: {e}"))?;
        Ok(Self { inner })
    }

    /// Decode one temporal unit (its OBUs, each with its size, as the
    /// RTP stack hands them over) into `bgra`. `Ok(None)` when the unit
    /// shows nothing yet.
    pub fn decode(&mut self, unit: &[u8], bgra: &mut Vec<u8>) -> Result<Option<(usize, usize)>> {
        let mut shown = None;
        match self.inner.send_data(unit.to_vec(), None, None, None) {
            Ok(()) => {}
            // The decoder wants its pictures taken first.
            Err(dav1d::Error::Again) => {
                shown = self.take(bgra)?.or(shown);
                loop {
                    match self.inner.send_pending_data() {
                        Ok(()) => break,
                        Err(dav1d::Error::Again) => shown = self.take(bgra)?.or(shown),
                        Err(e) => bail!("dav1d: {e}"),
                    }
                }
            }
            Err(e) => bail!("dav1d: {e}"),
        }
        Ok(self.take(bgra)?.or(shown))
    }

    /// Every picture ready, the last of them left in `bgra`.
    fn take(&mut self, bgra: &mut Vec<u8>) -> Result<Option<(usize, usize)>> {
        let mut shown = None;
        loop {
            match self.inner.get_picture() {
                Ok(picture) => shown = Some(to_bgra(&picture, bgra)?),
                Err(dav1d::Error::Again) => return Ok(shown),
                Err(e) => bail!("dav1d: {e}"),
            }
        }
    }
}

/// A decoded picture as BGRA (the `yuv` crate's conversion). Eight bits a
/// sample, which is all the profiles offered carry in a call.
fn to_bgra(picture: &dav1d::Picture, out: &mut Vec<u8>) -> Result<(usize, usize)> {
    if picture.bit_depth() != 8 {
        bail!("a {}-bit AV1 picture: only 8-bit ones are drawn", picture.bit_depth());
    }
    let (width, height) = (picture.width(), picture.height());
    let (w, h) = (width as usize, height as usize);
    let range = match picture.color_range() {
        YUVRange::Full => yuv::YuvRange::Full,
        YUVRange::Limited => yuv::YuvRange::Limited,
    };
    // The matrix the stream names; unnamed, BT.709 from 720p up as
    // players take it.
    let matrix = match picture.matrix_coefficients() {
        MatrixCoefficients::BT470BG | MatrixCoefficients::ST170M => yuv::YuvStandardMatrix::Bt601,
        MatrixCoefficients::BT709 => yuv::YuvStandardMatrix::Bt709,
        _ if h < 720 => yuv::YuvStandardMatrix::Bt601,
        _ => yuv::YuvStandardMatrix::Bt709,
    };
    out.resize(w * h * 4, 255);
    let stride = width * 4;
    let y_plane = picture.plane(PlanarImageComponent::Y);
    let y_stride = picture.stride(PlanarImageComponent::Y);
    let layout = picture.pixel_layout();
    if layout == PixelLayout::I400 {
        let grey = yuv::YuvGrayImage { y_plane: &y_plane, y_stride, width, height };
        yuv::yuv400_to_bgra(&grey, out, stride, range, matrix).map_err(|e| anyhow::anyhow!("{e}"))?;
        return Ok((w, h));
    }
    let (u_plane, v_plane) = (picture.plane(PlanarImageComponent::U), picture.plane(PlanarImageComponent::V));
    let chroma = picture.stride(PlanarImageComponent::U);
    let planes = yuv::YuvPlanarImage {
        y_plane: &y_plane,
        y_stride,
        u_plane: &u_plane,
        u_stride: chroma,
        v_plane: &v_plane,
        v_stride: chroma,
        width,
        height,
    };
    match layout {
        PixelLayout::I444 => yuv::yuv444_to_bgra(&planes, out, stride, range, matrix),
        PixelLayout::I422 => yuv::yuv422_to_bgra(&planes, out, stride, range, matrix),
        _ => yuv::yuv420_to_bgra(&planes, out, stride, range, matrix),
    }
    .map_err(|e| anyhow::anyhow!("{e}"))
    .context("an AV1 picture to BGRA")?;
    Ok((w, h))
}

/// A share that came as AV1, as H264 for the recording, whose file and
/// player are H264's: each decoded picture encoded again as the screen we
/// share ourselves is.
pub struct ForRecording {
    encoder: openh264::encoder::Encoder,
    size: (usize, usize),
}

impl ForRecording {
    pub fn new() -> Result<Self> {
        Ok(Self { encoder: Self::encoder()?, size: (0, 0) })
    }

    fn encoder() -> Result<openh264::encoder::Encoder> {
        use openh264::encoder::{BitRate, Encoder, EncoderConfig, Profile, RateControlMode, UsageType};
        let cfg = EncoderConfig::new()
            .usage_type(UsageType::ScreenContentRealTime)
            .rate_control_mode(RateControlMode::Bitrate)
            .bitrate(BitRate::from_bps(2_500_000))
            .profile(Profile::Baseline);
        Encoder::with_api_config(openh264::OpenH264API::from_source(), cfg).context("h264 encoder")
    }

    /// The picture (`w` by `h`, BGRA) as an H264 access unit and the size
    /// it has there (the encoder takes even sizes only, so an odd edge
    /// loses its last line).
    pub fn encode(&mut self, bgra: &[u8], w: usize, h: usize) -> Result<(usize, usize, Vec<u8>)> {
        use openh264::formats::{BgraSliceU8, YUVBuffer};
        let (ew, eh) = (w & !1, h & !1);
        if ew == 0 || eh == 0 {
            bail!("a {w} by {h} picture is too small to record");
        }
        // A new size starts a new stream, from a keyframe.
        if self.size != (ew, eh) {
            if self.size != (0, 0) {
                self.encoder = Self::encoder()?;
            }
            self.size = (ew, eh);
        }
        let yuv = if (ew, eh) == (w, h) {
            YUVBuffer::from_rgb_source(BgraSliceU8::new(bgra, (w, h)))
        } else {
            let mut even = Vec::with_capacity(ew * eh * 4);
            for row in bgra.chunks_exact(w * 4).take(eh) {
                even.extend_from_slice(&row[..ew * 4]);
            }
            YUVBuffer::from_rgb_source(BgraSliceU8::new(&even, (ew, eh)))
        };
        let unit = self.encoder.encode(&yuv).context("encoding the share for the recording")?.to_vec();
        Ok((ew, eh, unit))
    }
}
