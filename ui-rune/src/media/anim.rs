//! Animated pictures, played as the GPUI app plays them (gpui's image
//! element): a GIF or animated WebP a message shows from elsewhere (a Giphy
//! GIF), the GIF picker's tiles (their animated WebP renditions), a lone
//! emoji's CDN strip (`40_anim_f`, square frames stacked, 40 ms each), and
//! a custom emoji in a message's text whose art is a GIF (gpui plays the
//! inline flow's pictures, which have ids, as any). Each is decoded whole
//! on the pictures' worker (`worker.rs`) at its own size, as gpui decodes
//! it, unless that passes the box it is drawn in at the window's scale
//! ([`frame_box`]: [`FRAME_BOX`] points), then played on the poll clock
//! through one rune `Pixels`
//! (the streaming path: no mip levels, one atlas slot while the size
//! holds, only the windows showing it woken): a frame is set when its time
//! comes, and the poll asks for a wake at the next. Only those in
//! view play, and only while the window has the keyboard focus and motion
//! isn't reduced, as gpui's do; with none playing, nothing wakes the window.
//! Until its frames come, and for good when it is one frame, too big or
//! doesn't decode, the picture is drawn still (rune's `ImageCache`, `mod.rs`).
//!
//! Memory is bounded: one animation's frames at most [`Limits::each`]
//! (past it, it stays still), all of them at most [`Limits::frames`] (past
//! it, the frames of those used longest ago and not in view go, decoded
//! again when shown; a window at rest keeps far fewer, [`AT_REST`]), and at
//! most [`Limits::entries`] animations kept with
//! their bytes (past it, those used longest ago and not in view are
//! forgotten whole, with their still picture, and fetched again if wanted).

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use rune::Pixels;

use super::{Pic, Region};
use super::worker::{Job, Worker};

/// The box an animation's frames are scaled to fit, in points (its largest
/// picture in the transcript is 380 by 320): pixels at scale 1, and twice
/// as many each way on a window drawn at 2x ([`frame_box`]).
pub const FRAME_BOX: u32 = 480;
/// The largest scale the box grows by, so a frame stays a few megabytes.
const MOST_SCALE: f32 = 4.0;

thread_local! {
    /// The largest scale a window has been drawn at, as its view last
    /// noted it (`note_scale`): the windows draw on this thread.
    static SCALE: Cell<f32> = const { Cell::new(1.0) };
}

/// A window's view is drawn at `scale` device pixels a point: animations
/// decoded from now on fit a box that much larger.
pub fn note_scale(scale: f32) {
    if scale.is_finite() && scale > SCALE.with(Cell::get) {
        SCALE.with(|s| s.set(scale.min(MOST_SCALE)));
    }
}

/// The box, in pixels, an animation's frames fit at `scale`: [`FRAME_BOX`]
/// points, never less than [`FRAME_BOX`] pixels.
pub fn frame_box(scale: f32) -> u32 {
    let scale = if scale.is_finite() { scale.clamp(1.0, MOST_SCALE) } else { 1.0 };
    (FRAME_BOX as f32 * scale).round() as u32
}

/// The box for the scale the windows are drawn at now.
fn window_box() -> u32 {
    frame_box(SCALE.with(Cell::get))
}
/// The shortest a frame shows: a zero delay steps a frame a repaint in
/// gpui, about this at 60 Hz.
pub const MIN_DELAY: f64 = 1.0 / 60.0;
/// A strip's frames' delay, as the GPUI app plays them.
const STRIP_DELAY: f64 = 0.040;
/// How near a frame's time counts as come: a timer set for it fires on
/// the whole millisecond, and sums of delays carry rounding.
const EPSILON: f64 = 1e-6;

/// The decoded frames out of view a window at rest keeps: a chat's emoji
/// strips and a small GIF, where one large GIF is up to 32 MB.
const AT_REST: usize = 12 << 20;

/// How much the animations hold.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Decoded frame bytes of one animation.
    pub each: usize,
    /// Decoded frame bytes of all of them.
    pub frames: usize,
    /// Animations kept, with their source bytes.
    pub entries: usize,
}

impl Limits {
    pub const DEFAULT: Limits = Limits { each: 32 << 20, frames: 96 << 20, entries: 96 };
}

/// What an animation's bytes are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Gif,
    WebP,
    /// A Teams emoticon's strip: a PNG of square frames, stacked.
    Strip,
}

