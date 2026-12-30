//! Pictures: people's, messages', emoji art. Each is looked for first in
//! the GPUI app's image cache (`img/` under its cache directory, which only
//! the live copy writes, `keep.rs`), then asked of the service through
//! teams-core's calls on the tokio runtime (`load`). Bytes and files go to rune's [`ImageCache`], which decodes on
//! a worker of its own and wakes the window; the poll then takes what was
//! decoded, and a view draws a [`Picture`] in place of what stood for it
//! (initials, a blank box, an emoji's character). A GIF draws its first
//! frame from there until its every frame is decoded on the pictures' own
//! worker (`worker.rs`), then plays through `Pixels::set` (`anim.rs`),
//! rune's streaming path, where `ImageCache` suits a still picture (decoded
//! and mip-mapped once on its worker, shared by content, released when the
//! last handle goes).
//!
//! Memory is bounded in entries and in decoded bytes: past either bound,
//! the pictures used longest ago go, except those in view now
//! ([`Media::show`]) and the bundled art ([`Media::with_bundled`]). One
//! request per picture is ever on its way, and one that failed is asked
//! for again only after [`RETRY_AFTER`].

pub mod anim;
pub mod keep;
pub mod lightbox;
mod load;
#[cfg(test)]
mod privacy_tests;
pub mod worker;

pub use load::{message_animations, message_pictures};

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use rune::{Image, ImageCache, Pixels, Waker};

use crate::state::Pane;

/// How long after a failed fetch a picture may be asked for again.
pub const RETRY_AFTER: f64 = 300.0;

/// How long after a picture on this computer wasn't there it is looked
/// for again (a call being recorded writes its shared screen's picture
/// only once the share begins).
pub const LOCAL_RETRY: f64 = 5.0;

/// A picture the window draws, by where it comes from.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Pic {
    /// A person's profile picture, by object id.
    Avatar(String),
    /// A message's picture as the transcript shows it (an AMS object's
    /// inline view), by object id.
    Message(String),
    /// The full-size rendition of one, for the lightbox.
    FullMessage(String),
    /// A picture hosted elsewhere (a Giphy GIF), by its URL.
    Remote(String),
    /// A lone emoji's art, by its key: the CDN's still 40 px frame the
    /// GPUI app draws until the strip plays (its reaction's,
    /// `teams_model::emoji::emoticon_art_url`), and the strip's key.
    Emoji(String),
    /// A Teams emoji's frame in a message's text, by the address its
    /// markup names (`process_message_html`'s: the 20 px frame in a line of
    /// text, the 40 px one in a message of emoji alone, a tone's own), as
    /// the GPUI app's inline flow loads it.
    EmojiFrame(String),
    /// A tenant's custom emoji's art, by its key (`<name>;<document id>`).
    CustomEmoji(String),
    /// A Fluent reaction's art (the CDN's still 40 px frame of the
    /// emoticon it is drawn with, `teams_model::emoji::emoticon_art_url`;
    /// the bundled picture for the classic six and applause), by its reaction key.
    Reaction(String),
    /// A link preview's picture, through the service's thumbnail rendition,
    /// by the picture's URL.
    LinkThumb(String),
    /// A shared video's poster (OneDrive's thumbnail of it), by its link.
    VideoPoster(String),
    /// A meeting recording's thumbnail (an AMS object's thumbnail
    /// rendition), by object id.
    RecordingThumb(String),
    /// A picture on this computer, by its path (a recorded call's shared
    /// screen): read, never fetched.
    Local(String),
    /// A picture shared as a file in a message, by its link: fetched
    /// through the shares API, at most teams-model's cap for a picture
    /// (none over it).
    SharedFile(String),
    /// A call reaction's animated strip, by the reaction and its frames'
    /// size in pixels (`call::faces`).
    CallReaction(String, u32),
}

impl Pic {
    /// A message's picture: hosted elsewhere when it has a URL, else an
    /// AMS object. `None` for one without an id.
    pub fn of_image(im: &teams_model::MsgImage) -> Option<Pic> {
        match &im.url {
            Some(url) => Some(Pic::Remote(url.clone())),
            None if im.id.is_empty() || im.id.starts_with("http") => None,
            None => Some(Pic::Message(im.id.clone())),
        }
    }

