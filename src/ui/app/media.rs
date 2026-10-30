use super::messages::CodeBlock;
use super::*;

/// The height of a text-like or spreadsheet file card's inline preview.
pub(super) const TEXT_H: f32 = 214.;
/// A video's tile in its card, where the pane has the room.
const VIDEO_W: f32 = 376.;
const VIDEO_H: f32 = 212.;

impl AppRoot {
    /// Fetch the full-resolution rendition of an image for the lightbox (the
    /// inline `imgo` view is downscaled). Cached on disk like the inline one.
    pub(super) fn fetch_message_image_fullsize(&mut self, oid: String, cx: &mut Context<Self>) {
        if oid.is_empty() || !self.msg_images_full_requested.insert(oid.clone()) {
            return;
        }
        let key = format!("msgimg-full-{oid}");
        if let Some(bytes) = store::load_image(&key) {
            if let Some(dims) = image_dimensions(&bytes) {
                self.msg_image_full_dims.insert(oid.clone(), dims);
            }
            let fmt = guess_image_format(&bytes);
            self.msg_images_full.insert(oid, Arc::new(gpui::Image::from_bytes(fmt, bytes)));
            return;
        }
        let client = self.client.clone();
        let fetch_id = oid.clone();
        self.spawn_api(
            cx,
            async move { client.fetch_object_image_fullsize(&fetch_id).await },
            move |this, result, cx| match result {
                Ok(Some(bytes)) => {
                    store::save_image(&key, &bytes);
                    reflow_log(&format!("msg image loaded (network, fullsize) {oid}"));
                    if let Some(dims) = image_dimensions(&bytes) {
                        this.msg_image_full_dims.insert(oid.clone(), dims);
                    }
                    let fmt = guess_image_format(&bytes);
                    this.msg_images_full.insert(oid.clone(), Arc::new(gpui::Image::from_bytes(fmt, bytes)));
                    this.finish_pending_copy(&oid, true, cx);
                    cx.notify();
                }
                Ok(None) => {
                    log::info!("no full-size rendition for image {oid}; keeping the inline one");
                    this.msg_images_no_full.insert(oid.clone());
                    this.finish_pending_copy(&oid, false, cx);
                }
                Err(e) => {
                    log::warn!("full-size image {oid}: {e:#}");
                    this.msg_images_no_full.insert(oid.clone());
                    this.finish_pending_copy(&oid, false, cx);
                }
            },
        );
    }