impl Kind {
    /// A GIF or WebP by its first bytes; anything else isn't animated.
    pub fn sniff(bytes: &[u8]) -> Option<Kind> {
        if bytes.starts_with(b"GIF8") {
            Some(Kind::Gif)
        } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
            Some(Kind::WebP)
        } else {
            None
        }
    }
}

/// Where an animation's bytes are: in hand, of a known kind, or in a file
/// (the GPUI app's cache), read and sniffed on the worker.
#[derive(Clone, Debug)]
pub enum Source {
    Bytes(Kind, Arc<[u8]>),
    File(PathBuf),
}

/// `source`'s frames fitted to `frame_box`, as [`decode`] gives them; a
/// file that isn't a GIF or WebP is a still picture. Frames that pass
/// `limit` at a box larger than [`FRAME_BOX`] are decoded again at
/// [`FRAME_BOX`], so a long animation plays (softer) rather than standing
/// still; they still say `frame_box` was asked for, so a window at that
/// scale doesn't ask again.
pub fn decode_source(source: &Source, limit: usize, frame_box: u32) -> Result<Decoded, Still> {
    let at = |frame_box| match source {
        Source::Bytes(kind, bytes) => decode(*kind, bytes, limit, frame_box),
        Source::File(path) => {
            let bytes = std::fs::read(path).map_err(|e| Still::Failed(format!("{} wasn't read: {e}", path.display())))?;
            match Kind::sniff(&bytes) {
                Some(kind) => decode(kind, &bytes, limit, frame_box),
                None => Err(Still::OneFrame),
            }
        }
    };
    match at(frame_box) {
        Err(Still::TooBig { bytes, .. }) if frame_box > FRAME_BOX => {
            log::info!("an animation's frames at {frame_box} px passed {limit} bytes ({bytes} so far): decoded again at {FRAME_BOX} px");
            at(FRAME_BOX).map(|fitted| Decoded { frame_box, ..fitted })
        }
        decoded => decoded,
    }
}

/// An animation's frames, decoded.
#[derive(Debug)]
pub struct Decoded {
    pub width: u32,
    pub height: u32,
    /// Straight-alpha RGBA, `width * height` pixels each, with how long
    /// each shows in seconds.
    pub frames: Vec<(Vec<u8>, f64)>,
    /// The box it was decoded for (fitted to it, or to [`FRAME_BOX`] when
    /// that passed the bound), and whether that made it smaller than its
    /// own size: a window drawn at a larger scale decodes it again.
    pub frame_box: u32,
    pub cut: bool,
}

impl Decoded {
    pub(crate) fn bytes(&self) -> usize {
        self.frames.iter().map(|(rgba, _)| rgba.len()).sum()
    }
}

/// Why an animation is drawn still.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Still {
    /// One frame: a still picture after all.
    OneFrame,
    /// Its frames would pass the bound for one animation.
    TooBig { bytes: usize, limit: usize },
    Failed(String),
}

/// Every frame of `bytes`, as `kind`, each at its own size unless that
/// passes `frame_box` pixels, then scaled to fit it; or why it is drawn
/// still. Stops decoding as soon as the frames pass `limit` bytes.
pub fn decode(kind: Kind, bytes: &[u8], limit: usize, frame_box: u32) -> Result<Decoded, Still> {
    use image::AnimationDecoder;
    let failed = |what: &str, e: image::ImageError| Still::Failed(format!("{what}: {e}"));
    let cursor = std::io::Cursor::new(bytes);
    let frames: image::Frames<'_> = match kind {
        Kind::Gif => image::codecs::gif::GifDecoder::new(cursor).map_err(|e| failed("the GIF didn't open", e))?.into_frames(),
        Kind::WebP => {
            let decoder = image::codecs::webp::WebPDecoder::new(cursor).map_err(|e| failed("the WebP didn't open", e))?;
            if !decoder.has_animation() {
                return Err(Still::OneFrame);
            }
            decoder.into_frames()
        }
        Kind::Strip => return strip(bytes, limit),
    };
    let decoded = decode_frames(frames, limit, frame_box)?;
    if decoded.frames.len() < 2 {
        return Err(Still::OneFrame);
    }
    Ok(decoded)
}

pub(crate) fn frame_delay(frame: &image::Frame) -> f64 {
    let (numer, denom) = frame.delay().numer_denom_ms();
    (f64::from(numer) / f64::from(denom.max(1)) / 1000.0).max(MIN_DELAY)
}

