//! A video's views, as the GPUI app's: the card of a video file in a
//! message (its tile, or the video playing in it), the panel over the
//! window, and the controls both draw.

use rune::{Color, Cursor, El, SurfaceFit, Tx, col, el, icon, row, text};
use rune_kit::{ControlSize, IconButton, IconButtonVariant, Slider};
use teams_core::util::FileCard;

use super::{CardState, Feedback, Phase, PlaybackSpeed, Presentation, VideoPlayer};
use crate::chrome::{self, Dialog};
use crate::icons;
use crate::look::{self, Look};
use crate::media::{Media, Pic};
use crate::state::{Pane, Teams};
use crate::viewers::card::{CARD_PAD, preview_body, preview_button};

/// The tile's size in a card, the GPUI app's.
const TILE: (f32, f32) = (376.0, 212.0);
/// A video's card width where the pane has room.
const CARD_W: f32 = 400.0;
/// The picture's height over the window.
const OVER_H: f32 = 540.0;
const INLINE_CONTROLS_H: f32 = 34.0;

/// A video file's card in message `msg` of `pane` (the GPUI app's file
/// card with a video preview): its name and kind with Download, over its
/// tile or the video playing in it. A press plays it here.
pub fn card(s: &Teams, pane: Pane, msg: &str, n: usize, file: &FileCard, room: f32, t: &Look) -> El {
    // In a narrow pane the card keeps to the room it has, its tile in
    // proportion (the GPUI app's `VIDEO_H * w / VIDEO_W`).
    let card_w = CARD_W.min(room);
    let tile_w = card_w - 2.0 * CARD_PAD - 2.0;
    let size = (tile_w, TILE.1 * tile_w / TILE.0);
    let state = s.video_card_state(file);
    let kind = if file.ext.is_empty() { "File".to_owned() } else { file.ext.to_uppercase() };
    let k = &t.kit;
    // Space after a download must still control playback.
    let download = chrome::keeps_focus(crate::viewers::card::download(s, file, msg, n, t));
    let played = file.clone();
    let msg_id = msg.to_owned();
    let play = move |s: &mut Teams, tx: &mut rune::Tx| {
        if !s.ui.layers.video_player.as_ref().is_some_and(|v| v.plays(&played.url) && !matches!(v.phase, Phase::Failed(_))) {
            // Release Rune's keyboard focus as well as the composer model so Space reaches the player.
            tx.blur();
            s.open_video(pane, &msg_id, &played, true);
        }
    };
    let header = crate::viewers::card::header(file, kind, t).key("file-header").trailing(download);
    // Once playing, leave Space to the player and skip a redundant Tab stop.
    let mut body = preview_body();
    let header = if matches!(state, CardState::Tile | CardState::Failed(_)) {
        body = body.child(preview_button(format!("Play {}", t.shown(&file.name)), play.clone(), t));
        header.on_press(play)
    } else {
        header
    };
    let preview = match &state {
        CardState::Fetching | CardState::Failed(_) | CardState::Playing(_) => {
            s.ui.layers.video_player.as_ref().map(|v| inline(v, &s.m.read().media, s.m.read().prefs.video_volume, size, t))
        }
        CardState::Tile | CardState::Over => None,
    };
    let preview = preview.unwrap_or_else(|| {
        let poster = s.m.read().media.picture(&Pic::VideoPoster(file.url.clone()));
        tile(poster.as_ref().filter(|_| !t.streamer).map(|p| p.pixels()), size)
    });
    col().key(format!("file-{msg}-{n}")).mt(6.0).w(card_w).radius(k.radius.lg).fill(t.raised).border(1.0, k.c.border_muted)
        .child(header.build(k))
        .child(body.child(preview))
}

/// The tile of a video not playing: its poster when there is one, under a
/// round play mark.
fn tile(poster: Option<&rune::Pixels>, size: (f32, f32)) -> El {
    let mut t = col().key("video-tile").size(size.0, size.1).radius(6.0).clip_rounded(6.0).fill(Color::BLACK).center();
    // A play mark over the picture, whatever the theme: white on a dark wash.
    if let Some(p) = poster {
        t = t.child(el().role("image").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).pixels_fit(p, SurfaceFit::Fit));
    }
    t.child(col().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).center().child(play_mark(false)))
}

