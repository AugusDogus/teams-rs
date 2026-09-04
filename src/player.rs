//! A video player for shared files, on GStreamer's playbin: it demuxes,
//! decodes, keeps sound and picture in step, seeks and plays the sound
//! through the system's audio output; an appsink hands us each picture
//! as BGRA for the UI. Nothing runs on a thread of ours: the UI polls.

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result};
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use gstreamer_video as gst_video;

use crate::call::media::VideoFrame;

struct Shared {
    frame: Mutex<Option<VideoFrame>>,
    seq: AtomicU64,
}

/// A file being played. Dropping it stops playback.
pub struct Player {
    playbin: gst::Element,
    shared: Arc<Shared>,
    ended: bool,
    error: Option<String>,
}

impl Player {
    /// Start playing the file at `path` at once.
    pub fn open(path: &Path) -> Result<Self> {
        gst::init().context("gstreamer init")?;
        let uri = gst::glib::filename_to_uri(path, None).context("file uri")?;
        let playbin = gst::ElementFactory::make("playbin3").property("uri", uri.as_str()).build().context("playbin3")?;
        let appsink = gst_app::AppSink::builder()
            .caps(&gst_video::VideoCapsBuilder::new().format(gst_video::VideoFormat::Bgra).build())
            .max_buffers(2)
            .drop(true)
            .sync(true)
            .build();
        let shared = Arc::new(Shared { frame: Mutex::new(None), seq: AtomicU64::new(0) });
        let sink_shared = shared.clone();
        appsink.set_callbacks(
            gst_app::AppSinkCallbacks::builder()
                .new_sample(move |sink| {
                    let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                    let (Some(buffer), Some(caps)) = (sample.buffer(), sample.caps()) else { return Ok(gst::FlowSuccess::Ok) };
                    let Ok(info) = gst_video::VideoInfo::from_caps(caps) else { return Ok(gst::FlowSuccess::Ok) };
                    let Ok(map) = buffer.map_readable() else { return Ok(gst::FlowSuccess::Ok) };
                    let (w, h) = (info.width(), info.height());
                    let stride = info.stride()[0] as usize;
                    let row = (w * 4) as usize;
                    let data = map.as_slice();
                    let mut pixels = Vec::with_capacity(row * h as usize);
                    for y in 0..h as usize {
                        let Some(line) = data.get(y * stride..y * stride + row) else { break };
                        pixels.extend_from_slice(line);
                    }
                    let seq = sink_shared.seq.fetch_add(1, Ordering::Relaxed) + 1;
                    if let Ok(mut frame) = sink_shared.frame.lock() {
                        *frame = Some(VideoFrame { width: w, height: h, bgra: Arc::new(pixels), seq });
                    }
                    Ok(gst::FlowSuccess::Ok)
                })
                .build(),
        );
        playbin.set_property("video-sink", &appsink);
        playbin.set_state(gst::State::Playing).context("starting playback")?;
        Ok(Self { playbin, shared, ended: false, error: None })
    }

    /// Take in what the pipeline has to say (the end, an error); call it
    /// on every UI tick.
    pub fn poll(&mut self) {
        let Some(bus) = self.playbin.bus() else { return };
        while let Some(msg) = bus.pop() {
            match msg.view() {
                gst::MessageView::Eos(_) => self.ended = true,
                gst::MessageView::Error(e) => {
                    self.error = Some(format!("{} ({})", e.error(), e.debug().unwrap_or_default()));
                    log::warn!("video player: {}", self.error.as_deref().unwrap_or(""));
                }
                _ => {}
            }
        }
    }

    pub fn latest_frame(&self) -> Option<VideoFrame> {
        self.shared.frame.lock().ok()?.clone()
    }

    pub fn position(&self) -> Duration {
        self.playbin.query_position::<gst::ClockTime>().map(|t| Duration::from_nanos(t.nseconds())).unwrap_or_default()
    }

    pub fn duration(&self) -> Duration {
        self.playbin.query_duration::<gst::ClockTime>().map(|t| Duration::from_nanos(t.nseconds())).unwrap_or_default()
    }

    pub fn is_playing(&self) -> bool {
        !self.ended && self.playbin.current_state() == gst::State::Playing
    }

    pub fn has_ended(&self) -> bool {
        self.ended
    }

    pub fn is_muted(&self) -> bool {
        self.playbin.property::<bool>("mute")
    }

    pub fn error(&self) -> Option<String> {
        self.error.clone()
    }

    pub fn play(&mut self) {
        if self.ended {
            self.seek(Duration::ZERO);
        }
        let _ = self.playbin.set_state(gst::State::Playing);
    }

    pub fn pause(&self) {
        let _ = self.playbin.set_state(gst::State::Paused);
    }

    pub fn toggle(&mut self) {
        if self.is_playing() {
            self.pause();
        } else {
            self.play();
        }
    }

    pub fn seek(&mut self, to: Duration) {
        let ok = self
            .playbin
            .seek_simple(gst::SeekFlags::FLUSH | gst::SeekFlags::KEY_UNIT, gst::ClockTime::from_nseconds(to.as_nanos() as u64))
            .is_ok();
        if ok {
            self.ended = false;
        }
    }

    pub fn set_muted(&self, muted: bool) {
        self.playbin.set_property("mute", muted);
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.playbin.set_state(gst::State::Null);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    /// Against a real file when one is around (see the dev notes): frames
    /// decode, time advances, a seek lands.
    #[test]
    fn plays_a_local_fixture() {
        let path = std::path::PathBuf::from("/tmp/probe-video.mp4");
        if !path.exists() {
            return;
        }
        let mut player = Player::open(&path).expect("opens");
        // Quiet: this is a check of the pictures, not a listen.
        player.set_muted(true);
        let started = Instant::now();
        while player.latest_frame().is_none() && started.elapsed() < Duration::from_secs(5) {
            player.poll();
            if let Some(e) = player.error() {
                panic!("player: {e}");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let frame = player.latest_frame().expect("a frame");
        assert!(frame.width > 0 && frame.height > 0);
        std::thread::sleep(Duration::from_millis(1200));
        player.poll();
        assert!(player.duration() > Duration::from_secs(1), "{:?}", player.duration());
        let seq = player.latest_frame().map(|f| f.seq).unwrap_or(0);
        assert!(seq > 15, "only {seq} frames in a second");
        assert!(player.position() >= Duration::from_millis(600), "{:?}", player.position());
        player.seek(Duration::from_millis(100));
        std::thread::sleep(Duration::from_millis(400));
        player.poll();
        assert!(player.position() < Duration::from_millis(900), "{:?}", player.position());
        assert!(player.error().is_none());
    }
}