    /// Whether `self` is a public Microsoft CDN Fluent emoji (never private
    /// avatars, messages, or tenant custom emoji).
    pub fn is_public_emoji(&self) -> bool {
        matches!(self, Pic::Reaction(_) | Pic::Emoji(_))
    }

    /// The name the GPUI app keeps it under in its image cache, when it
    /// keeps one (`store::save_image`'s keys).
    pub fn cache_name(&self) -> Option<String> {
        match self {
            Pic::Avatar(uid) => Some(format!("avatar-{uid}")),
            Pic::Message(oid) => Some(format!("msgimg-{oid}")),
            Pic::FullMessage(oid) => Some(format!("msgimg-full-{oid}")),
            // A reaction's art, which for an emoji is the same CDN frame.
            Pic::Emoji(key) | Pic::CustomEmoji(key) | Pic::Reaction(key) => Some(format!("reaction-{key}")),
            // The GPUI app's key for a call reaction's strip.
            Pic::CallReaction(name, px) => Some(format!("callreact-{name}@{px}_anim_f")),
            // The GPUI app keeps a recording's thumbnail as a message's.
            Pic::RecordingThumb(oid) => Some(format!("msgimg-{oid}")),
            // gpui keeps an inline frame in memory only.
            Pic::Remote(_) | Pic::EmojiFrame(_) | Pic::LinkThumb(_) | Pic::VideoPoster(_) | Pic::Local(_) | Pic::SharedFile(_) => None,
        }
    }

    /// How long a cached copy stands before it is fetched again: a week
    /// for a profile picture (the GPUI app's refresh; the service marks
    /// them cacheable for 60 days), for ever for the rest (an AMS object
    /// never changes, nor does emoji art).
    pub fn fresh_for(&self) -> Option<Duration> {
        match self {
            Pic::Avatar(_) => Some(Duration::from_secs(7 * 24 * 3600)),
            _ => None,
        }
    }

    /// Whether the service answering that it has none is the last word
    /// this session: a person without a picture, a picture with no full
    /// size, a custom emoji with no art. A message's picture missing from
    /// its answer is asked for again later, as the GPUI app does.
    fn none_is_final(&self) -> bool {
        match self {
            // A shared picture over the cap.
            Pic::Avatar(_) | Pic::FullMessage(_) | Pic::CustomEmoji(_) | Pic::VideoPoster(_) | Pic::Local(_) | Pic::SharedFile(_) => true,
            // An address this copy doesn't follow (see `load::fetch`).
            Pic::Remote(url) => !url.starts_with("https://"),
            Pic::EmojiFrame(url) => !url.starts_with(EMOJI_CDN),
            Pic::Message(_) | Pic::Emoji(_) | Pic::Reaction(_) | Pic::LinkThumb(_) | Pic::RecordingThumb(_) | Pic::CallReaction(..) => false,
        }
    }
}

/// Where Teams' emoji art is (`teams_model::html::emoticon_asset_url`): the
/// only address an emoji frame is fetched from.
pub const EMOJI_CDN: &str = "https://statics.teams.cdn.office.net/evergreen-assets/personal-expressions/";

impl Pic {
    /// A custom emoji's art, which may be animated: by its key, or the
    /// GPUI app's cached file of one (`reaction-<key>`), as a message's
    /// text names it.
    pub fn is_custom_emoji(&self) -> bool {
        match self {
            Pic::CustomEmoji(_) => true,
            Pic::Local(path) => path.rsplit('/').next().is_some_and(|f| f.starts_with("reaction-")),
            _ => false,
        }
    }
}

/// A decoded picture, ready to draw. Include the page colour in row
/// versions so a screenshot can resize after the worker identifies it.
#[derive(Clone)]
pub struct Picture {
    image: Image,
    blurred: Arc<OnceLock<Option<Pixels>>>,
    pub(crate) page_ground: Option<[u8; 3]>,
}

impl Picture {
    fn new(image: Image) -> Self {
        Self { image, blurred: Arc::default(), page_ground: None }
    }

    pub fn pixels(&self) -> &Pixels {
        self.image.pixels()
    }