fn play_mark(pause: bool) -> El {
    col()
        .size(56.0, 56.0)
        .radius(28.0)
        .fill(Color::BLACK.alpha(0.55))
        .border(2.0, Color::WHITE.alpha(0.9))
        .center()
        .child(icon(if pause { &icons::PAUSE } else { &icons::PLAY }, 22.0).color(Color::WHITE))
}

/// A short click toggles playback. Rune captures the hold and sends Up
/// on release or cancellation, suppressing the click in both cases.
pub(crate) fn playback_surface(mut surface: El, v: &VideoPlayer, t: &Look) -> El {
    surface = surface.on_press(Teams::toggle_video).cursor(Cursor::Pointer);
    if v.shown.playing {
        surface = surface.on_long_press_drag(|s: &mut Teams, d, _| match d.phase {
            rune::Phase::Down => s.hold_video(true),
            rune::Phase::Up => s.hold_video(false),
            rune::Phase::Move => {}
        });
    }
    match v.shown.feedback {
        Some(Feedback::Toggle { paused, .. }) => surface.child(
            col().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).center()
                .child(play_mark(paused).key("video-center"))),
        Some(Feedback::DoubleSpeed) => surface.child(
            row().pin(Some(0.0), Some(16.0), Some(0.0), None).center().child(speed_indicator(t))),
        None => surface,
    }
}

fn speed_indicator(t: &Look) -> El {
    use anomaly_rune_ui::{Paint, SurfaceLevel, surface};
    // Anomaly's own card is opaque. The host layer lets bright frames bleed through.
    let p = Paint { k: rune_theme_opencode::kit(true), host_surfaces: false, ..t.paint() };
    const HEIGHT: f32 = 28.0;
    let pill = row().key("video-speed").role("status").label("Playing at double speed")
        .h(HEIGHT).pl(12.0).pr(9.0).gap(4.0).center()
        .child(text("2×").font(p.strong()).color(p.text()))
        .child(icon(&rune_kit::glyphs::CHEVRONS_RIGHT, 16.0).color(p.text()).a11y_hidden());
    surface::apply(pill, p, SurfaceLevel::Card, HEIGHT / 2.0)
}

/// The video playing in its card: the picture at the tile's size (the
/// poster, faded, until a picture comes), a press on it playing or
/// pausing, and the compact controls directly below it so bright frames
/// never bleed through rounded clip corners or hide behind the bar.
fn inline(v: &VideoPlayer, media: &Media, volume: f32, size: (f32, f32), t: &Look) -> El {
    let top = [6.0, 6.0, 0.0, 0.0];
    let bottom = [0.0, 0.0, 6.0, 6.0];
    let stage = col()
        .size(size.0, size.1)
        .corners(top)
        .clip_corners(top)
        .fill(Color::BLACK)
        .child(picture(v, media, t).key("inline-video-picture"));
    let bar = col()
        .w_full()
        .corners(bottom)
        .clip_corners(bottom)
        // Keep the dark kit’s track and time legible in light and dark themes.
        .fill(rune_theme_opencode::kit(true).c.bg_deep)
        // A press on the strip is its own, not the picture's.
        .on_press(|_: &mut Teams| {}).cursor(rune::Cursor::Default)
        .child(control_strip(v, true, volume, t, None, false));
    col().key("inline-video").w(size.0).child(stage).child(bar)
}

