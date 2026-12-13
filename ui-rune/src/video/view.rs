//! A video's views, as the GPUI app's: the card of a video file in a
//! message (its tile, or the video playing in it), the panel over the
//! window, and the controls both draw.

use rune::{Color, El, SurfaceFit, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, CopyButton, IconButton, IconButtonVariant, Slider};
use teams_core::util::FileCard;

use super::{CardState, Phase, Shown, VideoPlayer};
use crate::chrome::{self, Dialog};
use crate::icons;
use crate::look::{self, Look};
use crate::media::{Media, Pic};
use crate::state::{Pane, Teams};

/// The tile's size in a card, the GPUI app's.
const TILE: (f32, f32) = (376.0, 212.0);
/// A video's card: its width where the pane has room, and its padding.
const CARD_W: f32 = 400.0;
const CARD_PAD: f32 = 10.0;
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
    let kind = match &state {
        CardState::Fetching => "Fetching the video…".to_owned(),
        _ if file.ext.is_empty() => "File".to_owned(),
        _ => file.ext.to_uppercase(),
    };
    let k = &t.kit;
    let saved = file.clone();
    // Kept from the keyboard: Space after a press on it plays the video
    // rather than saving it again.
    let download = IconButton::new(&icons::DOWNLOAD)
        .variant(IconButtonVariant::GhostMuted)
        .label("Save to Downloads")
        .help("Save to Downloads")
        .on_press(move |s: &mut Teams| s.download_shared_file(&saved))
        .build(k)
        .key(format!("file-dl-{msg}-{n}"));
    let download = chrome::keeps_focus(download);
    let header = row()
        .w_full()
        .gap(10.0)
        .items_center()
        .child(icon(&icons::FILE, 22.0).color(t.accent_text))
        .child(col().grow(1.0).shrink().min_w(0.0).child(text(&file.name).font(look::LABEL_STRONG).color(t.text).truncate()).child(text(kind).font(look::META).color(t.tertiary)))
        .child(download);
    let poster = s.m.read().media.picture(&Pic::VideoPoster(file.url.clone()));
    let preview = match &state {
        CardState::Fetching | CardState::Failed(_) | CardState::Playing(_) => {
            s.ui.layers.video_player.as_ref().map(|v| inline(v, &s.m.read().media, s.m.read().prefs.video_volume, size, t))
        }
        CardState::Tile | CardState::Over => None,
    };
    let preview = preview.unwrap_or_else(|| tile(poster.as_ref().map(|p| p.pixels()), size));
    let played = file.clone();
    let msg_id = msg.to_owned();
    // Lit under the pointer and pressed as the kit's rows are.
    k.interactive(col().key(format!("file-{msg}-{n}")).mt(6.0).w(card_w).gap(8.0).px(CARD_PAD).py(8.0).radius(k.radius.lg).fill(t.raised).border(1.0, k.c.border_muted))
        .child(header)
        .child(preview)
        .on_press(move |s: &mut Teams| {
            if !s.ui.layers.video_player.as_ref().is_some_and(|v| v.plays(&played.url) && !matches!(v.phase, Phase::Failed(_))) {
                s.open_video(pane, &msg_id, &played, true);
            }
        })
}

/// The tile of a video not playing: its poster when there is one, under a
/// round play mark.
fn tile(poster: Option<&rune::Pixels>, size: (f32, f32)) -> El {
    let mut t = col().key("video-tile").size(size.0, size.1).radius(6.0).clip_rounded(6.0).fill(Color::BLACK).center();
    // A play mark over the picture, whatever the theme: white on a dark wash.
    if let Some(p) = poster {
        t = t.child(el().role("image").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).pixels_fit(p, SurfaceFit::Fit));
    }
    let mark = col()
        .size(56.0, 56.0)
        .radius(28.0)
        .fill(Color::BLACK.alpha(0.55))
        .border(2.0, Color::WHITE.alpha(0.9))
        .center()
        .child(icon(&icons::PLAY, 22.0).color(Color::WHITE));
    t.child(col().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).center().child(mark))
}

