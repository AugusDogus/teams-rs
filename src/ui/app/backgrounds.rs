//! Setting the camera's background up: the first time a blur or picture is
//! picked, the matting's weights (and on an NVIDIA card the TensorRT for RTX
//! runtime) have to be fetched, each under its own licence, so a dialog
//! names them, their sizes and terms, and downloads them on acceptance.
//!
//! And the choices themselves, as the official client and every other
//! meeting app lay them out: a gallery of tiles (none, blur, each picture
//! added, and one that adds another). A picture added is copied into the
//! app's own folder, so it stays to be picked again whatever becomes of
//! the file it came from, until its tile's cross takes it away.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use anyhow::Context as _;
use gpui::{div, px, AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, StyledImage as _};

use super::overlay::{Layer, Overlay};
use super::AppRoot;
use crate::call::background::{packs_root, Background, Plan};
use crate::theme::Theme;
use crate::ui::icons::icon;

#[derive(Clone)]
pub(super) enum SetupPhase {
    /// The packs named, waiting for the user's word.
    Offer,
    Downloading,
    Failed(String),
}

/// The dialog's state.
#[derive(Clone)]
pub(super) struct MattingSetup {
    pub(super) plan: Plan,
    /// The background to put on once the packs are in.
    pub(super) pending: Background,
    pub(super) phase: SetupPhase,
    /// Bytes done and the total, from the download thread.
    progress: Arc<Mutex<(u64, u64)>>,
    cancel: Arc<AtomicBool>,
}

/// Whether a fetch thread is running: a second isn't started over it (a
/// cancelled one may still be finishing its current read).
static FETCHING: AtomicBool = AtomicBool::new(false);

fn megabytes(bytes: u64) -> String {
    format!("{} MB", (bytes + (1 << 19)) >> 20)
}

/// Where the pictures added as camera backgrounds are kept.
fn pictures_dir() -> PathBuf {
    crate::store::data_dir().join("backgrounds")
}

/// A copy of `picked` in `dir`, for the gallery to keep: under its own
/// name, or a numbered one where another picture has that name already.
/// A picture added a second time is the copy made the first time.
fn keep_picture(picked: &Path, dir: &Path) -> anyhow::Result<PathBuf> {
    image::image_dimensions(picked).with_context(|| format!("{} is not a PNG or JPEG picture that can be read", picked.display()))?;
    if picked.starts_with(dir) {
        return Ok(picked.to_path_buf());
    }
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let name = Path::new(picked.file_name().context("the picture has no file name")?);
    let size = std::fs::metadata(picked).with_context(|| format!("reading {}", picked.display()))?.len();
    let (stem, extension) = (name.file_stem().unwrap_or_default().to_string_lossy(), name.extension().unwrap_or_default().to_string_lossy());
    for n in 1..1000 {
        let kept = if n == 1 { dir.join(name) } else { dir.join(format!("{stem}-{n}.{extension}")) };
        match std::fs::metadata(&kept) {
            Ok(there) if there.len() == size => return Ok(kept),
            Ok(_) => continue,
            Err(_) => {
                std::fs::copy(picked, &kept).with_context(|| format!("copying {} to {}", picked.display(), kept.display()))?;
                return Ok(kept);
            }
        }
    }
    anyhow::bail!("{} holds a thousand pictures named {}", dir.display(), name.display())
}

impl AppRoot {
    /// Add `picked` to the pictures kept as camera backgrounds, and put
    /// it on. One that can't be read is refused, and the gallery says why.
    pub(in crate::ui) fn add_background_picture(&mut self, picked: &Path, cx: &mut Context<Self>) {
        match keep_picture(picked, &pictures_dir()) {
            Ok(kept) => self.set_camera_background(Background::Image(kept), cx),
            Err(e) => {
                log::warn!("background: {e:#}");
                self.background_refused = Some(format!("{} can't be used: it isn't a PNG or JPEG picture that can be read.", picked.file_name().unwrap_or_default().to_string_lossy()));
                cx.notify();
            }
        }
    }

    /// Take `picture` out of the pictures kept (and its copy off the
    /// disk). Where it is the background, the room is blurred instead:
    /// never shown as it is, to a call that had it hidden.
    pub(in crate::ui) fn remove_background_picture(&mut self, picture: &Path, cx: &mut Context<Self>) {
        self.prefs.camera_pictures.retain(|kept| kept != picture);
        if crate::store::persists() && picture.starts_with(pictures_dir()) {
            if let Err(e) = std::fs::remove_file(picture) {
                log::info!("background: {} was not removed: {e}", picture.display());
            }
        }
        if self.prefs.camera_background == Background::Image(picture.to_path_buf()) {
            self.set_camera_background(Background::Blur, cx);
        } else {
            self.prefs.save();
            cx.notify();
        }
    }