    /// Fetch inline message images we haven't requested yet.
    /// Finds out, off the UI thread, whether a loaded picture reads as a
    /// page (`page_ground`), for the size it is shown at.
    fn sort_message_image(&mut self, oid: String, image: Arc<gpui::Image>, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            if let Some(ground) = cx.background_spawn(async move { page_ground(image.bytes()) }).await {
                let _ = this.update(cx, |this, cx| {
                    this.msg_image_pages.insert(oid, ground);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(super) fn fetch_message_images(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        for oid in ids {
            // Remote pictures are drawn from their URL by gpui itself.
            if oid.is_empty() || oid.starts_with("http") || !self.msg_images_requested.insert(oid.clone()) {
                continue;
            }
            // AMS objects are immutable per id: a cached copy never goes stale,
            // so a disk hit skips the network entirely.
            if let Some(bytes) = store::load_image(&format!("msgimg-{oid}")) {
                if let Some(dims) = image_dimensions(&bytes) {
                    self.msg_image_dims.insert(oid.clone(), dims);
                }
                let fmt = guess_image_format(&bytes);
                let image = Arc::new(gpui::Image::from_bytes(fmt, bytes));
                self.sort_message_image(oid.clone(), image.clone(), cx);
                self.msg_images.insert(oid, image);
                continue;
            }
            let client = self.client.clone();
            let fetch_id = oid.clone();
            let oid_check = oid.clone();
            self.spawn_api(
                cx,
                async move { client.fetch_object_image(&fetch_id).await },
                move |this, result, cx| {
                    let bytes = match result {
                        Ok(Some(bytes)) => bytes,
                        // Not a permanent answer: let the next load ask again.
                        Ok(None) => {
                            log::warn!("message image {oid}: no image in the response");
                            this.msg_images_requested.remove(&oid_check);
                            return;
                        }
                        Err(e) => {
                            log::warn!("message image {oid}: {e:#}");
                            this.msg_images_requested.remove(&oid_check);
                            return;
                        }
                    };
                    store::save_image(&format!("msgimg-{oid}"), &bytes);
                    reflow_log(&format!("msg image loaded (network) {oid}"));
                    if let Some(dims) = image_dimensions(&bytes) {
                        this.msg_image_dims.insert(oid.clone(), dims);
                    }
                    let fmt = guess_image_format(&bytes);
                    let image = Arc::new(gpui::Image::from_bytes(fmt, bytes));
                    this.sort_message_image(oid.clone(), image.clone(), cx);
                    this.msg_images.insert(oid, image);
                    // The image's real size replaces a placeholder; the list
                    // re-measures that message (its content key changes) and,
                    // if following the tail, stays at the end by itself.
                    cx.notify();
                },
            );
        }
    }

    pub(super) fn open_image_menu(&mut self, oid: String, pos: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        chat!(self).reaction_picker = None;
        chat!(self).msg_menu = None;
        self.overlays_pane = self.pane;
        self.image_menu = Some((oid, pos));
        cx.notify();
    }

    /// Copy a message image at full resolution: right away when that
    /// rendition is here (or known not to exist), else once it arrives.
    pub(super) fn copy_image(&mut self, oid: String, cx: &mut Context<Self>) {
        if let Some(full) = self.msg_images_full.get(&oid) {
            cx.write_to_clipboard(gpui::ClipboardItem::new_image(full));
            self.status = Some("Image copied".into());
        } else if self.msg_images_no_full.contains(&oid) {
            if let Some(inline) = self.msg_images.get(&oid) {
                cx.write_to_clipboard(gpui::ClipboardItem::new_image(inline));
                self.status = Some("Image copied".into());
            }
        } else {
            self.copy_image_pending = Some(oid.clone());
            self.status = Some("Fetching the full-size image…".into());
            self.fetch_message_image_fullsize(oid.clone(), cx);
            // A disk hit loads synchronously, with no completion to finish it.
            if self.msg_images_full.contains_key(&oid) {
                self.finish_pending_copy(&oid, true, cx);
            }
        }
        cx.notify();
    }

    /// The full-size fetch for `oid` is over (`have_full` when it arrived):
    /// finish a pending copy with the best rendition there is.
    pub(super) fn finish_pending_copy(&mut self, oid: &str, have_full: bool, cx: &mut Context<Self>) {
        if self.copy_image_pending.as_deref() != Some(oid) {
            return;
        }
        self.copy_image_pending = None;
        let image = if have_full { self.msg_images_full.get(oid) } else { self.msg_images.get(oid) };
        if let Some(image) = image {
            cx.write_to_clipboard(gpui::ClipboardItem::new_image(image));
            self.status = Some(if have_full {
                "Image copied".into()
            } else {
                "Image copied at preview size; there is no full-size rendition".into()
            });
        } else {
            self.status = Some("Couldn't copy the image: it isn't loaded".into());
        }
        cx.notify();
    }

    pub(super) fn render_image_menu(&self, oid: String, pos: gpui::Point<Pixels>, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::current(cx);
        let menu = menu::panel(&t).min_w(px(150.)).child(menu::row(&t, "image-menu-copy", "Copy image").on_mouse_down(
            gpui::MouseButton::Left,
            cx.listener(move |this, _, _, cx| {
                this.close_layer(overlay::Layer::ImageMenu, cx);
                this.copy_image(oid.clone(), cx);
            }),
        ));
        overlay::Overlay::popover("image-menu", pos, 60).render(
            menu.on_mouse_move(cx.listener(|_, _, _, cx| cx.notify())).into_any_element(),
            overlay::Layer::ImageMenu,
            cx,
        )
    }

    /// Start fetching what a message's shared files show inline, once per
    /// file: text-like files up to 512 KB and pictures up to 20 MB, through
    /// the shares API.
    pub(super) fn ensure_file_previews(&mut self, files: &[crate::util::FileCard], cx: &mut Context<Self>) {
        for file in files {
            let Some(kind) = FilePreview::kind(&file.ext) else { continue };
            if file.url.is_empty() || self.file_previews.contains_key(&file.url) {
                continue;
            }
            self.file_previews.insert(file.url.clone(), FilePreview::Loading);
            let client = self.client.clone();
            let url = file.url.clone();
            let key = url.clone();
            self.spawn_api(
                cx,
                async move {
                    if kind == PreviewKind::Video {
                        // The poster only; the file itself comes on play.
                        return client.share_item_thumbnail(&url).await;
                    }
                    let (_, _, info) = client.share_link_item(&url).await?;
                    let cap: u64 = match kind {
                        PreviewKind::Text => 512 * 1024,
                        PreviewKind::Image => 20 * 1024 * 1024,
                        PreviewKind::Sheet => 15 * 1024 * 1024,
                        PreviewKind::Video => u64::MAX,
                    };
                    if info.size > cap {
                        return Ok(None);
                    }
                    let bytes = client.fetch_public(&info.download_url).await?;
                    Ok(Some(bytes))
                },
                move |this, result, cx| {
                    let preview = match result {
                        Ok(None) if kind == PreviewKind::Video => FilePreview::Video { poster: None },
                        Err(_) if kind == PreviewKind::Video => FilePreview::Video { poster: None },
                        Ok(Some(bytes)) => match kind {
                            PreviewKind::Text => {
                                const SHOWN: usize = 256 * 1024;
                                let truncated = bytes.len() > SHOWN;
                                let text = String::from_utf8_lossy(&bytes[..bytes.len().min(SHOWN)]).replace("\r\n", "\n");
                                let lines = std::rc::Rc::new(text.lines().map(SharedString::from).collect::<Vec<_>>());
                                FilePreview::Text { text: Arc::from(text), lines, truncated }
                            }
                            PreviewKind::Image => {
                                let format = guess_image_format(&bytes);
                                if let Some(dims) = image_dimensions(&bytes) {
                                    this.msg_image_dims.insert(format!("file:{key}"), dims);
                                }
                                let image = Arc::new(gpui::Image::from_bytes(format, bytes));
                                this.msg_images.insert(format!("file:{key}"), image.clone());
                                FilePreview::Image(image)
                            }
                            PreviewKind::Video => {
                                let format = guess_image_format(&bytes);
                                FilePreview::Video { poster: Some(Arc::new(gpui::Image::from_bytes(format, bytes))) }
                            }
                            PreviewKind::Sheet => match crate::sheet::Workbook::parse(bytes) {
                                Ok(book) => FilePreview::Sheet(Arc::new(book)),
                                Err(e) => FilePreview::Unavailable(format!("Couldn't read the spreadsheet: {e:#}")),
                            },
                        },
                        Ok(None) => FilePreview::Unavailable("Too big to show here".into()),
                        Err(e) => FilePreview::Unavailable(format!("Couldn't fetch: {e:#}")),
                    };
                    this.file_previews.insert(key, preview);
                    cx.notify();
                },
            );
        }
    }

    /// The language a text-like file's preview is fenced as, by extension.
    pub(super) fn preview_language(ext: &str) -> Option<&'static str> {
        Some(match ext {
            "rs" => "rust",
            "py" => "python",
            "js" | "jsx" => "javascript",
            "ts" | "tsx" => "typescript",
            "sh" | "bash" | "zsh" => "bash",
            "json" => "json",
            "toml" => "toml",
            "yaml" | "yml" => "yaml",
            "html" | "htm" => "html",
            "css" | "scss" | "less" => "css",
            "md" | "markdown" => "markdown",
            "sql" => "sql",
            "go" => "go",
            "c" | "h" => "c",
            "cpp" | "hpp" => "cpp",
            "cs" => "csharp",
            "java" => "java",
            "kt" => "kotlin",
            "rb" => "ruby",
            "php" => "php",
            "xml" => "xml",
            "diff" | "patch" => "diff",
            _ => return None,
        })
    }

    /// The whole text file over the chat: the text as a code block, with
    /// Download and Open in browser.
    pub(super) fn render_text_viewer(&self, view: &TextViewer, cx: &mut Context<Self>) -> AnyElement {
        let t = Theme::current(cx);
        let hover_bg = t.overlay;
        let card = crate::util::FileCard { name: view.title.clone(), ext: view.ext.clone(), url: view.url.clone() };
        let (open_url, download) = (view.url.clone(), card);
        let button = |id: &'static str, label: &'static str, glyph: &'static str| {
            div()
                .id(id)
                .h(px(28.))
                .px(px(10.))
                .rounded(px(7.))
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(px(12.5))
                .text_color(t.text)
                .bg(t.sidebar_item_background)
                .hover(move |d| d.bg(hover_bg))
                .cursor_pointer()
                .active(|d| d.opacity(0.75))
                .child(icon(glyph, 13., t.text_secondary))
                .child(label)
        };
        // The lines as a virtual list: only what's in view is laid out, so a
        // transcript of thousands of lines opens and scrolls at once.
        let mono = gpui_component::ActiveTheme::theme(&**cx).mono_font_family.clone();
        let lines = view.lines.clone();
        let line_h = px(20.);
        let list = gpui::uniform_list("text-viewer-lines", lines.len(), {
            let lines = lines.clone();
            let mono = mono.clone();
            move |range, _window, _cx| {
                range
                    .map(|ix| {
                        div()
                            .h(line_h)
                            .px(px(12.))
                            .flex()
                            .items_center()
                            .whitespace_nowrap()
                            .font_family(mono.clone())
                            .text_size(px(12.5))
                            .child(TextView::html(SharedString::from(format!("text-viewer-line-{ix}")), escape_text(&lines[ix])).selectable(true))
                            .into_any_element()
                    })
                    .collect()
            }
        })
        .track_scroll(&self.viewer_scroll)
        .size_full();
        let viewer_target = uniform_target(&self.viewer_scroll);
        let list = div()
            .id("text-viewer-scroll")
            .relative()
            .size_full()
            .on_scroll_wheel(cx.listener(|this, e: &gpui::ScrollWheelEvent, window, cx| {
                this.viewer_smooth.on_wheel(&uniform_target(&this.viewer_scroll), e, window.viewport_size(), true);
                cx.notify();
            }))
            .map(|d| self.autoscroll_on_middle_click(d, &viewer_target, cx))
            .child(list)
            .child(crate::ui::scrollbar::vertical(&viewer_target, &self.viewer_bar));
        let language = match Self::preview_language(&view.ext) {
            Some(l) => {
                let mut chars = l.chars();
                chars.next().map(|c| c.to_uppercase().collect::<String>() + chars.as_str()).unwrap_or_default()
            }
            None => "Plain Text".to_string(),
        };
        let copy_text = view.text.clone();
        let body = v_flex()
            .size_full()
            .rounded(px(8.))
            .border_1()
            .border_color(t.border)
            .bg(t.canvas)
            .overflow_hidden()
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .px(px(10.))
                    .py(px(4.))
                    .border_b_1()
                    .border_color(t.border)
                    .text_size(px(12.))
                    .text_color(t.text_tertiary)
                    .child(format!("{language} · {} lines", lines.len()))
                    .child(
                        div()
                            .id("text-viewer-copy")
                            .px(px(6.))
                            .py(px(1.))
                            .rounded(px(4.))
                            .cursor_pointer()
                            .hover(move |d| d.bg(hover_bg))
                            .child("Copy")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(copy_text.to_string()));
                                this.status = Some("Copied".into());
                                this.status_shown = None;
                                cx.notify();
                            })),
                    ),
            )
            .child(div().flex_1().min_h_0().py(px(6.)).child(list));
        let panel = v_flex()
            .id("text-viewer-panel")
            .w(px(900.))
            .max_w_full()
            .h(px(700.))
            .max_h_full()
            .rounded(px(12.))
            .bg(t.raised)
            .border_1()
            .border_color(t.border_strong)
            .occlude()
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                h_flex()
                    .px(px(16.))
                    .h(px(48.))
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(t.border)
                    .child(
                        h_flex()
                            .gap(px(10.))
                            .items_center()
                            .min_w_0()
                            .child(icon("file", 16., t.accent))
                            .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).truncate().child(view.title.clone()))
                            .when(view.truncated, |d| d.child(div().text_size(px(12.)).text_color(t.text_tertiary).child("first 256 KB"))),
                    )
                    .child(
                        h_flex()
                            .gap(px(6.))
                            .child(button("text-viewer-open", "Open in browser", "video").on_click(move |_, _, cx| cx.open_url(&open_url)))
                            .child(button("text-viewer-dl", "Download", "download").on_click(cx.listener(move |this, _, _, cx| this.download_file_card(&download, cx))))
                            .child(
                                div()
                                    .id("text-viewer-close")
                                    .size(px(26.))
                                    .rounded(px(6.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(move |d| d.bg(hover_bg))
                                    .child(icon("x", 14., t.text_secondary))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.close_layer(overlay::Layer::TextViewer, cx);
                                    })),
                            ),
                    ),
            )
            .child(div().id("text-viewer-body").flex_1().min_h_0().p(px(16.)).child(body));
        overlay::Overlay::modal("text-viewer").render(
            panel.into_any_element(),
            overlay::Layer::TextViewer,
            cx,
        )
    }

    /// Play a shared video over the chat: fetched to the cache (kept for
    /// the next time), then handed to the player.
    pub(super) fn open_video(&mut self, card: crate::util::FileCard, poster: Option<Arc<gpui::Image>>, inline: bool, cx: &mut Context<Self>) {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        card.url.hash(&mut hasher);
        let ext = if card.ext.is_empty() { "mp4".to_string() } else { card.ext.clone() };
        let path = store::video_path(&format!("{:016x}.{ext}", hasher.finish()));
        self.video_player = Some(VideoPlayerView {
            title: card.name.clone(),
            url: card.url.clone(),
            poster,
            player: None,
            loading: true,
            error: None,
            scrub_bounds: Default::default(),
            volume_bounds: Default::default(),
            inline,
        });
        self.video_focus_pending = true;
        cx.notify();
        let client = self.client.clone();
        let url = card.url.clone();
        let key = url.clone();
        self.spawn_api(
            cx,
            async move {
                let cached = std::fs::metadata(&path).map(|m| m.len() > 0).unwrap_or(false);
                if !cached {
                    let (_, _, info) = client.share_link_item(&url).await?;
                    client.download_to_file(&info.download_url, &path).await?;
                }
                Ok(path)
            },
            move |this, result, cx| {
                let Some(view) = this.video_player.as_mut().filter(|v| v.url == key) else { return };
                view.loading = false;
                match result.and_then(|path| crate::player::Player::open(&path)) {
                    Ok(player) => {
                        player.set_volume(this.prefs.video_volume);
                        if std::env::var_os("TEAMS_MUTE_VIDEO").is_some() {
                            player.set_muted(true);
                        }
                        view.player = Some(player);
                    }
                    Err(e) => view.error = Some(format!("{e:#}")),
                }
                cx.notify();
            },
        );
    }

    /// The player's newest picture as an image for this frame, the
    /// pipeline polled on the way; None when there is nothing to draw.
    pub(super) fn player_frame_image(&mut self, window: &mut Window) -> Option<Arc<gpui::RenderImage>> {
        let view = self.video_player.as_mut()?;
        let player = view.player.as_mut()?;
        player.poll();
        // Keep frames coming while the pipeline runs: its state changes
        // (starting, ending) come without a repaint of their own.
        if !player.has_ended() && player.error().is_none() {
            window.request_animation_frame();
        }
        let frame = player.latest_frame()?;
        Some(self.video_image(PLAYER_SLOT, &frame))
    }

    /// Set the player's loudness from the slider, and remember it.
    pub(super) fn set_video_volume(&mut self, volume: f32, cx: &mut Context<Self>) {
        let volume = volume.clamp(0., 1.);
        self.prefs.video_volume = volume;
        self.prefs.save();
        if let Some(player) = self.video_player.as_mut().and_then(|v| v.player.as_mut()) {
            player.set_volume(volume);
            if volume > 0. && player.is_muted() {
                player.set_muted(false);
            }
        }
        cx.notify();
    }

    pub(super) fn seek_video_to(&mut self, fraction: f32, cx: &mut Context<Self>) {
        if let Some(player) = self.video_player.as_mut().and_then(|v| v.player.as_mut()) {
            let to = player.duration().mul_f32(fraction.clamp(0., 1.));
            player.seek(to);
            cx.notify();
        }
    }

    /// The player's controls: play/pause, the time, a scrub bar, mute, and
    /// (unless `compact`) a volume slider; compact adds expand and stop
    /// for the card in the chat.
    pub(super) fn render_video_controls(&self, view: &VideoPlayerView, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = Theme::current(cx);
        let hover_bg = t.overlay;
        let (position, duration, playing, muted, ended) = match &view.player {
            Some(p) => (p.position(), p.duration(), p.is_playing(), p.is_muted(), p.has_ended()),
            None => (Duration::ZERO, Duration::ZERO, false, false, false),
        };
        let volume = self.prefs.video_volume;
        let silent = muted || volume <= 0.;
        let clock = |d: Duration| {
            let s = d.as_secs();
            if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, (s % 3600) / 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
        };
        let fraction = if duration.is_zero() { 0. } else { (position.as_secs_f32() / duration.as_secs_f32()).clamp(0., 1.) };
        let fg = if compact { gpui::white() } else { t.text };
        let round = |id: &'static str, glyph: &'static str, size: f32| {
            div()
                .id(id)
                .size(px(size))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(move |d| d.bg(hover_bg))
                .active(|d| d.opacity(0.7))
                .child(icon(glyph, size * 0.5, fg))
        };
        let scrub_bounds = view.scrub_bounds.clone();
        let record = view.scrub_bounds.clone();
        let scrub = div()
            .id("video-scrub")
            .relative()
            .flex_1()
            .h(px(18.))
            .flex()
            .items_center()
            .cursor_pointer()
            .child(
                div()
                    .w_full()
                    .h(px(if compact { 4. } else { 5. }))
                    .rounded(px(3.))
                    .bg(if compact { gpui::white().opacity(0.25) } else { t.overlay })
                    .child(div().h_full().w(gpui::relative(fraction)).rounded(px(3.)).bg(t.accent)),
            )
            .child(gpui::canvas(move |bounds, _, _| record.set(Some(bounds)), |_, _, _, _| {}).absolute().size_full())
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    if let Some(b) = scrub_bounds.get() {
                        let f = (e.position.x - b.origin.x) / b.size.width;
                        this.seek_video_to(f, cx);
                    }
                }),
            );
        // Loudness: a short slider, set by a click or a drag along it.
        let volume_bounds = view.volume_bounds.clone();
        let record_volume = view.volume_bounds.clone();
        let set_from = move |this: &mut Self, x: Pixels, cx: &mut Context<Self>| {
            if let Some(b) = volume_bounds.get() {
                let f = (x - b.origin.x) / b.size.width;
                this.set_video_volume(f, cx);
            }
        };
        let set_from_move = set_from.clone();
        let volume_slider = div()
            .id("video-volume")
            .relative()
            .w(px(if compact { 60. } else { 90. }))
            .h(px(18.))
            .flex()
            .items_center()
            .cursor_pointer()
            .child(
                div()
                    .w_full()
                    .h(px(4.))
                    .rounded(px(2.))
                    .bg(if compact { gpui::white().opacity(0.25) } else { t.overlay })
                    .child(div().h_full().w(gpui::relative(if muted { 0. } else { volume })).rounded(px(2.)).bg(if compact { gpui::white() } else { t.text_secondary })),
            )
            .child(gpui::canvas(move |bounds, _, _| record_volume.set(Some(bounds)), |_, _, _, _| {}).absolute().size_full())
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    set_from(this, e.position.x, cx)
                }),
            )
            .on_mouse_move(cx.listener(move |this, e: &gpui::MouseMoveEvent, _, cx| {
                if e.pressed_button == Some(gpui::MouseButton::Left) {
                    set_from_move(this, e.position.x, cx);
                }
            }));
        h_flex()
            .px(px(if compact { 6. } else { 12. }))
            .h(px(if compact { 34. } else { 48. }))
            .items_center()
            .gap(px(if compact { 4. } else { 10. }))
            .text_color(fg)
            .child(round("video-play", if playing { "pause" } else { "play" }, if compact { 28. } else { 34. }).on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                if let Some(p) = this.video_player.as_mut().and_then(|v| v.player.as_mut()) {
                    p.toggle();
                    cx.notify();
                }
            })))
            .child(
                div()
                    .text_size(px(if compact { 11. } else { 12. }))
                    .text_color(if compact { gpui::white().opacity(0.85) } else { t.text_secondary })
                    .child(format!("{} / {}", clock(if ended { duration } else { position }), clock(duration))),
            )
            .child(scrub)
            .child(round("video-mute", if silent { "volume-x" } else { "volume-2" }, if compact { 26. } else { 30. }).on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                if let Some(p) = this.video_player.as_mut().and_then(|v| v.player.as_mut()) {
                    p.set_muted(!p.is_muted());
                    cx.notify();
                }
            })))
            .child(volume_slider)
            .when(compact, |d| {
                d.child(
                    round("video-expand", "maximize-2", 26.)
                        .tooltip(|window, cx| gpui_component::tooltip::Tooltip::new("Open over the chat").build(window, cx))
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            if let Some(v) = this.video_player.as_mut() {
                                v.inline = false;
                            }
                            this.video_focus_pending = true;
                            cx.notify();
                        })),
                )
            })
            .into_any_element()
    }

    /// What lies over the picture while the file is on its way or failed.
    pub(super) fn render_video_status(view: &VideoPlayerView, t: &Theme) -> Option<AnyElement> {
        if !(view.loading || view.error.is_some()) {
            return None;
        }
        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .px(px(14.))
                        .py(px(8.))
                        .rounded(px(8.))
                        .bg(gpui::black().opacity(0.7))
                        .text_size(px(13.))
                        .text_color(if view.error.is_some() { t.danger } else { gpui::white() })
                        .child(view.error.clone().unwrap_or_else(|| "Fetching the video…".into())),
                )
                .into_any_element(),
        )
    }

    /// The video playing in its card: the picture at the tile's size with
    /// the compact controls along its bottom.
    pub(super) fn render_inline_video(&self, view: &VideoPlayerView, w: f32, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let mut tile = div()
            .relative()
            .w(px(w))
            .h(px(VIDEO_H * w / VIDEO_W))
            .rounded(px(6.))
            .overflow_hidden()
            .bg(gpui::black())
            // The picture fitted whole (letterboxed) rather than filling
            // the tile, which cut it.
            .flex()
            .items_center()
            .justify_center();
        tile = match (self.player_frame.clone(), &view.poster) {
            (Some(img), _) => tile.child(gpui::img(img).size_full().object_fit(gpui::ObjectFit::Contain)),
            (None, Some(poster)) => tile.child(gpui::img(poster.clone()).size_full().object_fit(gpui::ObjectFit::Contain).opacity(0.6)),
            (None, None) => tile,
        };
        tile.child(
            // The picture itself: a click plays or pauses, and takes focus
            // so Space does the same.
            div()
                .id("inline-video-picture")
                .absolute()
                .inset_0()
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        window.focus(&this.video_focus, cx);
                        if let Some(p) = this.video_player.as_mut().and_then(|v| v.player.as_mut()) {
                            p.toggle();
                        }
                        cx.notify();
                    }),
                ),
        )
        .children(Self::render_video_status(view, t))
        .child(
            div()
                .absolute()
                .bottom_0()
                .left_0()
                .right_0()
                .bg(gpui::black().opacity(0.55))
                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(self.render_video_controls(view, true, cx)),
        )
        .track_focus(&self.video_focus)
        .into_any_element()
    }

    /// The video over the chat: the picture, then the controls; Open in
    /// browser and Download above.
    pub(super) fn render_video_player(&self, image: Option<Arc<gpui::RenderImage>>, cx: &mut Context<Self>) -> AnyElement {
        let Some(view) = &self.video_player else { return div().into_any_element() };
        let t = Theme::current(cx);
        let hover_bg = t.overlay;
        let card = crate::util::FileCard { name: view.title.clone(), ext: String::new(), url: view.url.clone() };
        let (open_url, download) = (view.url.clone(), card);
        let button = |id: &'static str, label: &'static str, glyph: &'static str| {
            div()
                .id(id)
                .h(px(28.))
                .px(px(10.))
                .rounded(px(7.))
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(px(12.5))
                .text_color(t.text)
                .bg(t.sidebar_item_background)
                .hover(move |d| d.bg(hover_bg))
                .cursor_pointer()
                .active(|d| d.opacity(0.75))
                .child(icon(glyph, 13., t.text_secondary))
                .child(label)
        };
        let mut picture = div().relative().w_full().h(px(540.)).bg(gpui::black()).flex().items_center().justify_center();
        picture = match (image, &view.poster) {
            (Some(img), _) => picture.child(gpui::img(img).size_full().object_fit(gpui::ObjectFit::Contain)),
            (None, Some(poster)) => picture.child(gpui::img(poster.clone()).size_full().object_fit(gpui::ObjectFit::Contain).opacity(0.6)),
            (None, None) => picture,
        };
        picture = picture.children(Self::render_video_status(view, &t)).on_mouse_down(
            gpui::MouseButton::Left,
            cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                window.focus(&this.video_focus, cx);
                if let Some(p) = this.video_player.as_mut().and_then(|v| v.player.as_mut()) {
                    p.toggle();
                }
                cx.notify();
            }),
        );
        let panel = v_flex()
            .id("video-panel")
            .track_focus(&self.video_focus)
            .w(px(960.))
            .max_w_full()
            .rounded(px(12.))
            .bg(t.raised)
            .border_1()
            .border_color(t.border_strong)
            .overflow_hidden()
            .occlude()
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                h_flex()
                    .px(px(16.))
                    .h(px(48.))
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(t.border)
                    .child(
                        h_flex()
                            .gap(px(10.))
                            .items_center()
                            .min_w_0()
                            .child(icon("video", 16., t.accent))
                            .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).truncate().child(view.title.clone())),
                    )
                    .child(
                        h_flex()
                            .gap(px(6.))
                            .child(button("video-open", "Open in browser", "video").on_click(move |_, _, cx| cx.open_url(&open_url)))
                            .child(button("video-dl", "Download", "download").on_click(cx.listener(move |this, _, _, cx| this.download_file_card(&download, cx))))
                            .child(
                                div()
                                    .id("video-close")
                                    .size(px(26.))
                                    .rounded(px(6.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(move |d| d.bg(hover_bg))
                                    .child(icon("x", 14., t.text_secondary))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.close_layer(overlay::Layer::VideoPlayer, cx);
                                    })),
                            ),
                    ),
            )
            .child(picture)
            .child(self.render_video_controls(view, false, cx));
        overlay::Overlay::modal("video").dim(0.7).render(
            panel.into_any_element(),
            overlay::Layer::VideoPlayer,
            cx,
        )
    }

    /// A message's shared files as cards: the name and kind, opening in the
    /// browser, with a button that saves the file to Downloads.
    /// Fetch the pictures of a message's link previews, once each.
    pub(super) fn ensure_link_thumbs(&mut self, links: &[crate::util::LinkPreview], cx: &mut Context<Self>) {
        for link in links {
            let Some(picture) = link.picture_url() else { continue };
            if self.link_thumbs.contains_key(&picture) {
                continue;
            }
            self.link_thumbs.insert(picture.clone(), None);
            let client = self.client.clone();
            let key = picture.clone();
            self.spawn_api(
                cx,
                async move { client.fetch_link_thumbnail(&picture).await },
                move |this, result, cx| match result {
                    Ok(bytes) => {
                        let format = guess_image_format(&bytes);
                        this.link_thumbs.insert(key, Some(Arc::new(gpui::Image::from_bytes(format, bytes))));
                        cx.notify();
                    }
                    Err(e) => log::debug!("link preview picture {key}: {e:#}"),
                },
            );
        }
    }

    /// A message's link preview cards: picture, title, description and
    /// site, under the text like the official client's; a click opens the
    /// link. `room` is the width the pane has for one: a card is no wider
    /// (a percentage cap does nothing here, the column being as wide as
    /// what is in it).
    pub(super) fn render_link_cards(&self, msg: &MessageVm, room: f32, t: &Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let hover_bg = t.overlay;
        msg.links
            .iter()
            .enumerate()
            .filter_map(|(n, link)| {
                let picture = link.picture_url().and_then(|p| self.link_thumbs.get(&p).cloned().flatten());
                let open_url = link.url.clone();
                let (remove_id, remove_url) = (msg.id.clone(), link.url.clone());
                let card_group = SharedString::from(format!("link-{}-{n}", msg.id));
                // A preview that is a title and a site alone (no picture,
                // no description) says little its address doesn't: one
                // quiet row, not a card.
                let slim = picture.is_none() && link.description.is_empty();
                // The message's own words already give this address: a row
                // of its title and site would say the destination twice.
                if slim && (msg.html.contains(&link.url) || msg.html.contains(&link.url.replace('&', "&amp;"))) {
                    return None;
                }
                let card = div()
                    .id(card_group.clone())
                    .group(card_group.clone())
                    .relative()
                    .mt(px(6.))
                    .map(|d| if slim { d.max_w(px(420f32.min(room))) } else { d.w(px(360f32.min(room))) })
                    .max_w_full()
                    .rounded(px(8.))
                    .overflow_hidden()
                    .border_1()
                    .border_color(t.border)
                    .bg(t.inset)
                    .cursor_pointer()
                    .hover(move |d| d.bg(hover_bg))
                    .on_click(move |_, _, cx| cx.open_url(&open_url))
                    // On one of ours, a cross in the corner takes the
                    // preview off the message (for everyone), as the
                    // official client's does; under the pointer only, so a
                    // sent message doesn't read as a draft.
                    .when(msg.from_me && !msg.pending, |d| {
                        d.child(
                            div()
                                .id(SharedString::from(format!("link-x-{}-{n}", msg.id)))
                                .absolute()
                                .top(px(if slim { 3. } else { 6. }))
                                .right(px(if slim { 4. } else { 6. }))
                                .size(px(22.))
                                .rounded_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .bg(t.raised.opacity(0.85))
                                .text_color(t.text_secondary)
                                .hover(|d| d.text_color(t.text))
                                .opacity(0.)
                                .group_hover(card_group.clone(), |d| d.opacity(1.))
                                .child(icon("x", 12., t.text_secondary))
                                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.remove_link_preview(&remove_id, &remove_url, cx);
                                })),
                        )
                    })
                    .children(picture.map(|img| {
                        div()
                            .w_full()
                            .h(px(160.))
                            .bg(t.sidebar_item_background)
                            .child(gpui::img(img).size_full().object_fit(gpui::ObjectFit::Cover))
                    }))
                    .child(if slim {
                        h_flex()
                            .h(px(28.))
                            .pl(px(9.))
                            // Room for the cross on one of ours.
                            .pr(px(if msg.from_me { 30. } else { 10. }))
                            .gap(px(7.))
                            .items_center()
                            .min_w_0()
                            .child(icon("globe", 13., t.text_tertiary))
                            .child(div().min_w_0().truncate().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(t.text).child(link.title.clone()))
                            .child(div().flex_none().text_size(px(11.5)).text_color(t.text_tertiary).child(link.site()))
                    } else {
                        v_flex()
                            .px(px(10.))
                            .py(px(8.))
                            .gap(px(2.))
                            .min_w_0()
                            .child(div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).line_clamp(2).child(link.title.clone()))
                            .when(!link.description.is_empty(), |d| {
                                d.child(div().text_size(px(12.)).text_color(t.text_secondary).line_clamp(2).child(link.description.clone()))
                            })
                            .child(div().text_size(px(11.)).text_color(t.text_ghost).child(link.site()))
                    });
                // The row as wide as what it says.
                Some(if slim { h_flex().child(card).into_any_element() } else { card.into_any_element() })
            })
            .collect()
    }

    /// Take a link's preview off one of our messages: the `links` property
    /// goes back with that link's `previewenabled` false (which is how a
    /// message reads whose sender turned a preview off), and the card goes
    /// here at once.
    pub(super) fn remove_link_preview(&mut self, msg_id: &str, url: &str, cx: &mut Context<Self>) {
        let Some(conv) = chat!(self).selected.clone() else { return };
        let Some(msg) = chat!(self).messages.iter_mut().find(|m| m.id == msg_id) else { return };
        let Some(raw) = msg.links_raw.as_deref() else { return };
        let Ok(mut links) = serde_json::from_str::<serde_json::Value>(raw) else { return };
        let Some(entries) = links.as_array_mut() else { return };
        for entry in entries.iter_mut() {
            let same = entry.get("url").and_then(|u| u.as_str()).map(|u| u.replace("&amp;", "&")) == Some(url.to_string());
            if same {
                entry["previewenabled"] = serde_json::Value::Bool(false);
            }
        }
        let updated = links.to_string();
        msg.links.retain(|l| l.url != url);
        msg.links_raw = Some(updated.clone());
        let client = self.client.clone();
        let id = msg_id.to_string();
        self.spawn_api(
            cx,
            async move { client.set_message_property(&conv, &id, "links", serde_json::Value::String(updated)).await },
            |this, result, _| {
                if let Err(e) = result {
                    log::warn!("link preview not removed: {e:#}");
                    this.status = Some(format!("Couldn't remove the preview: {e}"));
                }
            },
        );
        cx.notify();
    }

    pub(super) fn render_file_cards(&self, msg: &MessageVm, room: f32, t: &Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let hover_bg = t.overlay;
        msg.files
            .iter()
            .enumerate()
            .map(|(n, file)| {
                let (open_url, download) = (file.url.clone(), file.clone());
                let pending = file.url.is_empty();
                let preview = self.file_previews.get(&file.url).cloned();
                // What the card shows of the file, under its name. Each
                // kind has one box, the same while it loads and once it
                // has, so nothing jumps.
                let kind = FilePreview::kind(&file.ext);
                let skeleton = |w: Option<f32>, h: f32, label: String| {
                    div()
                        .map(|d| match w {
                            Some(w) => d.w(px(w)),
                            None => d.w_full(),
                        })
                        .h(px(h))
                        .rounded(px(6.))
                        .bg(t.inset)
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(12.))
                        .text_color(t.text_tertiary)
                        .child(label)
                        .into_any_element()
                };
                // A card is as wide as the pane has room for, and what it
                // shows keeps its shape inside it (less the card's padding
                // and border).
                let inside = |card: f32| card.min(room) - 2. * 11.;
                let image_w = 360f32.min(inside(400.));
                let image_h = 240. * image_w / 360.;
                let video_w = VIDEO_W.min(inside(400.));
                let video_tile = |poster: Option<Arc<gpui::Image>>| {
                    div()
                        .relative()
                        .w(px(video_w))
                        .h(px(VIDEO_H * video_w / VIDEO_W))
                        .rounded(px(6.))
                        .overflow_hidden()
                        .bg(gpui::black())
                        .flex()
                        .items_center()
                        .justify_center()
                        .children(poster.map(|p| gpui::img(p).size_full().object_fit(gpui::ObjectFit::Contain)))
                        .child(
                            div().absolute().inset_0().flex().items_center().justify_center().child(
                                div()
                                    .size(px(56.))
                                    .rounded_full()
                                    .bg(gpui::black().opacity(0.55))
                                    .border_2()
                                    .border_color(gpui::white().opacity(0.9))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(icon("play", 22., gpui::white())),
                            ),
                        )
                        .into_any_element()
                };
                let inline_here = self.video_player.as_ref().is_some_and(|v| v.inline && v.url == file.url);
                let (preview_el, wide): (Option<AnyElement>, bool) = match (&preview, kind) {
                    (Some(FilePreview::Text { lines, .. }), _) => {
                        let first: String = lines.iter().take(8).map(|l| l.as_ref()).collect::<Vec<_>>().join("\n");
                        let more = lines.len() > 8;
                        let shown = if more { format!("{first}\n…") } else { first };
                        (
                            Some(
                                div()
                                    .w_full()
                                    .h(px(TEXT_H))
                                    .overflow_hidden()
                                    .child(self.render_code_block(CodeBlock { msg_id: &msg.id, heading: (Self::heading_key(msg), self.message_heading(msg)), n: 1000 + n, language: Self::preview_language(&file.ext), code: shown, lead: "" }, t, cx))
                                    .into_any_element(),
                            ),
                            true,
                        )
                    }
                    (Some(FilePreview::Image(image)), _) => (
                        Some(
                            div()
                                .w(px(image_w))
                                .h(px(image_h))
                                .rounded(px(6.))
                                .overflow_hidden()
                                .bg(t.inset)
                                .child(gpui::img(image.clone()).size_full().object_fit(gpui::ObjectFit::Contain))
                                .into_any_element(),
                        ),
                        true,
                    ),
                    (Some(FilePreview::Video { .. }), _) if inline_here => {
                        let view = self.video_player.as_ref().expect("checked");
                        (Some(self.render_inline_video(view, video_w, t, cx)), true)
                    }
                    (Some(FilePreview::Video { poster }), _) => (Some(video_tile(poster.clone())), true),
                    (Some(FilePreview::Sheet(book)), _) => (Some(self.render_sheet_card(book, t)), true),
                    (Some(FilePreview::Unavailable(why)), Some(PreviewKind::Text) | Some(PreviewKind::Sheet)) => (Some(skeleton(None, TEXT_H, why.clone())), true),
                    (Some(FilePreview::Unavailable(why)), Some(PreviewKind::Image)) => (Some(skeleton(Some(image_w), image_h, why.clone())), true),
                    (_, Some(PreviewKind::Text) | Some(PreviewKind::Sheet)) => (Some(skeleton(None, TEXT_H, "Loading preview…".into())), true),
                    (_, Some(PreviewKind::Image)) => (Some(skeleton(Some(image_w), image_h, "Loading preview…".into())), true),
                    (_, Some(PreviewKind::Video)) if !pending => (Some(video_tile(None)), true),
                    _ => (None, false),
                };
                // A video plays on a click of its tile, poster or not yet.
                let video = match (&preview, kind) {
                    (Some(FilePreview::Video { poster }), _) => Some((file.clone(), poster.clone())),
                    (_, Some(PreviewKind::Video)) if !pending => Some((file.clone(), None)),
                    _ => None,
                };
                let viewer = match &preview {
                    Some(FilePreview::Text { text, lines, truncated }) => Some(TextViewer {
                        title: file.name.clone(),
                        ext: file.ext.clone(),
                        text: text.clone(),
                        lines: lines.clone(),
                        truncated: *truncated,
                        url: file.url.clone(),
                    }),
                    _ => None,
                };
                let sheet = match &preview {
                    Some(FilePreview::Sheet(book)) => Some(SheetViewer { title: file.name.clone(), ext: file.ext.clone(), url: file.url.clone(), workbook: book.clone(), sheet_ix: 0 }),
                    _ => None,
                };
                let lightbox_key = matches!(preview, Some(FilePreview::Image(_))).then(|| format!("file:{}", file.url));
                // Sending: how far the upload is, as a bar under the name.
                let upload = pending
                    .then(|| chat!(self).upload_progress.get(&format!("{}/{}", msg.id, file.name)))
                    .flatten()
                    .map(|(done, total)| {
                        let done = done.load(std::sync::atomic::Ordering::Relaxed);
                        if *total == 0 { 1.0 } else { (done as f32 / *total as f32).clamp(0., 1.) }
                    });
                let upload_label = match upload {
                    Some(f) if f >= 1. => "Uploaded, sharing…".to_string(),
                    Some(f) => format!("Uploading… {}%", (f * 100.) as u32),
                    None if pending => "Uploading…".to_string(),
                    None => String::new(),
                };
                let header = h_flex()
                    .items_center()
                    .gap(px(10.))
                    .child(icon("file", 22., t.accent))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).truncate().child(file.name.clone()))
                            .child(div().text_size(px(11.)).text_color(t.text_tertiary).child(match &preview {
                                _ if pending => upload_label.clone(),
                                Some(FilePreview::Loading) => "Loading preview…".to_string(),
                                Some(FilePreview::Unavailable(why)) => format!("{} · {why}", file.ext.to_uppercase()),
                                _ if file.ext.is_empty() => "File".to_string(),
                                _ => file.ext.to_uppercase(),
                            })),
                    )
                    .when(!pending, |d| {
                        d.child(
                            div()
                                .id(SharedString::from(format!("file-dl-{}-{n}", msg.id)))
                                .size(px(26.))
                                .rounded(px(6.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .hover(move |d| d.bg(hover_bg))
                                .child(icon("download", 14., t.text_secondary))
                                .tooltip(|window, cx| gpui_component::tooltip::Tooltip::new("Save to Downloads").build(window, cx))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.download_file_card(&download, cx);
                                })),
                        )
                    });
                v_flex()
                    .id(SharedString::from(format!("file-{}-{n}", msg.id)))
                    .mt(px(6.))
                    .w(px(if wide { 400f32 } else { 300. }.min(room)))
                    .max_w_full()
                    .gap(px(8.))
                    .px(px(10.))
                    .py(px(8.))
                    .rounded(px(8.))
                    .bg(t.raised)
                    .border_1()
                    .border_color(t.border)
                    .when(!pending, |d| d.cursor_pointer().hover(move |d| d.bg(hover_bg)))
                    .child(header)
                    .children(upload.map(|f| {
                        div()
                            .w_full()
                            .h(px(4.))
                            .rounded(px(2.))
                            .bg(t.overlay)
                            .child(div().h_full().w(gpui::relative(f)).rounded(px(2.)).bg(t.accent))
                            .into_any_element()
                    }))
                    .children(preview_el)
                    // Click: a text file opens in full here, a picture in the
                    // lightbox, anything else in the browser.
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(view) = &viewer {
                            this.text_viewer = Some(view.clone());
                            uniform_target(&this.viewer_scroll).set_offset(gpui::point(px(0.), px(0.)));
                        } else if let Some(view) = &sheet {
                            this.open_sheet_viewer(view.clone());
                        } else if let Some((card, poster)) = &video {
                            this.open_video(card.clone(), poster.clone(), true, cx);
                            return;
                        } else if let Some(key) = &lightbox_key {
                            this.overlays_pane = this.pane;
                            this.lightbox = Some(key.clone());
                        } else if !open_url.is_empty() {
                            cx.open_url(&open_url);
                            return;
                        }
                        cx.notify();
                    }))
                    .into_any_element()
            })
            .collect()
    }

    /// Save a shared file to Downloads, resolved through the shares API so
    /// the link's own permissions apply.
    pub(super) fn download_file_card(&mut self, file: &crate::util::FileCard, cx: &mut Context<Self>) {
        let client = self.client.clone();
        let (url, name) = (file.url.clone(), file.name.clone());
        self.status = Some(format!("Downloading {name}…"));
        self.status_shown = None;
        self.downloads_active += 1;
        cx.notify();
        self.spawn_api(
            cx,
            async move {
                let (_, _, info) = client.share_link_item(&url).await?;
                let path = unique_path(&downloads_dir(), &name);
                client.download_to_file(&info.download_url, &path).await?;
                Ok(path)
            },
            |this, result, cx| {
                this.downloads_active = this.downloads_active.saturating_sub(1);
                this.status = Some(match result {
                    Ok(path) => format!("Saved {}", path.display()),
                    Err(e) => format!("Download failed: {e:#}"),
                });
                this.status_shown = None;
                cx.notify();
            },
        );
    }

    /// Rendered inline images for a message (only those already fetched).
    /// Each picture is a selection participant copying its placeholder
    /// (see `image_placeholder`); the first carries `lead` (the message's
    /// context) ahead of it in a selection spanning further, when the
    /// pictures are the message.
    pub(super) fn render_msg_images(
        &self,
        msg: &MessageVm,
        t: &Theme,
        max_w: f32,
        lead: Option<String>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let drawn: Vec<(usize, String, AnyElement)> = msg
            .images
            .iter()
            .enumerate()
            .filter_map(|(n, im)| Some((n, im.id.clone(), self.render_msg_image(im, t, max_w, cx)?)))
            .collect();
        drawn
            .into_iter()
            .enumerate()
            .map(|(i, (n, id, el))| {
                let label = Self::image_placeholder(n, msg.images.len());
                let spanning = match (&lead, i) {
                    (Some(lead), 0) => format!("{lead}{label}"),
                    _ => label.clone(),
                };
                self.stand_in(msg, &format!("img-{}-{id}", msg.id), &label, spanning, el)
            })
            .collect()
    }

    /// What a message's `n`th picture (of `count`) copies as: `[Image]`,
    /// or `[Image 1]`, `[Image 2]` when the message has several.
    pub(super) fn image_placeholder(n: usize, count: usize) -> String {
        if count > 1 { format!("[Image {}]", n + 1) } else { "[Image]".to_string() }
    }

    fn render_msg_image(&self, im: &MsgImage, t: &Theme, max_w: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        {
            {
                // Fit the declared size within the same box the image renders
                // at, so a placeholder of that exact size holds the layout
                // steady until the bytes arrive (no scroll jump on load). When
                // the HTML declares no size, fall back to the decoded intrinsic
                // dimensions (available once bytes arrive), else a fixed guess —
                // never zero, so late loads can't insert unreserved height.
                let fit = |(w, h): (f32, f32)| {
                    let scale = (max_w / w).min(420. / h).min(1.0);
                    (w * scale, h * scale)
                };
                // A screenshot or a page is for its words, so it is fitted
                // from its own size, as wide as the column has; a
                // photograph or a GIF keeps the smaller size it was sent at.
                let own = self.msg_image_dims.get(&im.id).copied();
                let ground = self.msg_image_pages.get(&im.id).copied();
                let page = ground.is_some();
                let (w, h) = own.filter(|_| page).or(im.w.zip(im.h)).or(own).map(fit).unwrap_or((max_w, 240.));
                if let Some(url) = &im.url {
                    // Fetched, decoded and (for a GIF) animated by gpui's
                    // image loader; sized from the tag's declared size. The
                    // id matters: the frame index is element state, and
                    // gpui only steps (and requests frames for) an image
                    // that has one. While it loads, the box is blank; when
                    // it cannot be had, the box says so.
                    use gpui::StyledImage as _;
                    let (fallback_bg, fallback_fg) = (t.sidebar_item_background, t.text_tertiary);
                    return Some(
                        div()
                            .w(px(w))
                            .h(px(h))
                            .mt(px(4.))
                            .rounded(px(8.))
                            .overflow_hidden()
                            // A hairline round it: a dark picture doesn't
                            // run into a dark page.
                            .border_1()
                            .border_color(t.border_strong)
                            .bg(t.sidebar_item_background)
                            .child(
                                gpui::img(gpui::SharedUri::from(url.clone()))
                                    .id(SharedString::from(format!("remote-{}", im.id)))
                                    .size_full()
                                    // Its own corners rounded: the box's clip is
                                    // square, so a GIF filling it showed sharp ones.
                                    .rounded(px(8.))
                                    .object_fit(gpui::ObjectFit::Contain)
                                    .with_fallback(move || {
                                        div()
                                            .size_full()
                                            .bg(fallback_bg)
                                            .flex()
                                            .flex_col()
                                            .items_center()
                                            .justify_center()
                                            .gap(px(6.))
                                            .text_size(px(12.))
                                            .text_color(fallback_fg)
                                            .child(icon("image", 20., fallback_fg))
                                            .child("Couldn't load this GIF")
                                            .into_any_element()
                                    }),
                            )
                            .into_any_element(),
                    );
                }
                let oid1 = im.id.clone();
                let oid2 = im.id.clone();
                match self.msg_images.get(&im.id) {
                    Some(image) => Some(
                        div()
                            .id(SharedString::from(format!("img-{}", im.id)))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.overlays_pane = this.pane;
                                this.lightbox = Some(oid1.clone());
                                this.lightbox_view.reset();
                                this.fetch_message_image_fullsize(oid1.clone(), cx);
                                cx.notify();
                            }))
                            // Right-click on the picture itself is the image
                            // menu, not the message's: stop it here so the
                            // bubble's handler doesn't open that one too.
                            .on_mouse_down(
                                gpui::MouseButton::Right,
                                cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                                    this.open_image_menu(oid2.clone(), e.position, cx);
                                    cx.stop_propagation();
                                }),
                            )
                            .w(px(w))
                            .h(px(h))
                            .mt(px(4.))
                            // A hairline round it, as round a picture from
                            // the web: a dark one doesn't run into the page.
                            .rounded(px(8.))
                            .border_1()
                            .border_color(t.border_strong)
                            .relative()
                            // A short strip of a page (a few rows of a
                            // table, cut close): a margin in its own
                            // ground's colour, so its first row doesn't
                            // sit against the frame as if it were cut.
                            .when_some(ground.filter(|_| h < 110.), |d, [r, g, b]| {
                                d.h(px(h + 14.)).py(px(7.)).bg(gpui::rgb((u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b)))
                            })
                            .group(SharedString::from(format!("img-open-{}", im.id)))
                            .child(gpui::img(image.clone()).rounded(px(8.)).size_full())
                            // A mark in its corner that it opens larger.
                            .child(
                                div()
                                    // (One size and place on every picture; a
                                    // thin one has it centred on its height.)
                                    .absolute()
                                    .top(px(((h - 22.) / 2.).clamp(2., 6.)))
                                    .right(px(6.))
                                    .size(px(22.))
                                    .rounded(px(6.))
                                    .bg(gpui::black().opacity(0.7))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    // Under the pointer only: on every picture
                                    // of a thread it was a badge over each.
                                    .opacity(0.)
                                    .group_hover(SharedString::from(format!("img-open-{}", im.id)), |d| d.opacity(1.))
                                    .child(icon("maximize-2", 12., gpui::white())),
                            )
                            .into_any_element(),
                    ),
                    None => Some(
                        div()
                            .w(px(w))
                            .h(px(h))
                            .rounded(px(8.))
                            .mt(px(4.))
                            .bg(t.sidebar_item_background)
                            .into_any_element(),
                    ),
                }
            }
        }
    }

    /// Cursor-anchored zoom, ported from Zed's image viewer: keep the point
    /// under `center` stationary while the scale changes.
    /// 20x), dragging pans, clicking the image toggles fit/2x, clicking the
    /// backdrop dismisses.
    pub(super) fn render_lightbox(&mut self, oid: &str, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The full-resolution rendition once it's here; the inline one until then.
        let (image, dims) = match self.msg_images_full.get(oid) {
            Some(full) => (Some(full.clone()), self.msg_image_full_dims.get(oid).copied()),
            None => (self.msg_images.get(oid).cloned(), self.msg_image_dims.get(oid).copied()),
        };
        let viewport = window.viewport_size();
        let (vw, vh) = (f32::from(viewport.width), f32::from(viewport.height));
        // Fit the intrinsic size into 92% of the window, then apply zoom.
        let (iw, ih) = dims.unwrap_or((1280., 960.));
        let fit = (vw * 0.92 / iw).min(vh * 0.92 / ih).min(1.0);
        let scale = fit * self.lightbox_view.zoom;
        let (w, h) = (iw * scale, ih * scale);
        let (pan_x, pan_y) = self.lightbox_view.pan;
        let menu_oid = oid.to_string();
        crate::ui::motion::modal_in("lightbox-in", div()
            .id("lightbox")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .overflow_hidden()
            .bg(gpui::hsla(0., 0., 0., 0.75))
            .occlude()
            .when(self.lightbox_view.dragging(), |d| d.cursor_grabbing())
            .children(self.render_toast(0., cx))
            .on_click(cx.listener(|this, _, _, cx| {
                // A pan that happens to end over the backdrop is not a dismiss.
                if !this.lightbox_view.dragged {
                    this.close_layer(overlay::Layer::Lightbox, cx);
                }
                this.lightbox_view.dragged = false;
                cx.notify();
            }))
            .on_scroll_wheel(cx.listener(move |this, e: &gpui::ScrollWheelEvent, _, cx| {
                this.lightbox_view.wheel(&e.delta, (f32::from(e.position.x), f32::from(e.position.y)), (0., 0.), (vw, vh));
                cx.notify();
            }))
            .on_pinch(cx.listener(move |this, e: &gpui::PinchEvent, _, cx| {
                let zoom = this.lightbox_view.zoom * (1.0 + e.delta);
                this.lightbox_view.set_zoom(zoom, Some((f32::from(e.position.x), f32::from(e.position.y))), (0., 0.), (vw, vh));
                cx.notify();
            }))
            .on_mouse_move(cx.listener(|this, e: &gpui::MouseMoveEvent, _, cx| {
                if this.lightbox_view.drag_to((f32::from(e.position.x), f32::from(e.position.y))) {
                    cx.notify();
                }
            }))
            .on_mouse_up(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, _| this.lightbox_view.end_drag()),
            )
            .children(image.map(|image| {
                div()
                    .id("lightbox-img")
                    .on_mouse_down(
                        gpui::MouseButton::Right,
                        cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                            this.open_image_menu(menu_oid.clone(), e.position, cx);
                            cx.stop_propagation();
                        }),
                    )
                    .relative()
                    .left(px(pan_x))
                    .top(px(pan_y))
                    .w(px(w))
                    .h(px(h))
                    .flex_none()
                    .map(|d| {
                        if self.lightbox_view.dragging() {
                            d.cursor_grabbing()
                        } else if self.lightbox_view.zoomed() {
                            d.cursor_grab()
                        } else {
                            d.cursor_pointer()
                        }
                    })
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|this, e: &gpui::MouseDownEvent, _, cx| {
                            this.lightbox_view.begin_drag((f32::from(e.position.x), f32::from(e.position.y)));
                            cx.notify();
                        }),
                    )
                    // Click listeners run before the overlay's mouse-up in the
                    // bubble, so the drag must also be cleared here — otherwise
                    // stop_propagation would leave the pan stuck to the cursor.
                    .on_click(cx.listener(move |this, e: &gpui::ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.lightbox_view.end_drag();
                        // A drag that ends here is a pan, not a toggle request.
                        if !this.lightbox_view.dragged {
                            let p = e.position();
                            this.lightbox_view.toggle((f32::from(p.x), f32::from(p.y)), (0., 0.), (vw, vh));
                        }
                        this.lightbox_view.dragged = false;
                        cx.notify();
                    }))
                    .child(gpui::img(image).size_full().rounded(px(6.)))
            })))
    }
}