/// The picture filling what holds it: the surface once a picture came,
/// else the poster faded; what is on its way or failed over it.
pub(crate) fn picture(v: &VideoPlayer, media: &Media, t: &Look) -> El {
    let mut p = col().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).center();
    match v.poster.as_ref().filter(|_| !t.streamer).and_then(|pic| media.picture(pic)) {
        Some(poster) if !v.shown.pictured => p = p.child(el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).opacity(0.6).pixels_fit(poster.pixels(), SurfaceFit::Fit)),
        _ => {}
    }
    #[cfg(target_arch = "wasm32")]
    if let Phase::Ready(player) = &v.phase && let Some(pixels) = player.pixels() {
        p = p.child(el().key("sample-video").role("image").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).pixels_fit(pixels, SurfaceFit::Fit));
    }
    if v.shown.pictured {
        p = p.child(el().key("video-surface").role("image").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).native_surface(&v.surface, SurfaceFit::Fit));
    }
    let loading_circle = |key: &str| {
        col()
            .key(key)
            .size(56.0, 56.0)
            .radius(28.0)
            .fill(Color::BLACK.alpha(0.55))
            .border(2.0, Color::WHITE.alpha(0.9))
            .center()
            .child(crate::sidebar::loader_with(media.reduced_motion(), "video-loading", 22.0, Some(Color::WHITE), t).label("Loading video"))
    };
    let note = || col().key("video-status").px(14.0).py(8.0).radius(t.kit.radius.lg).max_w(340.0).fill(Color::BLACK.alpha(0.7));
    match &v.phase {
        Phase::Fetching => p = p.child(loading_circle("video-status")),
        Phase::Failed(why) => {
            let why = if t.streamer { "Video playback failed. Details hidden in streamer mode." } else { why.as_str() };
            // The reason can be longer than the tile. Keep Copy in reach
            // beside the scrolling text, clear of the inline control strip.
            let k = rune_theme_opencode::kit(true);
            let copy = crate::notice::copy_button(why, &v.error_copy, |s| s.ui.layers.video_player.as_mut().map(|v| &mut v.error_copy))
                .label("Copy video error").help("Copy video error")
                .build(k).key("video-copy-error");
            let words = col().key("video-error-scroll").grow(1.0).shrink().min_w(0.0).min_h(0.0).scroll(rune::ScrollSpec { stick_bottom: false })
                .child(text(why).font(look::NOTE).color(k.c.danger.icon).wrap().w_full());
            let error = row().w_full().min_h(0.0).shrink().gap(8.0).child(words).child(chrome::keeps_focus(copy));
            p = p.child(col().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).center().child(note().w_full().min_h(0.0).shrink().child(error)));
        }
        Phase::Ready(_player) => {
            #[cfg(target_arch = "wasm32")]
            let has_frame = v.shown.pictured || _player.pixels().is_some();
            #[cfg(not(target_arch = "wasm32"))]
            let has_frame = v.shown.pictured;
            if !has_frame {
                p = p.child(loading_circle("video-starting"));
            }
            let label = if v.shown.playing { "Pause" } else { "Play" };
            p = playback_surface(p.role("button").label(label), v, t);
        }
    }
    p
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn audio_controls(v: &VideoPlayer, width: f32, volume: f32, t: &Look) -> El {
    control_strip(v, false, volume, t, None, width < 460.0)
}

#[cfg(any(feature = "calls", target_arch = "wasm32"))]
pub fn controls(v: &VideoPlayer, width: f32, volume: f32, t: &Look) -> El {
    #[cfg(target_arch = "wasm32")]
    {
        let narrow = width < 520.0;
        let actions = video_actions(None, v, false, narrow, t);
        control_strip(v, false, volume, t, Some(actions), narrow)
    }
    #[cfg(feature = "calls")]
    control_strip(v, false, volume, t, None, width < 460.0)
}

fn speed_picker(v: &VideoPlayer, k: &rune_kit::Kit, floating: &mut Vec<El>) -> El {
    rune_kit::Select::new("video-rate", &PlaybackSpeed::ALL.map(PlaybackSpeed::label))
        .label("Playback speed").help("Playback speed")
        .current(Some(v.speed.label())).open(v.speed_menu)
        .control_size(ControlSize::Large).placement(rune_kit::Placement::TopEnd)
        .menu_width(112.0).max_height(300.0)
        .press_on_return(true).popup_autofocus(true).key_repeat(false)
        .on_toggle(|s: &mut Teams| {
            if let Some(v) = s.ui.layers.video_player.as_mut() {
                v.speed_menu = !v.speed_menu;
            }
        })
        .on_close(|s: &mut Teams| {
            if let Some(v) = s.ui.layers.video_player.as_mut() {
                v.speed_menu = false;
            }
        })
        .on_choose(|s: &mut Teams, label, _| {
            if let Some(rate) = PlaybackSpeed::ALL.into_iter().find(|rate| rate.label() == label) {
                s.choose_video_speed(rate);
            }
        })
        .build(k, floating).w(76.0).center()
}