fn decode_frames(frames: image::Frames<'_>, limit: usize, frame_box: u32) -> Result<Decoded, Still> {
    let mut out = Decoded { width: 0, height: 0, frames: Vec::new(), frame_box, cut: false };
    let mut held = 0;
    for frame in frames {
        let frame = frame.map_err(|e| Still::Failed(format!("a frame didn't decode: {e}")))?;
        let delay = frame_delay(&frame);
        let buffer = frame.into_buffer();
        out.cut |= buffer.width() > frame_box || buffer.height() > frame_box;
        let rgba = fit(buffer, frame_box);
        held += rgba.as_raw().len();
        if held > limit {
            return Err(Still::TooBig { bytes: held, limit });
        }
        (out.width, out.height) = rgba.dimensions();
        out.frames.push((rgba.into_raw(), delay));
    }
    if out.frames.is_empty() {
        return Err(Still::OneFrame);
    }
    Ok(out)
}

/// A strip's square frames, top first, 40 ms each, their alpha kept.
fn strip(bytes: &[u8], limit: usize) -> Result<Decoded, Still> {
    let image = image::load_from_memory(bytes).map_err(|e| Still::Failed(format!("the strip didn't decode: {e}")))?.to_rgba8();
    let (w, h) = image.dimensions();
    if w == 0 || h < w {
        return Err(Still::Failed(format!("the strip is {w}x{h}, not square frames stacked")));
    }
    let count = h / w;
    let bytes = (w as usize) * (w as usize) * 4 * count as usize;
    if bytes > limit {
        return Err(Still::TooBig { bytes, limit });
    }
    if count < 2 {
        return Err(Still::OneFrame);
    }
    let frames = (0..count).map(|i| (image::imageops::crop_imm(&image, 0, i * w, w, w).to_image().into_raw(), STRIP_DELAY)).collect();
    Ok(Decoded { width: w, height: w, frames, frame_box: u32::MAX, cut: false })
}

/// `frame` scaled down to fit `frame_box`, when it doesn't.
fn fit(frame: image::RgbaImage, frame_box: u32) -> image::RgbaImage {
    let (w, h) = frame.dimensions();
    if w <= frame_box && h <= frame_box {
        return frame;
    }
    let k = (frame_box as f32 / w as f32).min(frame_box as f32 / h as f32);
    let (nw, nh) = (((w as f32 * k).round() as u32).max(1), ((h as f32 * k).round() as u32).max(1));
    image::imageops::resize(&frame, nw, nh, image::imageops::FilterType::Triangle)
}

/// The animations, as far as they have come.
pub struct Anims {
    entries: HashMap<Pic, Anim>,
    in_view: HashMap<Region, Vec<Pic>>,
    limits: Limits,
    /// Decoded frame bytes held.
    bytes: usize,
    stamp: u64,
    /// When the frame timer is armed for, if it is.
    armed: Option<f64>,
    /// How many played at the last advance, for the log's word when that
    /// changes.
    playing: usize,
}

struct Anim {
    state: State,
    /// What it plays through, once its frames are here.
    pixels: Pixels,
    used: u64,
}

enum State {
    /// Its bytes asked of the service (a strip).
    Fetching,
    Decoding { source: Source },
    Ready { source: Source, play: Play },
    /// Its frames let go to keep the bound; decoded again when shown.
    Idle { source: Source },
    /// Drawn still for good.
    Still,
}

pub(crate) struct Play {
    decoded: Arc<Decoded>,
    /// The frame shown.
    at: usize,
    /// When it began showing, on the poll clock; `None` while paused, as
    /// gpui forgets its last frame time when a picture stops playing.
    since: Option<f64>,
}

impl Play {
    pub(crate) fn new(decoded: Arc<Decoded>, pixels: &Pixels) -> Self {
        pixels.set(decoded.width, decoded.height, decoded.frames[0].0.clone());
        Self { decoded, at: 0, since: None }
    }

    pub(crate) fn pause(&mut self) {
        self.since = None;
    }

    pub(crate) fn advance(&mut self, now: f64, pixels: &Pixels) -> f64 {
        let frames = &self.decoded.frames;
        let total: f64 = frames.iter().map(|(_, d)| d).sum();
        let mut since = *self.since.get_or_insert(now);
        // Whole loops gone by while nothing drew are skipped.
        if now - since > total {
            since += ((now - since) / total).floor() * total;
        }
        let mut at = self.at;
        while now - since >= frames[at].1 - EPSILON {
            since += frames[at].1;
            at = (at + 1) % frames.len();
        }
        if at != self.at {
            pixels.set(self.decoded.width, self.decoded.height, frames[at].0.clone());
            self.at = at;
        }
        self.since = Some(since);
        since + frames[at].1
    }
}