    /// Rune can skip layer blur on CPU. Only hand the renderer an already
    /// blurred thumbnail in streamer mode, even in the first frame. Cloned
    /// handles share the result until the source picture is replaced.
    pub(crate) fn private_pixels(&self) -> Option<&Pixels> {
        self.blurred.get_or_init(|| {
            // At most 15 pixels on the long edge. Keep the blur proportional
            // to the picture so even a large profile card reveals no detail.
            let [w, h] = self.image.size()?;
            let level = w.max(h).checked_ilog2()?.saturating_sub(3) as usize;
            let (w, h, rgba) = self.image.mip_to_rgba(level)?;
            let small = image::RgbaImage::from_raw(w, h, rgba)?;
            let blurred = image::imageops::blur(&small, w.max(h) as f32 / 4.0);
            Some(Pixels::from_rgba(w, h, blurred.into_raw()))
        }).as_ref()
    }

    /// Its size in pixels.
    pub fn size(&self) -> (f32, f32) {
        self.image.size().map_or((0.0, 0.0), |[w, h]| (w as f32, h as f32))
    }
}

impl PartialEq for Picture {
    fn eq(&self, other: &Picture) -> bool {
        self.image.id() == other.image.id() && self.page_ground == other.page_ground
    }
}

impl Eq for Picture {}

impl Hash for Picture {
    fn hash<H: Hasher>(&self, h: &mut H) {
        self.image.id().hash(h);
        self.page_ground.hash(h);
    }
}

impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Picture({:?})", self.image.size())
    }
}

/// How much the store keeps decoded.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub entries: usize,
    /// Decoded bytes, mip levels included.
    pub bytes: usize,
}

impl Limits {
    /// A long session's worth: every avatar a sidebar shows (64 px each,
    /// about 22 KB decoded) and a few dozen message pictures.
    pub const DEFAULT: Limits = Limits { entries: 2048, bytes: 192 << 20 };
}

/// Where pictures are in view, each region's set replaced as it scrolls.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Region {
    Sidebar,
    /// My avatar in the sidebar's footer.
    Chrome,
    Transcript(Pane),
    Lightbox,
    /// The composer's picker rows' art, and its staged pictures.
    Picker(Pane),
    Staged(Pane),
    /// The art of the emoji in the composer's text.
    Composer(Pane),
    /// The emoji picker's grid.
    EmojiPicker,
    /// The three choices shared by message hover bars and context menus.
    QuickReactions,
    /// The GIF picker's grid.
    GifPicker,
    /// The Activity view's rows, and the sidebar's stack of its cards.
    Activity,
    /// The calendar's organizers.
    Calendar,
    /// The Recordings view's cards and a recorded call's tiles.
    Recordings,
    /// Active participants on the live stage and in the People panel.
    CallParticipants,
    /// The camera menu and Settings can be visible in separate windows.
    CameraBackgrounds(crate::host::Win),
    /// A call's reaction faces: the React picker's and the one floating.
    CallReactions,
}

/// The pictures, as far as they have come.
pub struct Media {
    cache: ImageCache,
    /// The GPUI app's image cache, when this window reads one.
    dir: Option<PathBuf>,
    /// Separate public Fluent emoji cache (`emoji/` or `TEAMS_EMOJI_CACHE`).
    emoji_dir: Option<PathBuf>,
    entries: HashMap<Pic, Entry>,
    /// The entries handed to the decoder, in the order they went.
    decoding: Vec<Pic>,
    in_view: HashMap<Region, Vec<Pic>>,
    limits: Limits,
    /// Decoded bytes held, mip levels included.
    bytes: usize,
    /// Bumped by each use, for which was used longest ago.
    stamp: u64,
    /// How many fetches have been asked of the service (offline, where
    /// none goes out, as well).
    fetches: u64,
    /// The animations among them, played on the poll clock.
    pub anims: anim::Anims,
    /// Decodes animations and makes PNGs, off the UI thread.
    worker: worker::Worker,
    /// Wakes the window: an animation come into view while it idles.
    wake: Waker,
    /// Whether motion is reduced, as the last view found it (animations
    /// stand still then, as gpui's do).
    reduced_motion: Cell<bool>,
    /// PNGs made for Copy image, waiting for the poll.
    copies: Vec<Copied>,
    /// Where what the live copy fetches is kept (`keep.rs`).
    pub keep: keep::Keeper,
    /// The bundled pictures, decoded from the start and never let go.
    bundled: HashSet<Pic>,
}