/// A decoded image from PNG or GIF bytes (custom emoji come as either).
pub(super) fn image_from_bytes(bytes: Vec<u8>) -> Arc<gpui::Image> {
    let format = if bytes.starts_with(b"GIF8") { gpui::ImageFormat::Gif } else { gpui::ImageFormat::Png };
    Arc::new(gpui::Image::from_bytes(format, bytes))
}

/// Read an image's intrinsic pixel dimensions from its header bytes.
pub(super) fn image_dimensions(bytes: &[u8]) -> Option<(f32, f32)> {
    image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()
        .map(|(w, h)| (w as f32, h as f32))
}

/// The ground of a picture that reads as a page (a screenshot, a document,
/// a table): half of it or more is one flat colour, as a photograph's
/// seldom is, and that colour is what comes back. From a coarse grid of
/// its pixels, each colour rounded so a JPEG's noise counts as one (the
/// two fullest bins together: a ground can sit on a bin's edge).
pub(super) fn page_ground(bytes: &[u8]) -> Option<[u8; 3]> {
    let image = image::load_from_memory(bytes).ok()?.to_rgb8();
    let (w, h) = image.dimensions();
    if w < 200 || h < 40 {
        return None;
    }
    // Per bin: how many pixels, and their colours' sum.
    let mut bins: std::collections::HashMap<[u8; 3], (u32, [u32; 3])> = std::collections::HashMap::new();
    let mut total = 0u32;
    for y in (0..h).step_by((h / 48).max(1) as usize) {
        for x in (0..w).step_by((w / 64).max(1) as usize) {
            let [r, g, b] = image.get_pixel(x, y).0;
            let (count, sum) = bins.entry([r >> 4, g >> 4, b >> 4]).or_default();
            *count += 1;
            for (sum, part) in sum.iter_mut().zip([r, g, b]) {
                *sum += u32::from(part);
            }
            total += 1;
        }
    }
    let mut fullest: Vec<(u32, [u32; 3])> = bins.into_values().collect();
    fullest.sort_unstable_by(|a, b| b.0.cmp(&a.0));
    let (count, sum) = *fullest.first()?;
    let flat = fullest.iter().take(2).map(|(count, _)| count).sum::<u32>() * 2 >= total;
    flat.then(|| sum.map(|part| (part / count.max(1)) as u8))
}