/// The inline strip sits on a dark bar, even in a light window.
fn control_strip(v: &VideoPlayer, compact: bool, volume: f32, t: &Look, actions: Option<El>, narrow: bool) -> El {
    let shown = v.controls_state();
    let k = if compact { rune_theme_opencode::kit(true) } else { &t.kit };
    let button = |key: &str, glyph: &'static rune::Icon, tip: &str| {
        let size = if compact || narrow { ControlSize::Large } else { ControlSize::ExtraLarge };
        chrome::keeps_focus(IconButton::new(glyph).variant(IconButtonVariant::Ghost).control_size(size).label(tip).help(tip).build(k).key(key))
    };
    let silent = shown.muted || volume <= 0.0;
    let at = if shown.ended { shown.duration_ms } else { shown.position_ms };
    let time = format!("{} / {}", clock(at), clock(shown.duration_ms));
    let size = if compact { ControlSize::Small } else { ControlSize::Regular };
    let scrub = Slider::new("video-scrub", shown.fraction())
        .label("Position").hide_label().value_text(time.clone())
        .knobless().fill().control_size(size)
        .disabled(shown.duration_ms == 0)
        .on_change(|s: &mut Teams, value, done| {
            if let Some(player) = s.ui.layers.video_player.as_mut() {
                player.scrub_ms = (!done).then(|| (player.shown.duration_ms as f64 * f64::from(value)).round() as u64);
                if done {
                    s.seek_video(value);
                }
            }
        })
        .on_cancel(|s: &mut Teams| {
            if let Some(player) = s.ui.layers.video_player.as_mut() {
                player.scrub_ms = None;
            }
        })
        .build(k).cursor(if shown.duration_ms == 0 { Cursor::Default } else { Cursor::Pointer });
    let level = if shown.muted { 0.0 } else { volume.clamp(0.0, 1.0) };
    let loudness = Slider::new("video-volume", level)
        .label("Volume").hide_label().value_text(format!("{:.0}%", level * 100.0))
        .knobless().width(if compact { 60.0 } else if narrow { 48.0 } else { 90.0 }).control_size(size)
        .on_change(|s: &mut Teams, value, _| s.set_video_volume(value))
        .build(k).cursor(Cursor::Pointer);
    let playing = button("video-play", if shown.playing { &icons::PAUSE } else { &icons::PLAY }, if shown.playing { "Pause" } else { "Play" }).on_press(|s: &mut Teams| s.toggle_video());
    let mute = button("video-mute", if silent { &icons::VOLUME_X } else { &icons::VOLUME_2 }, if silent { "Unmute" } else { "Mute" }).on_press(|s: &mut Teams| s.toggle_video_mute());
    let mut strip = row()
        .w_full()
        .px(if compact || narrow { 6.0 } else { 12.0 })
        .h(if compact { INLINE_CONTROLS_H } else { 48.0 })
        .items_center()
        .gap(if compact || narrow { 4.0 } else { 10.0 })
        .child(playing);
    let time = text(time).key("video-time").font(if compact || narrow { look::META } else { look::LABEL.features("'tnum' 1") }).color(k.c.text_muted).truncate();
    let mut track = col().grow(1.0).min_w(0.0);
    let mut bar = col().key("video-controls").w_full();
    if narrow {
        bar = bar.child(row().w_full().px(12.0).gap(8.0).items_center().child(time).child(col().grow(1.0).min_w(0.0).child(scrub)));
    } else {
        strip = strip.child(time);
        track = track.child(scrub);
    }
    strip = strip.child(track).child(mute).child(loudness);
    let mut floating = Vec::new();
    if !compact && matches!(v.phase, Phase::Ready(_)) {
        strip = strip.child(speed_picker(v, k, &mut floating));
    }
    if compact {
        strip = strip.child(button("video-expand", &icons::MAXIMIZE_2, "Open over the chat").on_press(|s: &mut Teams| s.expand_video()));
    }
    bar.child(strip.children(actions)).children(floating)
}