    /// The background's choices as tiles `width` wide, the one in use
    /// ringed: none, blur, each picture kept (a cross on it, shown under
    /// the pointer, takes it away) and one that adds a picture.
    pub(in crate::ui) fn background_gallery(&self, id: &'static str, width: f32, t: Theme, cx: &mut Context<Self>) -> gpui::Div {
        let height = (width * 9. / 16.).round();
        let current = &self.prefs.camera_background;
        // A tile: the ring of the one in use around it, a hair apart.
        let tile = |name: String, on: bool, face: gpui::Div| {
            div()
                .id(SharedString::from(format!("{id}-{name}")))
                .group(SharedString::from(format!("{id}-{name}")))
                .flex_none()
                .p(px(2.))
                .rounded(px(10.))
                .border_2()
                .border_color(if on { t.accent } else { gpui::transparent_black() })
                .cursor_pointer()
                .child(face.relative().w(px(width)).h(px(height)).rounded(px(7.)).overflow_hidden())
        };
        // A tile with no picture: an icon over a word.
        let plain = |icon_name: &'static str, word: &'static str, on: bool| {
            div()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(2.))
                .bg(t.overlay)
                .hover(move |d| d.bg(t.overlay_strong))
                .text_size(px(11.))
                .text_color(if on { t.text } else { t.text_secondary })
                .child(icon(icon_name, 14., if on { t.text } else { t.text_secondary }))
                .child(word)
        };
        let mut gallery = div().flex().flex_wrap().gap(px(4.));
        let none = *current == Background::Off;
        gallery = gallery.child(tile("none".into(), none, plain("ban", "None", none)).on_click(cx.listener(|this, _, _, cx| {
            cx.stop_propagation();
            this.set_camera_background(Background::Off, cx)
        })));
        let blur = *current == Background::Blur;
        gallery = gallery.child(tile("blur".into(), blur, plain("droplet", "Blur", blur)).on_click(cx.listener(|this, _, _, cx| {
            cx.stop_propagation();
            this.set_camera_background(Background::Blur, cx)
        })));
        for (n, picture) in self.prefs.camera_pictures.iter().enumerate() {
            let on = *current == Background::Image(picture.clone());
            let group = SharedString::from(format!("{id}-picture-{n}"));
            let (to_use, to_remove) = (picture.clone(), picture.clone());
            let cross = div()
                .id(SharedString::from(format!("{id}-remove-{n}")))
                .absolute()
                .top(px(3.))
                .right(px(3.))
                .size(px(18.))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui::black().opacity(0.6))
                .hover(|d| d.bg(gpui::black().opacity(0.85)))
                .invisible()
                .group_hover(group, |d| d.visible())
                .child(icon("x", 11., gpui::white()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.remove_background_picture(&to_remove, cx)
                }));
            let face = div().bg(t.overlay).child(gpui::img(picture.clone()).size_full().object_fit(gpui::ObjectFit::Cover)).child(cross);
            gallery = gallery.child(tile(format!("picture-{n}"), on, face).on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.set_camera_background(Background::Image(to_use.clone()), cx)
            })));
        }
        let add = plain("plus", "Add", false).bg(gpui::transparent_black()).border_1().border_dashed().border_color(t.border_strong);
        gallery.child(tile("add".into(), false, add).on_click(cx.listener(|this, _, window, cx| {
            cx.stop_propagation();
            this.pick_background_image(window, cx)
        })))
    }

    /// Open the dialog for `plan`'s missing packs, to put `pending` on after.
    pub(super) fn offer_matting_setup(&mut self, plan: Plan, pending: Background, cx: &mut Context<Self>) {
        self.matting_setup = Some(MattingSetup {
            plan,
            pending,
            phase: SetupPhase::Offer,
            progress: Arc::new(Mutex::new((0, 0))),
            cancel: Arc::new(AtomicBool::new(false)),
        });
        cx.notify();
    }

    pub(super) fn close_matting_setup(&mut self) {
        if let Some(setup) = self.matting_setup.take() {
            setup.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// The user accepted: fetch the packs on a thread, watching it from a
    /// task that keeps the dialog's progress fresh and finishes it.
    pub(super) fn start_matting_download(&mut self, cx: &mut Context<Self>) {
        let Some(setup) = self.matting_setup.as_mut() else { return };
        if FETCHING.swap(true, Ordering::AcqRel) {
            setup.phase = SetupPhase::Failed("The previous download is still stopping. Try again in a moment.".into());
            cx.notify();
            return;
        }
        setup.phase = SetupPhase::Downloading;
        setup.cancel.store(false, Ordering::Relaxed);
        let packs = setup.plan.missing();
        let total: u64 = packs.iter().map(|p| p.bytes()).sum();
        *setup.progress.lock().unwrap_or_else(|e| e.into_inner()) = (0, total);
        let (progress, cancel) = (setup.progress.clone(), setup.cancel.clone());
        let result: Arc<Mutex<Option<Result<(), String>>>> = Default::default();
        let result2 = result.clone();
        std::thread::Builder::new()
            .name("teams-matting-fetch".into())
            .spawn(move || {
                let root = packs_root();
                let mut before = 0u64;
                let outcome = (|| {
                    for pack in &packs {
                        pack.fetch(&root, &mut |done, _| {
                            if let Ok(mut p) = progress.lock() {
                                *p = (before + done, total);
                            }
                            !cancel.load(Ordering::Relaxed)
                        })
                        .map_err(|e| format!("{e:#}"))?;
                        before += pack.bytes();
                    }
                    Ok(())
                })();
                if let Ok(mut r) = result2.lock() {
                    *r = Some(outcome);
                }
                FETCHING.store(false, Ordering::Release);
            })
            .ok();
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(100)).await;
            let outcome = result.lock().ok().and_then(|mut r| r.take());
            let go_on = this.update(cx, |this, cx| {
                match outcome {
                    Some(outcome) => {
                        this.matting_download_finished(outcome, cx);
                        false
                    }
                    None => {
                        cx.notify();
                        this.matting_setup.is_some()
                    }
                }
            });
            if !matches!(go_on, Ok(true)) {
                break;
            }
        })
        .detach();
        cx.notify();
    }

    fn matting_download_finished(&mut self, outcome: Result<(), String>, cx: &mut Context<Self>) {
        let Some(setup) = self.matting_setup.as_mut() else { return };
        match outcome {
            Ok(()) => {
                let pending = setup.pending.clone();
                self.matting_setup = None;
                self.set_camera_background(pending, cx);
            }
            Err(e) => {
                if setup.cancel.load(Ordering::Relaxed) {
                    self.matting_setup = None;
                } else {
                    log::warn!("background: fetching the matting packs failed: {e}");
                    setup.phase = SetupPhase::Failed(e);
                }
            }
        }
        cx.notify();
    }

    pub(super) fn render_matting_setup(&self, setup: &MattingSetup, cx: &mut Context<Self>) -> AnyElement {
        let theme = Theme::current(cx);
        let hover_bg = theme.overlay;
        let (done, total) = *setup.progress.lock().unwrap_or_else(|e| e.into_inner());
        let packs = setup.plan.missing();
        let size: u64 = packs.iter().map(|p| p.bytes()).sum();

        let row = |title: &'static str, licence: &'static str, url: &'static str, bytes: u64, cx: &mut Context<Self>| {
            div()
                .flex()
                .items_start()
                .justify_between()
                .gap(px(12.))
                .py(px(8.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .min_w_0()
                        .child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(theme.text).child(title))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .text_size(px(12.))
                                .text_color(theme.text_tertiary)
                                .child(licence)
                                .child(
                                    div()
                                        .id(SharedString::from(format!("licence-{url}")))
                                        .text_color(theme.link())
                                        .cursor_pointer()
                                        .hover(|d| d.underline())
                                        .child("Read the licence")
                                        .on_click(cx.listener(move |_, _, _, cx| cx.open_url(url))),
                                ),
                        ),
                )
                .child(div().flex_none().text_size(px(12.)).text_color(theme.text_secondary).child(megabytes(bytes)))
        };
        let mut list = div().mx(px(20.)).flex().flex_col().border_t_1().border_color(theme.border);
        for pack in &packs {
            list = list.child(row(pack.title, pack.licence, pack.licence_url, pack.bytes(), cx).border_b_1().border_color(theme.border));
        }

        let button = |id: &'static str, text: String, primary: bool| {
            div()
                .id(id)
                .h(px(30.))
                .px(px(12.))
                .rounded(px(7.))
                .flex()
                .items_center()
                .text_size(px(12.5))
                .cursor_pointer()
                .when(primary, |d| d.bg(theme.action).text_color(theme.on_action).hover(|d| d.opacity(0.9)))
                .when(!primary, |d| d.border_1().border_color(theme.border_strong).text_color(theme.text).hover(move |d| d.bg(hover_bg)))
                .child(text)
        };

        let footer = match &setup.phase {
            SetupPhase::Offer => div()
                .flex()
                .items_center()
                .justify_end()
                .gap(px(8.))
                .child(button("matting-cancel", "Not now".into(), false).on_click(cx.listener(|this, _, _, cx| this.close_layer(Layer::MattingSetup, cx))))
                .child(
                    button("matting-accept", format!("Accept and download {}", megabytes(size)), true)
                        .on_click(cx.listener(|this, _, _, cx| this.start_matting_download(cx))),
                ),
            SetupPhase::Downloading => {
                let share = if total > 0 { done as f32 / total as f32 } else { 0. };
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(
                        div()
                            .h(px(6.))
                            .w_full()
                            .rounded(px(3.))
                            .bg(theme.overlay)
                            .overflow_hidden()
                            .child(div().h_full().w(gpui::relative(share.clamp(0., 1.))).rounded(px(3.)).bg(theme.accent)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(div().text_size(px(12.)).text_color(theme.text_secondary).child(format!("{} of {}", megabytes(done), megabytes(total))))
                            .child(button("matting-cancel", "Cancel".into(), false).on_click(cx.listener(|this, _, _, cx| this.close_layer(Layer::MattingSetup, cx)))),
                    )
            }
            SetupPhase::Failed(e) => div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(div().text_size(px(12.5)).text_color(theme.danger).child(e.clone()))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(8.))
                        .child(button("matting-cancel", "Close".into(), false).on_click(cx.listener(|this, _, _, cx| this.close_layer(Layer::MattingSetup, cx))))
                        .child(button("matting-retry", "Try again".into(), true).on_click(cx.listener(|this, _, _, cx| this.start_matting_download(cx)))),
                ),
        };

        let panel = div()
            .flex()
            .flex_col()
            .w(px(480.))
            .max_w_full()
            .map(|d| theme.glass_dialog(d))
            .rounded(px(12.))
            .border_1()
            .border_color(theme.border_strong)
            .occlude()
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .px(px(20.))
                    .pt(px(18.))
                    .pb(px(4.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).text_color(theme.text).child("Camera backgrounds"))
                    .child(
                        div()
                            .id("matting-close")
                            .p(px(4.))
                            .rounded(px(6.))
                            .cursor_pointer()
                            .hover(move |d| d.bg(hover_bg))
                            .child(icon("x", 14., theme.text_secondary))
                            .on_click(cx.listener(|this, _, _, cx| this.close_layer(Layer::MattingSetup, cx))),
                    ),
            )
            .child(div().px(px(20.)).pb(px(12.)).text_size(px(12.5)).text_color(theme.text_secondary).child(
                "Blurring or replacing the room behind you runs a matting model on your GPU. Its weights aren't part of this app and come under their own terms; they're downloaded once and kept with your data.",
            ))
            .child(list)
            .child(div().px(px(20.)).pt(px(14.)).pb(px(18.)).child(footer));
        Overlay::modal("matting-setup").keep_on_backdrop_click().render(panel.into_any_element(), Layer::MattingSetup, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::keep_picture;

    /// A one-pixel PNG of the colour given.
    fn png(path: &std::path::Path, colour: [u8; 3]) {
        image::RgbImage::from_pixel(1, 1, image::Rgb(colour)).save(path).expect("the picture is written");
    }

    #[test]
    fn a_picture_added_is_copied_once_and_another_of_its_name_beside_it() {
        let root = std::env::temp_dir().join(format!("teams-backgrounds-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (from, other, kept) = (root.join("from"), root.join("other"), root.join("kept"));
        std::fs::create_dir_all(&from).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        png(&from.join("beach.png"), [1, 2, 3]);
        let first = keep_picture(&from.join("beach.png"), &kept).expect("kept");
        assert_eq!(first, kept.join("beach.png"));
        assert!(first.is_file());
        // Added again: the copy already made. From the gallery's own
        // folder: itself.
        assert_eq!(keep_picture(&from.join("beach.png"), &kept).expect("kept"), first);
        assert_eq!(keep_picture(&first, &kept).expect("kept"), first);
        // Another picture of the same name (a different size on disk).
        image::RgbImage::from_pixel(40, 30, image::Rgb([9, 9, 9])).save(other.join("beach.png")).unwrap();
        assert_eq!(keep_picture(&other.join("beach.png"), &kept).expect("kept"), kept.join("beach-2.png"));
        // Not a picture: refused, and nothing copied.
        std::fs::write(from.join("notes.png"), b"not a picture").unwrap();
        assert!(keep_picture(&from.join("notes.png"), &kept).is_err());
        assert!(!kept.join("notes.png").exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}