struct Entry {
    slot: Slot,
    used: u64,
}

/// Where a picture is.
enum Slot {
    /// Asked of the service (offline, never answered). A cached copy past
    /// its age keeps drawing meanwhile.
    Fetching { stale: Option<Shown> },
    /// Handed to the decoder, from `from`.
    Decoding { image: Image, from: Origin, stale: Option<Shown> },
    Ready(Shown),
    /// Nothing to draw: the service has none (`retry_at` is `None`: not
    /// asked again this session), or getting it failed (asked again once
    /// the clock passes `retry_at`).
    Missing { retry_at: Option<f64> },
}

#[derive(Clone)]
struct Shown {
    picture: Picture,
    bytes: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Origin {
    /// The GPUI app's cache; `refresh` when the copy is past its age.
    Disk { refresh: bool },
    Service,
}

/// What a caller does after [`Media::want`].
#[derive(Debug, PartialEq, Eq)]
pub enum Want {
    /// Nothing: it is drawn, on its way, or not to be asked for yet.
    Nothing,
    /// Fetch it from the service.
    Fetch,
}

/// The store needs the CPU decode, including failures. Rune's `is_ready`
/// tracks GPU availability and can still be false after `Image::wait` in
/// a headless runtime with no uploader.
fn decoded(image: &Image) -> bool {
    image.size().is_some() || image.error().is_some()
}

impl Media {
    /// Pictures from the GPUI app's image cache at `dir` (when there is
    /// one) and the service, decoded by a worker that calls `wake` after
    /// each picture.
    pub fn new(wake: Waker, dir: Option<PathBuf>, limits: Limits) -> Media {
        Media {
            cache: ImageCache::new(wake.clone()),
            dir,
            emoji_dir: None,
            entries: HashMap::new(),
            decoding: Vec::new(),
            in_view: HashMap::new(),
            limits,
            bytes: 0,
            stamp: 0,
            fetches: 0,
            anims: anim::Anims::new(anim::Limits::DEFAULT),
            worker: worker::Worker::new(wake.clone()),
            wake,
            reduced_motion: Cell::new(false),
            copies: Vec::new(),
            keep: keep::Keeper::Store,
            bundled: HashSet::new(),
        }
    }

    /// Attach a separate directory for public Fluent CDN emoji art (never used
    /// for private avatars, message images, or tenant custom emoji).
    pub fn with_emoji_dir(mut self, emoji_dir: Option<PathBuf>) -> Media {
        self.emoji_dir = emoji_dir;
        self
    }