/// A time as the player shows it: "m:ss", or "h:mm:ss" from an hour.
pub fn clock(ms: u64) -> String {
    let s = ms / 1000;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, (s % 3600) / 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

/// File actions share the transport bar and never take Space from playback.
fn video_actions(s: Option<&Teams>, v: &VideoPlayer, window_full: bool, narrow: bool, t: &Look) -> El {
    let k = &t.kit;
    let button = |key: &str, glyph, label: &str| {
        chrome::keeps_focus(IconButton::new(glyph).variant(IconButtonVariant::Ghost)
            .control_size(if narrow { ControlSize::Large } else { ControlSize::ExtraLarge }).label(label).help(label).build(k).key(key))
    };
    let mut actions = row().key("video-actions").items_center().gap(2.0);
    if let super::Source::Share { url, .. } = &v.source {
        let open = url.clone();
        let file = FileCard { name: v.title.clone(), ext: String::new(), url: url.clone() };
        let download = match s.filter(|s| s.is_downloading(&crate::downloads::shared_key(url))) {
            Some(s) => chrome::keeps_focus(chrome::busy_icon(s, t, "video-dl", "video-dl-loading", (if narrow { 28.0 } else { 32.0 }, 15.0), "Downloading", None)),
            None => button("video-dl", &icons::DOWNLOAD, "Download").on_press(move |s: &mut Teams| s.download_shared_file(&file)),
        };
        actions = actions
            .child(button("video-open", &icons::GLOBE, "Open in browser").on_press(move |_: &mut Teams, tx: &mut Tx| {
                if let Err(e) = tx.open_url(&open) {
                    log::warn!("a video's link didn't open: {e}");
                }
            }))
            .child(download);
    }
    let (glyph, label) = match v.presentation {
        Presentation::FullScreen { .. } => (&icons::MINIMIZE_2, "Exit full screen"),
        _ => (&icons::MAXIMIZE_2, "Full screen"),
    };
    actions.child(button("video-fullscreen", glyph, label)
        .on_press(move |s: &mut Teams, tx: &mut Tx| s.toggle_video_full_screen(window_full, tx)))
}

pub fn layer_view(s: &Teams, size: [f32; 2], window_full: bool) -> Option<El> {
    let v = s.ui.layers.video_player.as_ref().filter(|v| !v.inline())?;
    let t = Look::current();
    let full = matches!(v.presentation, Presentation::FullScreen { .. });
    let picture = col().key("video-picture").w_full().min_h(0.0).fill(Color::BLACK)
        .child(picture(v, &s.m.read().media, &t));
    let volume = s.m.read().prefs.video_volume;
    let narrow = size[0] < 620.0;
    let actions = video_actions(Some(s), v, window_full, narrow, &t);
    let controls = control_strip(v, false, volume, &t, Some(actions), narrow);
    if full {
        return Some(col().key("video-fullscreen-panel").role("dialog").label(t.shown(&v.title))
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).fill(t.raised)
            .modal_tx(false, |s: &mut Teams, tx: &mut Tx| s.toggle_video_full_screen(false, tx))
            .on_key(|s: &mut Teams, ev: &rune::KeyEvent, _: &mut Tx| is_space(ev) && s.video_key())
            .child(picture.grow(1.0)).child(controls));
    }
    let panel = col().key("video-panel").w_full()
        .max_h((size[1] - 2.0 * anomaly_rune_ui::MODAL.margin - 50.0).max(0.0))
        .child(picture.h(OVER_H).shrink()).child(controls);
    Some(Dialog::private_title("video", &v.title, &t, Teams::dismiss_top_layer)
        .width(960.0).keys(|s: &mut Teams, ev: &rune::KeyEvent| is_space(ev) && s.video_key())
        .child(panel).build(&t))
}

/// Space with no modifier that would make it a shortcut.
fn is_space(ev: &rune::KeyEvent) -> bool {
    matches!(&ev.key, rune::Key::Text(t) if t == " ") && !ev.mods.ctrl && !ev.mods.cmd && !ev.mods.alt
}

#[cfg(test)]
mod tests {
    use super::clock;

    #[test]
    fn times_read_as_the_player_shows_them() {
        assert_eq!(clock(0), "0:00");
        assert_eq!(clock(65_400), "1:05");
        assert_eq!(clock(3_725_000), "1:02:05");
    }
}