#[cfg(test)]
mod page_tests {
    use super::page_ground;

    fn png(pixel: impl Fn(u32, u32) -> [u8; 3]) -> Vec<u8> {
        let image = image::RgbImage::from_fn(320, 200, |x, y| image::Rgb(pixel(x, y)));
        let mut bytes = Vec::new();
        image::DynamicImage::ImageRgb8(image).write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png).ok();
        bytes
    }

    /// Words on a flat ground are a page; a picture of many colours is not.
    #[test]
    fn a_flat_ground_is_a_page_and_a_photograph_is_not() {
        assert_eq!(page_ground(&png(|x, y| if y % 20 < 3 && x % 7 < 4 { [230, 230, 230] } else { [12, 12, 14] })), Some([12, 12, 14]));
        assert_eq!(page_ground(&png(|x, y| [(x * 255 / 320) as u8, (y * 255 / 200) as u8, ((x + y) % 256) as u8])), None);
        assert_eq!(page_ground(b"not a picture"), None);
    }
}

/// Guess an image format from magic bytes; defaults to JPEG.
pub(super) fn guess_image_format(bytes: &[u8]) -> gpui::ImageFormat {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        gpui::ImageFormat::Png
    } else if bytes.starts_with(b"GIF") {
        gpui::ImageFormat::Gif
    } else if bytes.starts_with(&[0x52, 0x49, 0x46, 0x46]) {
        gpui::ImageFormat::Webp
    } else {
        gpui::ImageFormat::Jpeg
    }
}