/// The video playing in its card: the picture at the tile's size (the
/// poster, faded, until a picture comes), a press on it playing or
/// pausing, the compact controls along its foot, their slider at the
/// `volume` the player plays at. The controls are there from the start,
/// at nothing of nothing while the file is on its way, as the GPUI app's
/// are: the strip coming with the first picture moved what lay over it.
fn inline(v: &VideoPlayer, media: &Media, volume: f32, size: (f32, f32), t: &Look) -> El {
    let picture = picture(v, media, t).key("inline-video-picture").on_press(|s: &mut Teams| s.toggle_video());
    let bar = col()
        .pin(Some(0.0), None, Some(0.0), Some(0.0))
        // Keep the dark kit’s track and time legible over bright frames.
        .fill(Color::BLACK.alpha(0.85))
        // A press on the strip is its own, not the picture's.
        .on_press(|_: &mut Teams| {}).cursor(rune::Cursor::Default)
        .child(controls(v.controls_state(), true, volume, t));
    col().key("inline-video").size(size.0, size.1).radius(6.0).clip_rounded(6.0).fill(Color::BLACK).child(picture).child(bar)
}

/// The picture filling what holds it: the surface once a picture came,
/// else the poster faded; what is on its way or failed over it.
fn picture(v: &VideoPlayer, media: &Media, t: &Look) -> El {
    let mut p = col().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).center();
    match v.poster.as_ref().and_then(|pic| media.picture(pic)) {
        Some(poster) if !v.shown.pictured => p = p.child(el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).opacity(0.6).pixels_fit(poster.pixels(), SurfaceFit::Fit)),
        _ => {}
    }
    if v.shown.pictured {
        p = p.child(el().key("video-surface").role("image").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).native_surface(&v.surface, SurfaceFit::Fit));
    }
    let note = || col().key("video-status").px(14.0).py(8.0).radius(t.kit.radius.lg).max_w(340.0).fill(Color::BLACK.alpha(0.7));
    match &v.phase {
        Phase::Fetching => p = p.child(note().child(text("Fetching the video…").font(look::NOTE).color(Color::WHITE).wrap())),
        Phase::Failed(why) => {
            // The reason can be longer than the tile. Keep Copy in reach
            // beside the scrolling text, clear of the inline control strip.
            let k = rune_theme_opencode::kit(true);
            let copy = CopyButton::new(why).label("Copy video error").help("Copy video error").control_size(ControlSize::Small)
                .build(k).key("video-copy-error");
            let words = col().key("video-error-scroll").grow(1.0).shrink().min_w(0.0).min_h(0.0).scroll(rune::ScrollSpec { stick_bottom: false })
                .child(text(why).font(look::NOTE).color(k.c.danger.icon).wrap().w_full());
            let error = row().w_full().min_h(0.0).shrink().gap(8.0).child(words).child(chrome::keeps_focus(copy));
            let bottom = if v.inline { INLINE_CONTROLS_H } else { 0.0 };
            p = p.child(col().pin(Some(0.0), Some(0.0), Some(0.0), Some(bottom)).center().child(note().w_full().min_h(0.0).shrink().child(error)));
        }
        Phase::Ready(_) => {}
    }
    p
}