impl Anims {
    pub fn new(limits: Limits) -> Anims {
        Anims { entries: HashMap::new(), in_view: HashMap::new(), limits, bytes: 0, stamp: 0, armed: None, playing: 0 }
    }

    /// `pic`'s bytes came: a GIF or WebP is decoded on `worker`, unless
    /// it is known still. Whether they were taken.
    pub fn offer(&mut self, pic: &Pic, kind: Kind, source: Arc<[u8]>, worker: &mut Worker) -> bool {
        self.offer_source(pic, Source::Bytes(kind, source), worker)
    }

    /// `pic`'s bytes are in the file at `path`: read and decoded on
    /// `worker` (a still picture's file stays still). Whether it was taken.
    pub fn offer_file(&mut self, pic: &Pic, path: PathBuf, worker: &mut Worker) -> bool {
        self.offer_source(pic, Source::File(path), worker)
    }

    fn offer_source(&mut self, pic: &Pic, source: Source, worker: &mut Worker) -> bool {
        self.stamp += 1;
        if let Some(anim) = self.entries.get(pic)
            && matches!(anim.state, State::Still | State::Ready { .. } | State::Decoding { .. })
        {
            return false;
        }
        worker.run(Job::Animation { pic: pic.clone(), source: source.clone(), limit: self.limits.each, frame_box: window_box() });
        let anim = self.entries.entry(pic.clone()).or_insert_with(|| Anim { state: State::Fetching, pixels: Pixels::new(), used: 0 });
        anim.state = State::Decoding { source };
        anim.used = self.stamp;
        true
    }

    /// Whether `pic` is known here, in any state.
    pub fn holds(&self, pic: &Pic) -> bool {
        self.entries.contains_key(pic)
    }

    /// Whether a region shows `pic` as an animation now.
    pub fn wanted(&self, pic: &Pic) -> bool {
        self.in_view.values().flatten().any(|p| p == pic)
    }

    /// A strip for `pic` is wanted: whether to fetch its bytes (only the
    /// first time).
    pub fn want_strip(&mut self, pic: &Pic) -> bool {
        self.stamp += 1;
        if let Some(anim) = self.entries.get_mut(pic) {
            anim.used = self.stamp;
            return false;
        }
        self.entries.insert(pic.clone(), Anim { state: State::Fetching, pixels: Pixels::new(), used: self.stamp });
        true
    }

    /// The strip for `pic` couldn't be had: it stays still.
    pub fn strip_failed(&mut self, pic: &Pic, why: &str) {
        log::warn!("animation {pic:?} not loaded: {why}; drawn still");
        if let Some(anim) = self.entries.get_mut(pic) {
            anim.state = State::Still;
        }
    }

    /// The worker decoded `pic`: it shows its first frame. Whether what is
    /// drawn changed (then [`Anims::trim`] keeps the bounds).
    pub fn decoded(&mut self, pic: &Pic, result: Result<Decoded, Still>) -> bool {
        let Some(anim) = self.entries.get_mut(pic) else { return false };
        let State::Decoding { source } = std::mem::replace(&mut anim.state, State::Still) else { return false };
        match result {
            Ok(decoded) => {
                let (w, h) = (decoded.width, decoded.height);
                log::info!("an animation is ready: {} frames, {w}x{h}, {} KiB", decoded.frames.len(), decoded.bytes() >> 10);
                self.bytes += decoded.bytes();
                anim.state = State::Ready { source, play: Play::new(decoded.into(), &anim.pixels) };
                true
            }
            Err(Still::OneFrame) => false,
            Err(why) => {
                log::info!("animation {pic:?} drawn still: {why:?}");
                false
            }
        }
    }

    /// What `pic` plays through, once its frames are here.
    pub fn pixels(&self, pic: &Pic) -> Option<&Pixels> {
        match &self.entries.get(pic)?.state {
            State::Ready { .. } => Some(&self.entries.get(pic)?.pixels),
            _ => None,
        }
    }

    /// The frame `pic` shows, once its frames are here.
    pub fn frame(&self, pic: &Pic) -> Option<usize> {
        match &self.entries.get(pic)?.state {
            State::Ready { play, .. } => Some(play.at),
            _ => None,
        }
    }

