//! Local WebM playback behind the same controls as the desktop decoder.
use std::time::Duration;

use crate::video::{Playback, Source, VideoPlayer};
use crate::Teams;
use rune::Pixels;
use teams_model::call::PlaybackSpeed;
use wasm_bindgen::prelude::*;

#[wasm_bindgen(module = "/browser.js")]
extern "C" {
    type Sample;
    #[wasm_bindgen(constructor)]
    fn new(bytes: &[u8], frame: JsValue, wake: JsValue) -> Sample;
    #[wasm_bindgen(method)]
    fn play(this: &Sample);
    #[wasm_bindgen(method)]
    fn pause(this: &Sample);
    #[wasm_bindgen(method)]
    fn seek(this: &Sample, seconds: f64);
    #[wasm_bindgen(method)]
    fn rate(this: &Sample, value: f64);
    #[wasm_bindgen(method)]
    fn mute(this: &Sample, value: bool);
    #[wasm_bindgen(method)]
    fn volume(this: &Sample, value: f32);
    #[wasm_bindgen(method)]
    fn position(this: &Sample) -> f64;
    #[wasm_bindgen(method)]
    fn duration(this: &Sample) -> f64;
    #[wasm_bindgen(method)]
    fn playing(this: &Sample) -> bool;
    #[wasm_bindgen(method)]
    fn ended(this: &Sample) -> bool;
    #[wasm_bindgen(method)]
    fn muted(this: &Sample) -> bool;
    #[wasm_bindgen(method)]
    fn error(this: &Sample) -> bool;
    #[wasm_bindgen(method)]
    fn close(this: &Sample);
}

struct Player {
    clip: Sample,
    pixels: Pixels,
}

impl Drop for Player {
    fn drop(&mut self) {
        self.clip.close();
    }
}

impl Playback for Player {
    fn pixels(&self) -> Option<&Pixels> { Some(&self.pixels) }
    fn position(&self) -> Duration { Duration::try_from_secs_f64(self.clip.position()).unwrap_or_default() }
    fn duration(&self) -> Duration { Duration::try_from_secs_f64(self.clip.duration()).unwrap_or_default() }
    fn is_playing(&self) -> bool { self.clip.playing() }
    fn has_ended(&self) -> bool { self.clip.ended() }
    fn is_muted(&self) -> bool { self.clip.muted() }
    fn error(&self) -> Option<String> {
        self.clip.error().then(|| "Couldn’t play the sample. Try a browser with WebM playback.".into())
    }
    fn play(&mut self) { self.clip.play(); }
    fn pause(&mut self) { self.clip.pause(); }
    fn seek(&mut self, to: Duration) { self.clip.seek(to.as_secs_f64()); }
    fn set_speed(&mut self, speed: PlaybackSpeed) { self.clip.rate(f64::from(speed as u8) / 4.0); }
    fn set_muted(&mut self, muted: bool) { self.clip.mute(muted); }
    fn set_volume(&mut self, volume: f32) { self.clip.volume(volume); }
}

impl Teams {
    pub(crate) fn sample_meeting(&mut self) {
        let source = Source::Recording("design-review".into());
        if self.ui.layers.video_player.as_ref().is_some_and(|v| v.source == source) {
            return;
        }
        let Some(app) = self.ui.web.app.clone() else { return };
        let slot = VideoPlayer::new(source.clone(), "Design review".into(), None, true);
        let pixels = Pixels::from_rgba(1, 1, vec![0; 4]);
        let output = pixels.clone();
        let frame = Closure::<dyn Fn(u32, u32, Vec<u8>)>::new(move |w, h, bytes| output.set(w, h, bytes));
        let wake = Closure::<dyn Fn()>::new(move || app.update(|_, _| {}));
        let clip = Sample::new(include_bytes!("../review.webm"), frame.into_js_value(), wake.into_js_value());
        self.ui.layers.video_player = Some(slot);
        self.video_ready(&source, Ok(Box::new(Player { clip, pixels })));
    }
}
