//! A call as the app lays it out, apart from any UI framework: which of a
//! meeting chat's calls is running, how the stage's tiles are laid out
//! (a grid of large ones, or a strip under a shared screen), whose tile is
//! lit for speaking, how a shared screen is letterboxed on the stage, the
//! call's clock, when a ringing call rings again, and the camera's
//! background as the settings keep it. The GPUI app names these at their
//! old paths through re-exports.

use std::path::PathBuf;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::CallEvent;

/// Available playback rates in quarter-speed steps, shared by the controls and decoder.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum PlaybackSpeed {
    Half = 2,
    ThreeQuarters,
    #[default]
    Normal,
    OneAndQuarter,
    OneAndHalf,
    OneAndThreeQuarters,
    Double,
}

impl PlaybackSpeed {
    pub const ALL: [Self; 7] = [
        Self::Half, Self::ThreeQuarters, Self::Normal, Self::OneAndQuarter,
        Self::OneAndHalf, Self::OneAndThreeQuarters, Self::Double,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Half => "0.5×",
            Self::ThreeQuarters => "0.75×",
            Self::Normal => "1×",
            Self::OneAndQuarter => "1.25×",
            Self::OneAndHalf => "1.5×",
            Self::OneAndThreeQuarters => "1.75×",
            Self::Double => "2×",
        }
    }
}

/// A decoded picture's pixels.
#[derive(Clone)]
pub enum VideoPixels {
    /// Packed BGRA, 4 bytes a pixel.
    Bgra(Arc<Vec<u8>>),
    /// Planar Y, U and V, U and V at half size each way (openh264's
    /// output), tightly packed.
    I420 { y: Arc<Vec<u8>>, u: Arc<Vec<u8>>, v: Arc<Vec<u8>> },
}

/// A source's latest picture.
#[derive(Clone)]
pub struct SlotFrame {
    pub width: u32,
    pub height: u32,
    /// Counts up per source, so a new frame is told from the last.
    pub seq: u64,
    pub pixels: VideoPixels,
}

/// The reactions a call offers, as the official client's bar lists them.
pub const CALL_REACTIONS: [&str; 5] = ["like", "heart", "laugh", "surprised", "applause"];

/// How long after a ringing call's tone has played out it rings again, in
/// seconds.
pub const RING_GAP: f64 = 0.6;

/// How long the ring tone is taken to last while its sound hasn't loaded,
/// in seconds.
pub const RING_TONE: f64 = 3.0;

/// When a call that last rang at `rang_at` rings again, its tone `tone`
/// seconds long (on any one clock, in seconds).
pub fn next_ring(rang_at: f64, tone: Option<f64>) -> f64 {
    rang_at + tone.unwrap_or(RING_TONE) + RING_GAP
}

/// The open meeting chat's call that has started and not ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveMeeting {
    pub call_id: String,
    /// The "call started" event's time.
    pub started_ms: i64,
    pub conversation_url: Option<String>,
}

/// The earliest call that has started and not ended, from a chat's call
/// events in order (each paired with its message id, the event's time in
/// ms). Calls in one thread can overlap: a stray second call (a join that
/// missed the running one) must not hide the first when it ends.
pub fn live_call<'a>(events: impl Iterator<Item = (&'a str, &'a CallEvent)>) -> Option<LiveMeeting> {
    let mut live: Vec<LiveMeeting> = Vec::new();
    for (msg_id, event) in events {
        if event.ended {
            live.retain(|l| l.call_id != event.call_id);
        } else if !live.iter().any(|l| l.call_id == event.call_id) {
            live.push(LiveMeeting { call_id: event.call_id.clone(), started_ms: msg_id.parse().unwrap_or(0), conversation_url: event.conversation_url.clone() });
        }
    }
    live.into_iter().next()
}

/// How a stage's tiles are laid out: a grid of large ones, or one small
/// strip under a shared screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TileLayout {
    pub cols: usize,
    /// A tile's width; its height is [`TileLayout::h`].
    pub w: f32,
    /// The strip under a shared screen.
    pub small: bool,
    /// The size of the face a tile without video shows.
    pub avatar: f32,
}

/// The gap between tiles, across and down.
pub const TILE_GAP: f32 = 12.0;

impl TileLayout {
    /// For `count` tiles, `small` under a share; narrowed to fit `fit_w`
    /// when given (the call's window is wide enough for the defaults).
    pub fn new(count: usize, small: bool, fit_w: Option<f32>) -> Self {
        let cols = if small {
            count.max(1)
        } else {
            match count {
                0..=1 => 1,
                2..=4 => 2,
                _ => 3,
            }
        };
        let mut w: f32 = if small {
            160.
        } else {
            match cols {
                1 => 420.,
                2 => 340.,
                _ => 280.,
            }
        };
        if let Some(fit) = fit_w {
            w = w.min((fit - TILE_GAP * (cols as f32 - 1.)) / cols as f32).max(72.);
        }
        let avatar = (if small { 36. } else { 64. } as f32).min(w * 0.62 * 0.45);
        TileLayout { cols, w, small, avatar }
    }