    /// Whether `pic` is decoding.
    pub fn decoding(&self, pic: &Pic) -> bool {
        matches!(self.entries.get(pic).map(|a| &a.state), Some(State::Decoding { .. }))
    }

    pub(super) fn region_empty(&self, region: Region) -> bool {
        !self.in_view.contains_key(&region)
    }

    /// The animations `region` shows now, in place of those it showed: an
    /// idle one among them is decoded again, as is one cut to a box smaller
    /// than a window drawn at a larger scale since wants. Whether one came
    /// into view (to wake a window that isn't drawing).
    pub fn show(&mut self, region: Region, pics: Vec<Pic>, worker: &mut Worker) -> bool {
        if pics.is_empty() {
            self.in_view.remove(&region);
            return false;
        }
        self.stamp += 1;
        let before: HashSet<&Pic> = self.in_view.values().flatten().collect();
        let frame_box = window_box();
        let mut came = false;
        for pic in &pics {
            let Some(anim) = self.entries.get_mut(pic) else { continue };
            anim.used = self.stamp;
            came |= !before.contains(pic) && matches!(anim.state, State::Ready { .. });
            if let State::Ready { play, .. } = &anim.state
                && play.decoded.cut
                && play.decoded.frame_box < frame_box
                && let State::Ready { source, play } = std::mem::replace(&mut anim.state, State::Still)
            {
                self.bytes = self.bytes.saturating_sub(play.decoded.bytes());
                anim.state = State::Idle { source };
            }
            if let State::Idle { source } = &anim.state {
                let source = source.clone();
                worker.run(Job::Animation { pic: pic.clone(), source: source.clone(), limit: self.limits.each, frame_box });
                anim.state = State::Decoding { source };
            }
        }
        self.in_view.insert(region, pics);
        came
    }

    /// Whether any animation in view has its frames.
    pub fn any_in_view(&self) -> bool {
        self.in_view.values().flatten().any(|p| self.frame(p).is_some())
    }

    /// Play what is in view at `now` on the poll clock, if `playing` (the
    /// window focused, motion not reduced). Turning off animated images
    /// leaves call reactions enabled. Paused images keep their frame.
    pub fn advance(&mut self, now: f64, playing: bool, animate_media: bool) -> Option<f64> {
        let shown: HashSet<&Pic> = self.in_view.values().flatten().collect();
        let mut next: Option<f64> = None;
        let mut played = 0;
        for (pic, anim) in &mut self.entries {
            let State::Ready { play, .. } = &mut anim.state else { continue };
            if !playing || !shown.contains(pic) || (!animate_media && !matches!(pic, Pic::CallReaction(..))) {
                play.pause();
                continue;
            }
            played += 1;
            let due = play.advance(now, &anim.pixels);
            next = Some(next.map_or(due, |n: f64| n.min(due)));
        }
        if played != self.playing {
            log::info!("animations playing: {played} (were {})", self.playing);
            self.playing = played;
        }
        next
    }

    /// The frame timer is to fire at `due`: whether to arm it (it isn't
    /// armed for then or sooner).
    pub fn arm(&mut self, due: f64, now: f64) -> bool {
        if self.armed.is_some_and(|at| at > now && at <= due) {
            return false;
        }
        self.armed = Some(due);
        true
    }

    /// The frame timer fired.
    pub fn fired(&mut self) {
        self.armed = None;
    }

    /// Past the bounds, let go of what was used longest ago and isn't in
    /// view: frames first, then whole animations. The animations forgotten
    /// whole, whose still pictures go too.
    pub fn trim(&mut self) -> Vec<Pic> {
        let by_age = self.unseen_by_age();
        self.let_frames_go(&by_age, self.limits.frames);
        let mut forgotten = Vec::new();
        for pic in by_age {
            if self.entries.len() <= self.limits.entries {
                break;
            }
            if matches!(self.entries.get(&pic).map(|a| &a.state), Some(State::Decoding { .. } | State::Fetching)) {
                continue;
            }
            if let Some(Anim { state: State::Ready { play, .. }, .. }) = self.entries.remove(&pic) {
                self.bytes = self.bytes.saturating_sub(play.decoded.bytes());
            }
            forgotten.push(pic);
        }
        forgotten
    }

    /// The window came to rest: the frames out of view go, those used longest
    /// ago first, down to [`AT_REST`].
    pub fn trim_at_rest(&mut self) {
        let by_age = self.unseen_by_age();
        let unseen: usize = by_age.iter().filter_map(|pic| match &self.entries.get(pic)?.state {
            State::Ready { play, .. } => Some(play.decoded.bytes()),
            _ => None,
        }).sum();
        self.let_frames_go(&by_age, self.bytes - unseen + AT_REST);
    }

