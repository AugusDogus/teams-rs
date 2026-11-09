//! Setting the camera's background up: the first time a blur or picture is
//! picked, the matting's weights (and on an NVIDIA card the TensorRT for RTX
//! runtime) have to be fetched, each under its own licence, so a dialog
//! names them, their sizes and terms, and downloads them on acceptance.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::{div, px, AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _};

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

impl AppRoot {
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