    /// A tile's height.
    pub fn h(&self) -> f32 {
        self.w * 0.62
    }

    /// How many tiles each row of `count` holds, top first: full rows of
    /// the columns, the last one what is left (each row centred).
    pub fn rows(&self, count: usize) -> Vec<usize> {
        let cols = self.cols.max(1);
        (0..count.div_ceil(cols)).map(|r| (count - r * cols).min(cols)).collect()
    }
}

/// What the call knows of who is talking, for lighting the tiles.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Talk {
    /// Our microphone hears speech (and isn't muted).
    pub me: bool,
    /// Audio is arriving from the meeting: one flag for the whole mix.
    pub remote: bool,
    /// The SFU has named a dominant speaker among the participants.
    pub any_dominant: bool,
    /// How many others are in the call.
    pub others: usize,
}

impl Talk {
    /// Whether a tile is lit: ours when we are talking; another's when the
    /// SFU names them the dominant speaker and audio is arriving, or until
    /// it names anyone, when they are the only other one and audio is
    /// arriving (the mix is then unambiguously theirs).
    pub fn lit(&self, is_me: bool, dominant: bool) -> bool {
        if is_me {
            self.me
        } else if self.any_dominant {
            dominant && self.remote
        } else {
            self.others == 1 && self.remote
        }
    }
}

/// The call surface's fixed heights around the stage: its header, its
/// control bar, the stage's padding above and below, and the gap between
/// the shared screen and the tiles' strip.
pub const CALL_HEADER_H: f32 = 44.;
pub const CALL_BAR_H: f32 = 72.;
pub const STAGE_PAD: f32 = 24.;
pub const STAGE_GAP: f32 = 16.;

/// The stage's width inside its padding on a call surface `viewport_w`
/// wide, with a side panel `panel_w` wide beside it (0 with none): what
/// the tiles fit ([`TileLayout::new`]'s `fit_w`) and the shared screen's
/// box takes, never under 160.
pub fn stage_w(viewport_w: f32, panel_w: f32) -> f32 {
    (viewport_w - (2. * STAGE_PAD + panel_w)).max(160.)
}

/// The shared screen's box on a call surface `viewport` big, with a side
/// panel `panel_w` wide beside the stage (0 with none) and the tiles'
/// strip of `strip_tile_w`-wide tiles under it: never smaller than 160 by
/// 120.
pub fn share_stage(viewport: (f32, f32), panel_w: f32, strip_tile_w: f32) -> (f32, f32) {
    let strip_h = strip_tile_w * 0.62 + 4.;
    let h = (viewport.1 - (CALL_HEADER_H + CALL_BAR_H + 2. * STAGE_PAD + STAGE_GAP + strip_h)).max(120.);
    (stage_w(viewport.0, panel_w), h)
}

/// The scale that fits a `frame`-sized picture whole into `stage`
/// (letterboxed: the stage shows bars along the sides that don't meet).
pub fn letterbox(frame: (f32, f32), stage: (f32, f32)) -> f32 {
    let (fw, fh) = (frame.0.max(1.), frame.1.max(1.));
    (stage.0 / fw).min(stage.1 / fh)
}

/// A call's clock once connected: "4:05", "1:02:03".
pub fn clock(secs: u64) -> String {
    if secs >= 3600 {
        format!("{}:{:02}:{:02}", secs / 3600, (secs / 60) % 60, secs % 60)
    } else {
        format!("{}:{:02}", secs / 60, secs % 60)
    }
}

/// A running meeting's clock beside its chat's title: "04:05", "1:02:03".
pub fn meeting_clock(secs: i64) -> String {
    let secs = secs.max(0);
    let (h, m, s) = (secs / 3600, (secs % 3600) / 60, secs % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m:02}:{s:02}") }
}

/// The object ids a 1:1 thread's pair names (`<a>_<b>`, sorted).
pub fn pair_ids(pair: &str) -> Vec<String> {
    pair.split('_').map(String::from).collect()
}

/// What is done with the room behind the caller.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "path", rename_all = "snake_case")]
pub enum Background {
    /// The camera as it is.
    #[default]
    Off,
    /// The room blurred, the caller sharp.
    Blur,
    /// A picture of the user's choosing in place of the room.
    Image(PathBuf),
}

impl Background {
    /// What the picker calls the choice.
    pub fn label(&self) -> String {
        match self {
            Background::Off => "None".into(),
            Background::Blur => "Blur".into(),
            Background::Image(path) => path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Picture".into()),
        }
    }