    /// The animations not in view, those used longest ago first.
    fn unseen_by_age(&self) -> Vec<Pic> {
        let shown: HashSet<&Pic> = self.in_view.values().flatten().collect();
        let mut by_age: Vec<(u64, &Pic)> = self.entries.iter().filter(|(p, _)| !shown.contains(p)).map(|(p, a)| (a.used, p)).collect();
        by_age.sort_unstable_by_key(|(used, _)| *used);
        by_age.into_iter().map(|(_, pic)| pic.clone()).collect()
    }

    /// Let the frames of `pics` go, in order, while more than `keep` bytes
    /// are held.
    fn let_frames_go(&mut self, pics: &[Pic], keep: usize) {
        for pic in pics {
            if self.bytes <= keep {
                break;
            }
            let Some(anim) = self.entries.get_mut(pic).filter(|a| matches!(a.state, State::Ready { .. })) else { continue };
            if let State::Ready { source, play } = std::mem::replace(&mut anim.state, State::Still) {
                self.bytes = self.bytes.saturating_sub(play.decoded.bytes());
                anim.state = State::Idle { source };
            }
        }
    }

    /// Decoded frame bytes held.
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// How many animations are kept, in any state.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture_art::{animated_gif, emoji_strip, landscape};

    #[test]
    fn a_gif_decodes_every_frame_with_its_delay_and_a_strip_its_squares() {
        let gif = animated_gif("t", 32, 16, 3, 70);
        assert_eq!(Kind::sniff(&gif), Some(Kind::Gif));
        let d = decode(Kind::Gif, &gif, usize::MAX, FRAME_BOX).expect("frames");
        assert_eq!((d.width, d.height, d.frames.len()), (32, 16, 3));
        assert!(d.frames.iter().all(|(rgba, delay)| rgba.len() == 32 * 16 * 4 && (*delay - 0.07).abs() < 1e-9));
        assert_ne!(d.frames[0].0, d.frames[1].0, "each frame differs");
        let strip = decode(Kind::Strip, &emoji_strip(20, 5), usize::MAX, FRAME_BOX).expect("strip");
        assert_eq!((strip.width, strip.height, strip.frames.len()), (20, 20, 5));
        assert!(strip.frames.iter().all(|(_, delay)| *delay == STRIP_DELAY));
    }

    #[test]
    fn what_cant_play_is_drawn_still() {
        assert_eq!(decode(Kind::Gif, &animated_gif("t", 8, 8, 1, 50), usize::MAX, FRAME_BOX).err(), Some(Still::OneFrame));
        let too_big = decode(Kind::Gif, &animated_gif("t", 64, 64, 4, 50), 64 * 64 * 4 * 2, FRAME_BOX);
        assert!(matches!(too_big, Err(Still::TooBig { .. })), "{too_big:?}");
        assert!(matches!(decode(Kind::Gif, b"GIF89a broken", usize::MAX, FRAME_BOX), Err(Still::Failed(_))));
        assert_eq!(Kind::sniff(&landscape("t", 4, 4)), None, "a PNG isn't animated");
    }

    #[test]
    fn a_large_gif_is_scaled_to_fit_the_box() {
        let d = decode(Kind::Gif, &animated_gif("t", 960, 240, 2, 50), usize::MAX, FRAME_BOX).expect("frames");
        assert_eq!((d.width, d.height), (FRAME_BOX, FRAME_BOX / 4));
        assert!(d.cut);
    }

    #[test]
    fn on_a_2x_window_a_gif_keeps_its_own_size_up_to_twice_the_box() {
        // 760 by 640: a 380 by 320 point picture's own pixels at 2x.
        let gif = animated_gif("t", 760, 640, 2, 50);
        let at_1x = decode(Kind::Gif, &gif, usize::MAX, frame_box(1.0)).expect("frames");
        assert_eq!((at_1x.width, at_1x.height), (480, 404), "fitted to 480 px at 1x");
        let at_2x = decode(Kind::Gif, &gif, usize::MAX, frame_box(2.0)).expect("frames");
        assert_eq!((at_2x.width, at_2x.height), (760, 640), "its own size at 2x, as gpui decodes it");
        assert!(!at_2x.cut);
        let wide = decode(Kind::Gif, &animated_gif("t", 2400, 600, 2, 50), usize::MAX, frame_box(2.0)).expect("frames");
        assert_eq!((wide.width, wide.height), (960, 240), "never past the box at the window's scale");
        assert_eq!(frame_box(0.5), FRAME_BOX, "never under the box at 1x");
        assert_eq!(frame_box(f32::NAN), FRAME_BOX);
        assert_eq!(frame_box(9.0), FRAME_BOX * 4, "capped for memory");
    }

