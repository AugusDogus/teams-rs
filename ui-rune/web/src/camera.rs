//! Use one local camera for Settings, pre-join, the camera menu and our
//! tile. Rune streams the pixels directly, without rebuilding the chat UI.
use crate::{Teams, call::controls::CallPopover};
use rune::{AppHandle, Pixels};
use teams_model::call::Background;
use wasm_bindgen::prelude::*;

#[wasm_bindgen(module = "/browser.js")]
extern "C" {
    #[derive(Clone)]
    pub type Camera;
    #[wasm_bindgen(constructor)]
    fn new(frame: JsValue, report: JsValue) -> Camera;
    #[wasm_bindgen(method)]
    fn start(this: &Camera);
    #[wasm_bindgen(method)]
    fn effect(this: &Camera, mode: &str, image: &[u8]);
    #[wasm_bindgen(method)]
    pub fn stop(this: &Camera);
}

pub fn connect(app: AppHandle<Teams>, pixels: Pixels) -> Camera {
    let output = pixels.clone();
    let window = app.clone();
    let frame = Closure::<dyn Fn(u32, u32, Vec<u8>)>::new(move |w, h, bytes| {
        let first = output.size().0 == 1;
        output.set(w, h, bytes);
        if first {
            // Replace the waiting label. Subsequent frames update Pixels in place.
            window.update(|_, _| {});
        }
    });
    let report = Closure::<dyn Fn(String, bool)>::new(move |message: String, stopped: bool| {
        if stopped {
            pixels.set(1, 1, vec![0; 4]);
        }
        app.update(move |s, _| {
            if stopped {
                s.stop_settings_camera();
                if s.m.read().call.prejoin.as_ref().is_some_and(|p| p.camera_on) {
                    s.prejoin_toggle_camera();
                }
                if s.m.read().call.call.as_ref().is_some_and(|c| c.camera) {
                    s.toggle_camera();
                }
                if matches!(s.m.read().call.ui.popover, Some(CallPopover::Camera(_))) {
                    s.close_call_popover();
                }
            } else {
                s.set_camera_background(Background::Off);
            }
            s.notify(message);
        });
    });
    Camera::new(frame.into_js_value(), report.into_js_value())
}

pub fn sync(s: &Teams, camera: &Camera, last: &mut Option<Background>) {
    let m = s.m.read();
    let enabled = s.settings_camera_on()
        || m.call.prejoin.as_ref().is_some_and(|p| p.camera_on)
        || m.call.call.as_ref().is_some_and(|c| c.camera)
        || matches!(m.call.ui.popover, Some(CallPopover::Camera(Some(_))));
    if !enabled {
        if last.take().is_some() {
            camera.stop();
            s.ui.web.camera.set(1, 1, vec![0; 4]);
        }
        return;
    }
    let background = &m.prefs.camera_background;
    if last.as_ref() == Some(background) {
        return;
    }
    if last.is_none() {
        camera.start();
    }
    match background {
        Background::Off => camera.effect("off", &[]),
        Background::Blur => camera.effect("blur", &[]),
        Background::Image(path) => {
            if let Some(bytes) = s.ui.web.backgrounds.get(path) {
                camera.effect("image", bytes);
            }
        }
    }
    *last = Some(background.clone());
}

impl Teams {
    pub(crate) fn camera_frame(&self) -> Option<rune::El> {
        let pixels = &self.ui.web.camera;
        (pixels.size().0 > 1).then(|| rune::el().w_full().h_full().pixels_fit(pixels, rune::SurfaceFit::Fill))
    }
}

impl Teams {
    /// Share only a bundled slide, never the visitor's screen.
    pub(crate) fn sync_sample_slide(&mut self) {
        if self.ui.web.slide.is_some() {
            return;
        }
        match image::load_from_memory(include_bytes!("../review-slide.png")) {
            Ok(image) => {
                let rgba = image.into_rgba8();
                self.ui.web.slide = Some(Pixels::from_rgba(rgba.width(), rgba.height(), rgba.into_raw()));
            }
            Err(_) => {
                if let Some(call) = self.m.write().call.call.as_mut() {
                    call.sharing = false;
                    call.link.set_screen_share(false);
                }
                self.notify("The sample slide couldn’t load. Try reloading the demo.");
            }
        }
    }
}