/// The inline strip always sits over darkened video, even in a light window.
pub fn controls(shown: Shown, compact: bool, volume: f32, t: &Look) -> El {
    let k = if compact { rune_theme_opencode::kit(true) } else { &t.kit };
    let button = |key: &str, glyph: &'static rune::Icon, tip: &str| {
        let size = if compact { ControlSize::Large } else { ControlSize::ExtraLarge };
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
        .build(k);
    let level = if shown.muted { 0.0 } else { volume.clamp(0.0, 1.0) };
    let loudness = Slider::new("video-volume", level)
        .label("Volume").hide_label().value_text(format!("{:.0}%", level * 100.0))
        .knobless().width(if compact { 60.0 } else { 90.0 }).control_size(size)
        .on_change(|s: &mut Teams, value, _| s.set_video_volume(value))
        .build(k);
    let playing = button("video-play", if shown.playing { &icons::PAUSE } else { &icons::PLAY }, if shown.playing { "Pause" } else { "Play" }).on_press(|s: &mut Teams| s.toggle_video());
    let mute = button("video-mute", if silent { &icons::VOLUME_X } else { &icons::VOLUME_2 }, if silent { "Unmute" } else { "Mute" }).on_press(|s: &mut Teams| s.toggle_video_mute());
    let mut strip = row()
        .key("video-controls")
        .w_full()
        .px(if compact { 6.0 } else { 12.0 })
        .h(if compact { INLINE_CONTROLS_H } else { 48.0 })
        .items_center()
        .gap(if compact { 4.0 } else { 10.0 })
        .child(playing)
        .child(text(time).key("video-time").font(if compact { look::META } else { look::LABEL.features("'tnum' 1") }).color(k.c.text_muted))
        .child(col().grow(1.0).min_w(0.0).child(scrub))
        .child(mute)
        .child(loudness);
    if compact {
        strip = strip.child(button("video-expand", &icons::MAXIMIZE_2, "Open over the chat").on_press(|s: &mut Teams| s.expand_video()));
    }
    strip
}

/// A time as the player shows it: "m:ss", or "h:mm:ss" from an hour.
pub fn clock(ms: u64) -> String {
    let s = ms / 1000;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, (s % 3600) / 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

/// The video over the window (the GPUI app's `render_video_player`): a
/// `chrome::Dialog` with its title (Escape, its Close and a press beside
/// it close it, the topmost layer first), Open in browser and Download as
/// kit Buttons over the picture (the dialog has no header slots, G14),
/// the controls under it; Space plays and pauses.
pub fn layer_view(s: &Teams, height: f32) -> Option<El> {
    let v = s.ui.layers.video_player.as_ref().filter(|v| !v.inline)?;
    let t = Look::current();
    let k = &t.kit;
    let url = match &v.source {
        super::Source::Share { url, .. } => Some(url.clone()),
        super::Source::Recording(_) => None,
    };
    let mut actions = row().key("video-actions").w_full().px(16.0).pb(12.0).gap(8.0).items_center();
    if let Some(url) = url {
        let open = url.clone();
        let file = FileCard { name: v.title.clone(), ext: String::new(), url };
        let button = |label: &str, glyph: &'static rune::Icon| Button::new(label).icon(glyph).variant(ButtonVariant::Neutral);
        // Kept from the keyboard, as the player's own buttons: Space plays
        // and pauses whatever was pressed last.
        let open = button("Open in browser", &icons::VIDEO).on_press(move |_: &mut Teams, tx: &mut rune::Tx| {
            if let Err(e) = tx.open_url(&open) {
                log::warn!("a video's link didn't open: {e}");
            }
        });
        let download = button("Download", &icons::DOWNLOAD).on_press(move |s: &mut Teams| s.download_shared_file(&file));
        actions = actions.child(chrome::keeps_focus(open.build(k).key("video-open"))).child(chrome::keeps_focus(download.build(k).key("video-dl")));
    }
    // Leave the dialog header and margins outside the panel. Only the
    // picture shrinks, keeping the actions and playback controls in reach.
    let picture = col().key("video-picture").w_full().h(OVER_H).shrink().min_h(0.0)
        .fill(Color::BLACK).child(picture(v, &s.m.read().media, &t)).on_press(|s: &mut Teams| s.toggle_video()).cursor(rune::Cursor::Default);
    let panel = col()
        .key("video-panel")
        .w_full()
        .max_h((height - 32.0 - 50.0).max(0.0))
        .child(actions)
        .child(picture)
        .child(controls(v.controls_state(), false, s.m.read().prefs.video_volume, &t));
    // The dialog's Close takes the keyboard as it opens (rune focuses a
    // modal's first control), and Space would press it: Space anywhere in
    // the dialog plays or pauses, as the GPUI app's player has it.
    let dialog = Dialog::new("video", v.title.clone(), Teams::dismiss_top_layer).width(960.0).keys(|s: &mut Teams, ev: &rune::KeyEvent| is_space(ev) && s.video_key());
    Some(dialog.child(panel).build(&t))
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