    #[test]
    fn frames_too_big_at_the_windows_scale_are_decoded_at_the_box_instead() {
        let gif: Arc<[u8]> = animated_gif("t", 960, 960, 3, 50).into();
        // Room for three frames at 480 px, not at 960.
        let limit = 480 * 480 * 4 * 3;
        let d = decode_source(&Source::Bytes(Kind::Gif, gif), limit, frame_box(2.0)).expect("frames at the box");
        assert_eq!((d.width, d.height, d.frames.len()), (FRAME_BOX, FRAME_BOX, 3));
    }

    #[test]
    fn one_fitted_to_the_box_for_the_bound_isnt_decoded_again_at_the_same_scale() {
        note_scale(2.0);
        let mut worker = Worker::new(std::sync::Arc::new(|| {}));
        // Room for three frames at 480 px, not at the 2x window's 960.
        let mut anims = Anims::new(Limits { each: 480 * 480 * 4 * 3, ..Limits::DEFAULT });
        let pic = Pic::Remote("https://media.example.com/large.gif".into());
        let take = |anims: &mut Anims, worker: &mut Worker| {
            worker.wait();
            for done in worker.take_done() {
                if let super::super::worker::Done::Animation { pic, result } = done {
                    anims.decoded(&pic, result);
                }
            }
        };
        anims.offer(&pic, Kind::Gif, animated_gif("t", 960, 960, 3, 50).into(), &mut worker);
        take(&mut anims, &mut worker);
        assert_eq!(anims.pixels(&pic).map(|p| p.size()), Some((FRAME_BOX, FRAME_BOX)), "fitted to the box for the bound");
        for _ in 0..2 {
            anims.show(Region::Lightbox, vec![pic.clone()], &mut worker);
            assert!(!anims.decoding(&pic), "playing, not decoded again for the window it was decoded for");
        }
    }

    #[test]
    fn a_window_drawn_at_a_larger_scale_decodes_a_cut_animation_again() {
        let mut worker = Worker::new(std::sync::Arc::new(|| {}));
        let mut anims = Anims::new(Limits::DEFAULT);
        let pic = Pic::Remote("https://media.example.com/big.gif".into());
        let take = |anims: &mut Anims, worker: &mut Worker| {
            worker.wait();
            for done in worker.take_done() {
                if let super::super::worker::Done::Animation { pic, result } = done {
                    anims.decoded(&pic, result);
                }
            }
        };
        anims.offer(&pic, Kind::Gif, animated_gif("t", 760, 640, 2, 50).into(), &mut worker);
        take(&mut anims, &mut worker);
        assert_eq!(anims.pixels(&pic).map(|p| p.size()), Some((480, 404)), "the box at 1x");
        anims.show(Region::Lightbox, vec![pic.clone()], &mut worker);
        assert!(!anims.decoding(&pic), "nothing to do at the same scale");
        note_scale(2.0);
        anims.show(Region::Lightbox, vec![pic.clone()], &mut worker);
        assert!(anims.decoding(&pic), "decoded again for the 2x window");
        take(&mut anims, &mut worker);
        assert_eq!(anims.pixels(&pic).map(|p| p.size()), Some((760, 640)), "its own size");
        anims.show(Region::Lightbox, vec![pic.clone()], &mut worker);
        assert!(!anims.decoding(&pic), "not cut: nothing more to do");
    }