    /// The entry a picker shows selected for it (`None` for off).
    pub fn entry_id(&self) -> Option<String> {
        match self {
            Background::Off => None,
            Background::Blur => Some("blur".into()),
            Background::Image(path) => Some(format!("image:{}", path.display())),
        }
    }

    /// The background a picker's entry names; `None` for "pick" (choose a
    /// picture) or an entry that names none.
    pub fn from_entry(id: Option<&str>) -> Option<Background> {
        match id {
            None => Some(Background::Off),
            Some("blur") => Some(Background::Blur),
            Some(other) => other.strip_prefix("image:").map(|path| Background::Image(path.into())),
        }
    }
}

#[cfg(test)]
mod live_call_tests {
    use super::*;

    fn ev(call_id: &str, ended: bool) -> CallEvent {
        CallEvent { call_id: call_id.into(), ended, duration_secs: None, conversation_url: Some(format!("https://conv/{call_id}")) }
    }

    /// The scrum of 2026-09-04: the real call started 08:49, a stray join
    /// started a second call at 08:59 and left it 12 s later, and the real
    /// call ran on until 09:14.
    #[test]
    fn a_stray_second_call_ending_keeps_the_first_live() {
        let events = [("1788529772835", ev("a63cd49a", false)), ("1788530391834", ev("9b34e593", false)), ("1788530396102", ev("9b34e593", true))];
        let live = live_call(events.iter().map(|(id, e)| (*id, e))).expect("the first call is still live");
        assert_eq!(live.call_id, "a63cd49a");
        assert_eq!(live.started_ms, 1788529772835);
        assert_eq!(live.conversation_url.as_deref(), Some("https://conv/a63cd49a"));

        let mut all = events.to_vec();
        all.push(("1788531240663", ev("a63cd49a", true)));
        assert!(live_call(all.iter().map(|(id, e)| (*id, e))).is_none(), "nothing live once the first call ends");
    }