    /// `pictures` in hand from the start, decoded now and kept whatever
    /// the bounds so a bundled reaction stays visible even after eviction
    /// of other images. One that fails to decode is fetched as usual.
    pub fn with_bundled(mut self, pictures: impl IntoIterator<Item = (Pic, &'static [u8])>) -> Media {
        for (pic, bytes) in pictures {
            let image = self.cache.load(bytes);
            if let Err(e) = image.wait() {
                log::warn!("bundled picture {pic:?} didn't decode: {e}");
                continue;
            }
            let shown = Shown { bytes: decoded_bytes(&image), picture: Picture::new(image) };
            self.bytes += shown.bytes;
            self.bundled.insert(pic.clone());
            self.entries.insert(pic, Entry { slot: Slot::Ready(shown), used: 0 });
        }
        self
    }

    /// What wakes the window (a video's pictures wake it too).
    pub fn waker(&self) -> Waker {
        self.wake.clone()
    }

    /// No window to wake: tests and scenes, which wait for their pictures
    /// ([`Media::wait_decoding`]).
    pub fn quiet(dir: Option<PathBuf>, limits: Limits) -> Media {
        Media::new(Arc::new(|| {}), dir, limits)
    }

    /// The picture to draw for `pic`, once there is one (a copy past its
    /// age until the fresh one comes).
    pub fn picture(&self, pic: &Pic) -> Option<Picture> {
        match &self.entries.get(pic)?.slot {
            Slot::Ready(shown) => Some(shown.picture.clone()),
            Slot::Fetching { stale } | Slot::Decoding { stale, .. } => stale.as_ref().map(|s| s.picture.clone()),
            Slot::Missing { .. } => None,
        }
    }

    /// Whether `pic` couldn't be had (for a box that says so).
    pub fn missing(&self, pic: &Pic) -> bool {
        matches!(self.entries.get(pic).map(|e| &e.slot), Some(Slot::Missing { .. }))
    }

    /// Whether the service has none for `pic`, which isn't asked for again
    /// this session (rather than a fetch that failed).
    pub fn none_there(&self, pic: &Pic) -> bool {
        matches!(self.entries.get(pic).map(|e| &e.slot), Some(Slot::Missing { retry_at: None }))
    }

    /// `pic` is wanted at `now` on the clock: from the GPUI app's cache
    /// when it has it, else from the service, unless it is drawn, on its
    /// way, or failed too lately to ask again.
    pub fn want(&mut self, pic: &Pic, now: f64) -> Want {
        self.stamp += 1;
        if let Some(entry) = self.entries.get_mut(pic) {
            entry.used = self.stamp;
            if !matches!(entry.slot, Slot::Missing { retry_at: Some(at) } if now >= at) {
                return Want::Nothing;
            }
            if !matches!(pic, Pic::Local(_)) {
                entry.slot = Slot::Fetching { stale: None };
                self.fetches += 1;
                return Want::Fetch;
            }
            // A file on this computer is looked for again, below.
            self.entries.remove(pic);
        }
        let on_disk = self.disk_path(pic).and_then(|path| Some((std::fs::metadata(&path).ok().filter(|m| m.is_file())?, path)));
        let slot = match on_disk {
            Some((meta, path)) => {
                let age = meta.modified().ok().and_then(|t| t.elapsed().ok());
                let refresh = pic.fresh_for().is_some_and(|fresh| age.is_none_or(|age| age > fresh));
                // Read and decoded on the decoder's worker, not here.
                self.decoding.push(pic.clone());
                Slot::Decoding { image: self.cache.file(path, 64.0, 1.0), from: Origin::Disk { refresh }, stale: None }
            }
            // A file on this computer that isn't there (yet): nothing to
            // draw until it is.
            None if matches!(pic, Pic::Local(_)) => Slot::Missing { retry_at: Some(now + LOCAL_RETRY) },
            None => {
                self.fetches += 1;
                Slot::Fetching { stale: None }
            }
        };
        let fetch = matches!(slot, Slot::Fetching { .. });
        self.entries.insert(pic.clone(), Entry { slot, used: self.stamp });
        if fetch { Want::Fetch } else { Want::Nothing }
    }

    /// Where `pic` is on this computer, if anywhere: its own path, or the
    /// GPUI app's cached copy.
    fn disk_path(&self, pic: &Pic) -> Option<PathBuf> {
        match pic {
            Pic::Local(path) => Some(PathBuf::from(path)),
            _ if pic.is_public_emoji() => {
                let file = teams_core::store::conv_key(&pic.cache_name()?);
                if let Some(path) = self.emoji_dir.as_ref().map(|d| d.join(&file)).filter(|p| p.is_file()) {
                    return Some(path);
                }
                self.dir.as_ref().map(|d| d.join(file))
            }
            _ => self.dir.as_ref().zip(pic.cache_name()).map(|(dir, name)| dir.join(teams_core::store::conv_key(&name))),
        }
    }

    /// The service answered for `pic` at `now`: bytes go to the decoder;
    /// none, or an error, leave what was drawn (or nothing) and say when
    /// it may be asked for again. Whether what is drawn changed.
    pub fn fetched(&mut self, pic: &Pic, result: Result<Option<Vec<u8>>, String>, now: f64) -> bool {
        self.stamp += 1;
        let entry = self.entries.entry(pic.clone()).or_insert(Entry { slot: Slot::Fetching { stale: None }, used: self.stamp });
        // Not on its way (it went from the store and came back, or this is
        // a test's fixture): only bytes are taken.
        if !matches!(entry.slot, Slot::Fetching { .. }) && !matches!(result, Ok(Some(_))) {
            return false;
        }
        let stale = match std::mem::replace(&mut entry.slot, Slot::Missing { retry_at: None }) {
            Slot::Fetching { stale } | Slot::Decoding { stale, .. } => stale,
            Slot::Ready(shown) => Some(shown),
            Slot::Missing { .. } => None,
        };
        let failed = match result {
            Ok(Some(bytes)) => {
                // A GIF or WebP from elsewhere plays once its frames are in,
                // as does a custom emoji's in a message's text in view.
                if let Some(kind) = anim::Kind::sniff(&bytes)
                    && (matches!(pic, Pic::Remote(_)) || (pic.is_custom_emoji() && self.anims.wanted(pic)))
                {
                    self.anims.offer(pic, kind, bytes.as_slice().into(), &mut self.worker);
                }
                entry.slot = Slot::Decoding { image: self.cache.load(bytes), from: Origin::Service, stale };
                self.decoding.push(pic.clone());
                return false;
            }
            Ok(None) if pic.none_is_final() => None,
            Ok(None) => Some("the answer held no picture".to_owned()),
            Err(why) => Some(why),
        };
        if let Some(why) = &failed {
            log::warn!("picture {pic:?} not loaded: {why}");
        }
        match stale {
            // What was drawn stays.
            Some(shown) => {
                entry.slot = Slot::Ready(shown);
                false
            }
            // What stood for it stays, or a box says it couldn't be had.
            None => {
                entry.slot = Slot::Missing { retry_at: failed.map(|_| now + RETRY_AFTER) };
                true
            }
        }
    }

    /// Whether [`Media::take_decoded`] has anything to take: a picture
    /// decoded, or the worker's work done.
    pub fn has_decoded(&self) -> bool {
        self.worker.has_done()
            || self.decoding.iter().any(|pic| matches!(self.entries.get(pic).map(|e| &e.slot), Some(Slot::Decoding { image, .. }) if decoded(image)))
    }

    /// Take what the decoder finished: whether a frame is needed, and
    /// the pictures to fetch now (a cached copy that didn't decode, or one
    /// past its age, drawn meanwhile).
    pub fn take_decoded(&mut self, now: f64) -> (bool, Vec<Pic>) {
        let mut changed = self.take_worked();
        let mut fetch = Vec::new();
        let decoding = std::mem::take(&mut self.decoding);
        for pic in decoding {
            let Some(entry) = self.entries.get_mut(&pic) else { continue };
            let Slot::Decoding { image, .. } = &entry.slot else { continue };
            if !decoded(image) {
                self.decoding.push(pic);
                continue;
            }
            let Slot::Decoding { image, from, stale } = std::mem::replace(&mut entry.slot, Slot::Missing { retry_at: None }) else { continue };
            changed = true;
            let error = image.error().map(|e| e.to_string());
            entry.slot = match (error, from) {
                (None, from) => {
                    if !cfg!(target_arch = "wasm32") && matches!(pic, Pic::Message(_)) && !image.is_animated()
                        && image.size().is_some_and(|[w, h]| w >= 200 && h >= 40)
                    {
                        self.worker.run(worker::Job::Page { pic: pic.clone(), image: image.clone() });
                    }
                    let shown = Shown { bytes: decoded_bytes(&image), picture: Picture::new(image) };
                    self.bytes += shown.bytes;
                    if let Some(old) = &stale {
                        self.bytes = self.bytes.saturating_sub(old.bytes);
                    }
                    if from == (Origin::Disk { refresh: true }) {
                        fetch.push(pic.clone());
                        Slot::Fetching { stale: Some(shown) }
                    } else {
                        Slot::Ready(shown)
                    }
                }
                // A cached copy that doesn't decode: the service's, then.
                (Some(why), Origin::Disk { .. }) => {
                    log::warn!("cached picture {pic:?} didn't decode ({why}); asking the service");
                    fetch.push(pic.clone());
                    Slot::Fetching { stale }
                }
                (Some(why), Origin::Service) => {
                    log::warn!("picture {pic:?} didn't decode: {why}");
                    match stale {
                        Some(shown) => Slot::Ready(shown),
                        None => Slot::Missing { retry_at: Some(now + RETRY_AFTER) },
                    }
                }
            };
        }
        self.fetches += fetch.len() as u64;
        if changed {
            self.trim();
        }
        // The web wake only schedules a poll for a changed frame. The poll
        // delivers the copy (or its error) even if no picture changed.
        (changed || self.has_copies(), fetch)
    }

    /// A pane may move between windows, so consult the shared registry
    /// before skipping an empty update from either composer.
    pub(crate) fn region_empty(&self, region: Region) -> bool {
        self.in_view.get(&region).is_none_or(Vec::is_empty) && self.anims.region_empty(region)
    }

    /// The pictures `region` shows now, in place of those it showed: kept
    /// whatever the bounds, until it shows others.
    pub fn show(&mut self, region: Region, pics: Vec<Pic>) {
        self.stamp += 1;
        for pic in &pics {
            if let Some(entry) = self.entries.get_mut(pic) {
                entry.used = self.stamp;
            }
        }
        self.in_view.insert(region, pics);
        self.trim();
    }

    /// Past either bound, let the pictures used longest ago go (not those
    /// in view, those on their way, nor the bundled ones): the candidates
    /// found and ordered once, then let go oldest first until both bounds
    /// hold.
    fn trim(&mut self) {
        self.trim_to(self.limits);
    }

    /// Release cold pictures and animations' frames at rest, leaving room for a return to the last chat.
    /// Never evict visible, in-flight or bundled images, even under pressure.
    pub fn trim_at_rest(&mut self) {
        self.anims.trim_at_rest();
        self.trim_to(Limits { entries: self.limits.entries / 2, bytes: self.limits.bytes / 2 });
    }

    fn trim_to(&mut self, limits: Limits) {
        let over = |m: &Media| m.entries.len() > limits.entries || m.bytes > limits.bytes;
        if !over(self) {
            return;
        }
        let shown: HashSet<&Pic> = self.in_view.values().flatten().collect();
        let mut candidates: Vec<(u64, Pic)> = self
            .entries
            .iter()
            .filter(|(pic, e)| matches!(e.slot, Slot::Ready(_) | Slot::Missing { .. }) && !shown.contains(pic) && !self.bundled.contains(*pic))
            .map(|(pic, e)| (e.used, pic.clone()))
            .collect();
        candidates.sort_unstable_by_key(|(used, _)| *used);
        for (_, victim) in candidates {
            if !over(self) {
                break;
            }
            if let Some(Entry { slot: Slot::Ready(shown), .. }) = self.entries.remove(&victim) {
                self.bytes = self.bytes.saturating_sub(shown.bytes);
            }
        }
    }

    /// Block until every picture handed to the decoder is decoded: for
    /// scenes and tests, whose windows nothing wakes.
    pub fn wait_decoding(&self) {
        for pic in &self.decoding {
            if let Some(Entry { slot: Slot::Decoding { image, .. }, .. }) = self.entries.get(pic) {
                let _decoded = image.wait();
            }
        }
        self.worker.wait();
    }

    /// What the pictures' worker finished: animations' frames, which
    /// start showing, and PNGs for Copy image, which wait for the poll
    /// ([`Media::take_copies`]). Whether what is drawn changed.
    fn take_worked(&mut self) -> bool {
        let mut changed = false;
        for done in self.worker.take_done() {
            match done {
                worker::Done::Animation { pic, result } => changed |= self.anims.decoded(&pic, result),
                worker::Done::Page { pic, id, ground } => {
                    // A newer decode can replace the picture during sampling.
                    if let Some(ground) = ground
                        && let Some(Entry { slot: Slot::Ready(shown), .. }) = self.entries.get_mut(&pic)
                        && shown.picture.image.id() == id
                    {
                        shown.picture.page_ground = Some(ground);
                        changed = true;
                    }
                }
                worker::Done::Png { oid, full, result } => self.copies.push(Copied { oid, full, result }),
            }
        }
        if changed {
            for pic in self.anims.trim() {
                self.forget(&pic);
            }
        }
        changed
    }

    /// Whether a PNG made for Copy image waits to be taken.
    pub fn has_copies(&self) -> bool {
        !self.copies.is_empty()
    }

    /// The PNGs made for Copy image since last asked.
    pub fn take_copies(&mut self) -> Vec<Copied> {
        std::mem::take(&mut self.copies)
    }

    /// Make `bytes` (message picture `oid`, at its `full` size or not) a
    /// PNG on the worker, for Copy image.
    pub fn make_png(&mut self, oid: &str, full: bool, bytes: Vec<u8>) {
        self.worker.run(worker::Job::Png { oid: oid.to_owned(), full, bytes });
    }

    /// The bytes the GPUI app's image cache holds for `pic`, read now (a
    /// user's Copy image: one file).
    pub fn cached_bytes(&self, pic: &Pic) -> Option<Vec<u8>> {
        let path = self.dir.as_ref()?.join(teams_core::store::conv_key(&pic.cache_name()?));
        std::fs::read(path).ok()
    }

    /// The GIF the GPUI app keeps of emoji `key`'s animation, made on a
    /// dark canvas or a light one (`keep::emoji_animation_name`), read now:
    /// a few kilobytes, once per emoji.
    pub fn kept_emoji_animation(&self, key: &str, dark: bool) -> Option<Vec<u8>> {
        let name = keep::emoji_animation_name(key, dark);
        let bytes = std::fs::read(self.dir.as_ref()?.join(teams_core::store::conv_key(&name))).ok()?;
        (anim::Kind::sniff(&bytes) == Some(anim::Kind::Gif)).then_some(bytes)
    }

    /// `pic`'s animation from the GIF the GPUI app keeps of it.
    pub fn offer_kept_animation(&mut self, pic: &Pic, gif: Vec<u8>) {
        self.anims.offer(pic, anim::Kind::Gif, gif.into(), &mut self.worker);
    }

    /// A strip's bytes for `pic` (a lone emoji's animation) came, or not.
    pub fn strip_fetched(&mut self, pic: &Pic, result: Result<Vec<u8>, String>) {
        match result {
            Ok(bytes) => {
                self.anims.offer(pic, anim::Kind::Strip, bytes.into(), &mut self.worker);
            }
            Err(why) => self.anims.strip_failed(pic, &why),
        }
    }

    /// The animations `region` shows now: those come into view wake the
    /// window, which may be idle, for the poll to play them. A custom
    /// emoji's art is read from its file then, the first time it shows (a
    /// GIF plays, as gpui plays a picture with an id; any other stays
    /// still).
    pub fn show_animations(&mut self, region: Region, pics: Vec<Pic>) {
        for pic in pics.iter().filter(|p| p.is_custom_emoji()) {
            if !self.anims.holds(pic)
                && let Some(path) = self.disk_path(pic).filter(|p| p.is_file())
            {
                self.anims.offer_file(pic, path, &mut self.worker);
            }
        }
        if self.anims.show(region, pics, &mut self.worker) {
            (self.wake)();
        }
    }

    /// What `pic` plays through, once its frames are here.
    pub fn animation(&self, pic: &Pic) -> Option<Pixels> {
        self.anims.pixels(pic).cloned()
    }

    /// The view found motion reduced, or not.
    pub fn note_reduced_motion(&self, on: bool) {
        self.reduced_motion.set(on);
    }

    pub fn reduced_motion(&self) -> bool {
        self.reduced_motion.get()
    }

    /// Let `pic` go from the store, whatever state it is in: asked for
    /// again, it is looked for afresh.
    fn forget(&mut self, pic: &Pic) {
        if let Some(Entry { slot: Slot::Ready(shown), .. }) = self.entries.remove(pic) {
            self.bytes = self.bytes.saturating_sub(shown.bytes);
        }
    }

    /// How many pictures the store holds, in any state.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The decoded bytes held, mip levels included.
    pub fn decoded_bytes(&self) -> usize {
        self.bytes
    }

    /// How many fetches have been asked of the service.
    pub fn fetches(&self) -> u64 {
        self.fetches
    }

    /// Whether the store holds `pic` in any state.
    pub fn holds(&self, pic: &Pic) -> bool {
        self.entries.contains_key(pic)
    }

    /// Whether `pic` is on its way: asked of the service, or decoding.
    pub fn pending(&self, pic: &Pic) -> bool {
        matches!(self.entries.get(pic).map(|e| &e.slot), Some(Slot::Fetching { .. } | Slot::Decoding { .. }))
    }
}

/// A PNG made for Copy image.
pub struct Copied {
    pub oid: String,
    /// Of the full size, not the inline one.
    pub full: bool,
    pub result: Result<Vec<u8>, String>,
}

/// What `image` holds decoded: its pixels and the mip levels under them
/// (a third more).
fn decoded_bytes(image: &Image) -> usize {
    image.size().map_or(0, |[w, h]| (w as usize) * (h as usize) * 4 * 4 / 3)
}