    #[test]
    fn frames_advance_with_the_clock_only_while_shown_and_playing() {
        let mut worker = Worker::new(std::sync::Arc::new(|| {}));
        let mut anims = Anims::new(Limits::DEFAULT);
        let pic = Pic::Remote("https://media.example.com/t.gif".into());
        anims.offer(&pic, Kind::Gif, animated_gif("t", 8, 8, 4, 100).into(), &mut worker);
        worker.wait();
        for done in worker.take_done() {
            if let super::super::worker::Done::Animation { pic, result } = done {
                anims.decoded(&pic, result);
            }
        }
        let near = |due: Option<f64>, at: f64| due.is_some_and(|d| (d - at).abs() < 1e-9);
        assert_eq!(anims.frame(&pic), Some(0));
        assert_eq!(anims.advance(0.0, true, true), None, "nothing in view plays");
        anims.show(Region::Lightbox, vec![pic.clone()], &mut worker);
        assert_eq!(anims.advance(0.5, true, false), None, "animated images are disabled");
        assert!(near(anims.advance(1.0, true, true), 1.1), "the first frame shows its 100 ms from now");
        assert!(near(anims.advance(1.25, true, true), 1.3));
        assert_eq!(anims.frame(&pic), Some(2));
        // Unfocused: it holds its frame, and nothing is due.
        assert_eq!(anims.advance(5.0, false, true), None);
        assert_eq!(anims.frame(&pic), Some(2));
        // Playing again, it goes on from that frame.
        assert!(near(anims.advance(9.0, true, true), 9.1));
        assert_eq!(anims.frame(&pic), Some(2));
        assert!(near(anims.advance(9.1, true, true), 9.2), "a frame's time come to the millisecond is come");
        assert_eq!(anims.frame(&pic), Some(3));
        anims.show(Region::Lightbox, Vec::new(), &mut worker);
        assert_eq!(anims.advance(9.5, true, true), None, "out of view, it stops");
    }

    #[test]
    fn past_the_bound_the_frames_not_in_view_go_and_come_back_when_shown() {
        let mut worker = Worker::new(std::sync::Arc::new(|| {}));
        let one = 8 * 8 * 4 * 4;
        let mut anims = Anims::new(Limits { each: usize::MAX, frames: one * 2, entries: 3 });
        let pics: Vec<Pic> = (0..4).map(|i| Pic::Remote(format!("https://media.example.com/{i}.gif"))).collect();
        let mut forgotten = Vec::new();
        for pic in &pics {
            anims.offer(pic, Kind::Gif, animated_gif("t", 8, 8, 4, 100).into(), &mut worker);
            worker.wait();
            for done in worker.take_done() {
                if let super::super::worker::Done::Animation { pic, result } = done {
                    anims.decoded(&pic, result);
                }
            }
            forgotten.extend(anims.trim());
            anims.show(Region::Lightbox, vec![pic.clone()], &mut worker);
        }
        assert!(anims.bytes() <= one * 2, "{} bytes held", anims.bytes());
        assert!(anims.len() <= 3);
        assert_eq!(forgotten, vec![pics[0].clone()], "the oldest forgotten whole");
        assert_eq!(anims.frame(&pics[3]), Some(0), "what is in view keeps its frames");
        assert_eq!(anims.frame(&pics[1]), None, "the next oldest let its frames go");
        // Shown again, it is decoded again.
        anims.show(Region::Lightbox, vec![pics[1].clone()], &mut worker);
        assert!(anims.decoding(&pics[1]));
    }

    #[test]
    fn at_rest_the_frames_not_in_view_go_down_to_the_reserve() {
        let mut worker = Worker::new(std::sync::Arc::new(|| {}));
        let mut anims = Anims::new(Limits::DEFAULT);
        let pics: Vec<Pic> = (0..5).map(|i| Pic::Remote(format!("https://media.example.com/{i}.gif"))).collect();
        for pic in &pics {
            anims.offer(pic, Kind::Gif, animated_gif("t", 480, 480, 10, 100).into(), &mut worker);
            worker.wait();
            for done in worker.take_done() {
                if let super::super::worker::Done::Animation { pic, result } = done {
                    anims.decoded(&pic, result);
                }
            }
            anims.show(Region::Lightbox, vec![pic.clone()], &mut worker);
        }
        let one = 480 * 480 * 4 * 10;
        assert!(anims.trim().is_empty());
        assert_eq!(anims.bytes(), 5 * one, "within the bound, all held");
        // The first is looked at again, so the second is the oldest.
        anims.show(Region::Lightbox, vec![pics[0].clone()], &mut worker);
        anims.trim_at_rest();
        assert_eq!(anims.bytes(), 2 * one, "the one in view, and as many out of it as the reserve takes");
        assert_eq!(anims.frame(&pics[0]), Some(0), "still playing");
        assert_eq!(anims.frame(&pics[4]), Some(0), "the last one seen");
        anims.show(Region::Lightbox, vec![pics[1].clone()], &mut worker);
        assert!(anims.decoding(&pics[1]), "decoded again when shown");
    }
}