    #[test]
    fn back_to_back_calls_report_the_running_one() {
        let events = [("1", ev("x", false)), ("2", ev("x", true)), ("3", ev("y", false))];
        assert_eq!(live_call(events.iter().map(|(id, e)| (*id, e))).map(|l| l.call_id).as_deref(), Some("y"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiles_go_one_two_then_three_across_and_one_strip_under_a_share() {
        let cols: Vec<usize> = (1..=9).map(|n| TileLayout::new(n, false, None).cols).collect();
        assert_eq!(cols, [1, 2, 2, 2, 3, 3, 3, 3, 3]);
        assert_eq!(TileLayout::new(1, false, None).w, 420.);
        assert_eq!(TileLayout::new(4, false, None).w, 340.);
        assert_eq!(TileLayout::new(7, false, None).w, 280.);
        let strip = TileLayout::new(5, true, None);
        assert_eq!((strip.cols, strip.w, strip.avatar), (5, 160., 36.));
        assert_eq!(TileLayout::new(7, false, None).rows(7), [3, 3, 1]);
        assert_eq!(TileLayout::new(4, false, None).rows(4), [2, 2]);
        assert!(TileLayout::new(0, false, None).rows(0).is_empty());
    }

    #[test]
    fn a_narrow_stage_narrows_the_tiles_but_not_below_72() {
        let fitted = TileLayout::new(4, false, Some(500.));
        assert_eq!(fitted.w, (500. - TILE_GAP) / 2.);
        assert!(fitted.avatar <= fitted.h() * 0.45);
        assert_eq!(TileLayout::new(9, false, Some(100.)).w, 72.);
    }

    /// The row of tiles under a share, and the grid without one, as wide as they are drawn.
    fn row_w(layout: &TileLayout, count: usize) -> f32 {
        let n = count.min(layout.cols) as f32;
        layout.w * n + 12. * (n - 1.)
    }

    #[test]
    fn a_narrow_meeting_window_shrinks_its_tiles_to_fit() {
        // Half a 1680 pt screen without the chat: about 790 pt of stage.
        let strip = TileLayout::new(6, true, Some(790.));
        assert!(row_w(&strip, 6) <= 790., "strip {} wider than the stage", row_w(&strip, 6));
        // With the chat open, about 456 pt: the grid still fits, and the
        // strip stops at its smallest tile (the rest of it scrolls).
        let grid = TileLayout::new(6, false, Some(456.));
        assert!(row_w(&grid, 6) <= 456., "grid {} wider than the stage", row_w(&grid, 6));
        assert_eq!(TileLayout::new(6, true, Some(456.)).w, 72.);
    }

    #[test]
    fn the_tiles_fit_every_stage_their_smallest_allows() {
        for viewport_w in [520., 640., 800., 1100., 1400., 1920.] {
            for panel_w in [0., 380.] {
                let w = stage_w(viewport_w, panel_w);
                assert!(w >= 160. && w <= viewport_w, "stage {w} of {viewport_w}");
                for count in 1..=9 {
                    for small in [false, true] {
                        let fitted = TileLayout::new(count, small, Some(w));
                        let full = TileLayout::new(count, small, None);
                        // Never wider than the default, never under 72.
                        assert!(fitted.w <= full.w && fitted.w >= 72., "{count} on {w}: {}", fitted.w);
                        assert_eq!(fitted.cols, full.cols);
                        // Where the smallest tiles fit, the row does; the
                        // default is kept wherever it fits.
                        let smallest = 72. * fitted.cols.min(count) as f32 + TILE_GAP * (fitted.cols.min(count) as f32 - 1.);
                        let drawn = row_w(&fitted, count);
                        if smallest <= w {
                            assert!(drawn <= w + 1e-3, "{count} {}: row {drawn} wider than the stage {w}", if small { "in a strip" } else { "in the grid" });
                        } else {
                            assert_eq!(fitted.w, 72., "{count} on {w}: at their smallest, running over (a strip scrolls)");
                        }
                        if row_w(&full, count) <= w {
                            assert_eq!(fitted.w, full.w, "{count} on {w}: room for the default");
                        }
                    }
                }
            }
        }
        // The grid's three across fit 456 at their smallest; nine in a
        // strip don't, and run over.
        assert!(row_w(&TileLayout::new(9, false, Some(456.)), 9) <= 456.);
        assert!(row_w(&TileLayout::new(9, true, Some(456.)), 9) > 456.);
        // The stage is the surface less its padding and the side panel.
        assert_eq!(stage_w(1100., 0.), 1052.);
        assert_eq!(stage_w(1100., 380.), 672.);
        assert_eq!(stage_w(300., 380.), 160.);
    }

    #[test]
    fn the_only_other_person_is_lit_until_the_sfu_names_a_speaker() {
        let talk = Talk { me: false, remote: true, any_dominant: false, others: 1 };
        assert!(talk.lit(false, false));
        assert!(!Talk { others: 2, ..talk }.lit(false, false), "two others: the mix could be either's");
        let named = Talk { any_dominant: true, others: 3, ..talk };
        assert!(named.lit(false, true) && !named.lit(false, false));
        assert!(!Talk { remote: false, ..named }.lit(false, true), "named but silent");
        assert!(Talk { me: true, ..talk }.lit(true, false) && !talk.lit(true, false));
    }

    #[test]
    fn a_share_is_letterboxed_in_what_the_surface_leaves_it() {
        // Header 44, bar 72, padding 48 and gap 16 above the strip.
        let strip_h = 160. * 0.62 + 4.;
        assert_eq!(share_stage((1100., 760.), 0., 160.), (1052., 760. - (180. + strip_h)));
        // A wide screen is bound by the stage's width, a tall one by its height.
        assert_eq!(letterbox((1920., 1080.), (960., 960.)), 0.5);
        assert_eq!(letterbox((1080., 1920.), (960., 960.)), 0.5);
        assert_eq!(share_stage((300., 200.), 380., 160.), (160., 120.));
    }

    #[test]
    fn clocks_read_as_the_app_shows_them() {
        assert_eq!(clock(0), "0:00");
        assert_eq!(clock(245), "4:05");
        assert_eq!(clock(3723), "1:02:03");
        assert_eq!(meeting_clock(245), "04:05");
        assert_eq!(meeting_clock(3723), "1:02:03");
        assert_eq!(meeting_clock(-5), "00:00");
    }

    #[test]
    fn a_ring_comes_again_once_its_tone_and_the_gap_are_over() {
        assert!((next_ring(10., Some(2.0)) - 12.6).abs() < 1e-9);
        assert!((next_ring(10., None) - 13.6).abs() < 1e-9);
    }

    #[test]
    fn backgrounds_keep_the_gpui_apps_shape_in_prefs() {
        assert_eq!(serde_json::to_string(&Background::Blur).ok().as_deref(), Some(r#"{"kind":"blur"}"#));
        let image = Background::Image("/pics/beach.jpg".into());
        assert_eq!(serde_json::to_string(&image).ok().as_deref(), Some(r#"{"kind":"image","path":"/pics/beach.jpg"}"#));
        assert_eq!(serde_json::from_str::<Background>(r#"{"kind":"off"}"#).ok(), Some(Background::Off));
        assert_eq!((Background::Blur.label(), image.label()), ("Blur".into(), "beach.jpg".into()));
        assert_eq!(Background::from_entry(image.entry_id().as_deref()), Some(image));
        assert_eq!(Background::from_entry(Some("pick")), None);
    }
}
