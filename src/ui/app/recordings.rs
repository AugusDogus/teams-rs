use super::*;

impl AppRoot {
    /// A meeting recording message as the official client's tile: the
    /// thumbnail under a play badge, then the title and duration; clicking
    /// opens the recording in the browser (SharePoint plays it there).
    /// A meeting recording in the chat, as the official client's card: the
    /// title and when, a View recap button, and under "Content" a
    /// Transcript chip beside the thumbnail. Everything opens the recap.
    pub(super) fn render_recording_card(&self, msg: &MessageVm, card: &RecordingCard, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let thumb = card.thumbnail_id.as_ref().and_then(|id| self.msg_images.get(id)).cloned();
        let hover_bg = t.overlay;
        let (c_recap, c_chip, c_thumb) = (card.clone(), card.clone(), card.clone());
        let (w_recap, w_chip, w_thumb) = (msg.time.clone(), msg.time.clone(), msg.time.clone());
        let mut tile = div()
            .id(SharedString::from(format!("rec-tile-{}", msg.id)))
            .relative()
            .w(px(108.))
            .h(px(60.))
            .rounded(px(6.))
            .overflow_hidden()
            .flex_none()
            .bg(t.overlay)
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.open_recap(&c_thumb, &w_thumb, cx)));
        tile = match thumb {
            Some(img) => tile.child(gpui::img(img).size_full().object_fit(gpui::ObjectFit::Cover)),
            None => tile.child(div().size_full().flex().items_center().justify_center().child(icon("video", 18., t.text_ghost))),
        };
        tile = tile.when_some(card.duration.clone(), |d, dur| {
            d.child(
                div()
                    .absolute()
                    .right(px(4.))
                    .bottom(px(4.))
                    .px(px(4.))
                    .rounded(px(3.))
                    .bg(gpui::black().opacity(0.65))
                    .text_size(px(10.))
                    .text_color(gpui::white())
                    .child(dur),
            )
        });
        v_flex()
            .w(px(440.))
            .p(px(14.))
            .gap(px(12.))
            .rounded(px(10.))
            .bg(t.raised)
            .border_1()
            .border_color(t.border)
            .child(
                h_flex()
                    .items_start()
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        v_flex()
                            .min_w_0()
                            .gap(px(2.))
                            .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child(self.text_with_names(&card.title)))
                            .child(div().text_size(px(12.)).text_color(t.text_tertiary).child(match &card.duration {
                                Some(d) => format!("{} · {}", msg.time, d),
                                None => msg.time.clone(),
                            })),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("rec-recap-{}", msg.id)))
                            .flex_none()
                            .h(px(30.))
                            .px(px(12.))
                            .rounded(px(7.))
                            .flex()
                            .items_center()
                            .bg(t.accent)
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(gpui::white())
                            .cursor_pointer()
                            .active(|d| d.opacity(0.8))
                            .child("View recap")
                            .on_click(cx.listener(move |this, _, _, cx| this.open_recap(&c_recap, &w_recap, cx))),
                    ),
            )
            .child(div().h(px(1.)).bg(t.border))
            .child(div().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(t.text_secondary).child("Content"))
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        div()
                            .id(SharedString::from(format!("rec-chip-{}", msg.id)))
                            .h(px(30.))
                            .px(px(10.))
                            .rounded(px(7.))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .border_1()
                            .border_color(t.border_strong)
                            .text_size(px(12.5))
                            .text_color(t.text)
                            .cursor_pointer()
                            .hover(move |d| d.bg(hover_bg))
                            .active(|d| d.opacity(0.7))
                            .child(icon("reply", 13., t.text_secondary))
                            .child("Transcript")
                            .on_click(cx.listener(move |this, _, _, cx| this.open_recap(&c_chip, &w_chip, cx))),
                    )
                    .child(tile),
            )
            .into_any_element()
    }

    /// The SharePoint host a recording lives on, from its Play link.
    pub(super) fn recording_host(card: &RecordingCard) -> Option<String> {
        card.href.strip_prefix("https://")?.split('/').next().map(str::to_string)
    }

    /// Fetch a recording's transcript (through its share link, the drive
    /// item, and its first transcript track) unless it's cached.
    pub(super) fn fetch_transcript(&mut self, card: &RecordingCard, cx: &mut Context<Self>) {
        if self.transcripts.contains_key(&card.href) {
            return;
        }
        let Some(host) = Self::recording_host(card) else { return };
        let client = self.client.clone();
        let href = card.href.clone();
        let key = card.href.clone();
        self.spawn_api(
            cx,
            async move {
                let (drive, item, _) = client.share_link_item(&href).await?;
                let tracks = client.drive_item_transcripts(&host, &drive, &item).await?;
                let track = tracks.first().context("this recording has no transcript")?;
                client.transcript_vtt(&host, &drive, &item, &track.id).await
            },
            move |this, result, cx| {
                match result {
                    Ok(vtt) => {
                        this.transcripts.insert(key.clone(), crate::util::parse_vtt(&vtt));
                        if let Some(view) = this.recap.as_mut().filter(|v| v.card.href == key) {
                            view.loading = false;
                        }
                    }
                    Err(e) => {
                        if let Some(view) = this.recap.as_mut().filter(|v| v.card.href == key) {
                            view.loading = false;
                            view.error = Some(format!("{e:#}"));
                        }
                    }
                }
                cx.notify();
            },
        );
    }

    pub(super) fn open_recap(&mut self, card: &RecordingCard, when: &str, cx: &mut Context<Self>) {
        let cached = self.transcripts.contains_key(&card.href);
        self.recap = Some(RecapView { card: card.clone(), when: when.to_string(), loading: !cached, error: None });
        self.fetch_transcript(card, cx);
        cx.notify();
    }

    /// Save the recording's video to Downloads, telling the toast how it went.
    pub(super) fn download_recording(&mut self, card: &RecordingCard, cx: &mut Context<Self>) {
        let client = self.client.clone();
        let href = card.href.clone();
        let fallback = format!("{}.mp4", card.title.replace('/', "-"));
        let name = card.file_name.clone().unwrap_or(fallback);
        self.status = Some(format!("Downloading {name}…"));
        self.status_shown = None;
        self.downloads_active += 1;
        cx.notify();
        self.spawn_api(
            cx,
            async move {
                let (_, _, info) = client.share_link_item(&href).await?;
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

    /// Save the transcript as a WebVTT file in Downloads.
    pub(super) fn download_transcript(&mut self, card: &RecordingCard, cx: &mut Context<Self>) {
        let Some(host) = Self::recording_host(card) else { return };
        let client = self.client.clone();
        let href = card.href.clone();
        let name = format!("{}.vtt", card.title.replace('/', "-"));
        self.status = Some(format!("Downloading {name}…"));
        self.status_shown = None;
        self.downloads_active += 1;
        cx.notify();
        self.spawn_api(
            cx,
            async move {
                let (drive, item, _) = client.share_link_item(&href).await?;
                let tracks = client.drive_item_transcripts(&host, &drive, &item).await?;
                let track = tracks.first().context("this recording has no transcript")?;
                let vtt = client.transcript_vtt(&host, &drive, &item, &track.id).await?;
                let path = unique_path(&downloads_dir(), &name);
                tokio::fs::write(&path, vtt).await.with_context(|| format!("writing {}", path.display()))?;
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

    /// The recap: the recording (its thumbnail, playing in the browser) with
    /// Watch and Download beside it, and the transcript with search and
    /// Download in a pane on the right.
    pub(super) fn render_recap(&self, view: &RecapView, cx: &mut Context<Self>) -> AnyElement {
        let t = Theme::current(cx);
        let hover_bg = t.overlay;
        let card = &view.card;
        let button = |id: &'static str, label: &'static str, glyph: &'static str, filled: bool| {
            div()
                .id(id)
                .h(px(30.))
                .px(px(12.))
                .rounded(px(7.))
                .flex()
                .items_center()
                .gap(px(7.))
                .text_size(px(13.))
                .cursor_pointer()
                .active(|d| d.opacity(0.75))
                .map(|d| {
                    if filled {
                        d.bg(t.accent).text_color(gpui::white()).font_weight(FontWeight::SEMIBOLD).child(icon(glyph, 13., gpui::white()))
                    } else {
                        d.bg(t.sidebar_item_background).text_color(t.text).hover(move |d| d.bg(hover_bg)).child(icon(glyph, 13., t.text_secondary))
                    }
                })
                .child(label)
        };
        let thumb = card.thumbnail_id.as_ref().and_then(|id| self.msg_images.get(id)).cloned();
        let poster = thumb.clone();
        let href = card.href.clone();
        let mut player = div()
            .id("recap-player")
            .relative()
            .w_full()
            .h(px(420.))
            .rounded(px(10.))
            .overflow_hidden()
            .bg(gpui::black())
            .cursor_pointer()
            .on_click({
                let href = href.clone();
                move |_, _, cx| cx.open_url(&href)
            });
        player = match thumb {
            Some(img) => player.child(gpui::img(img).size_full().object_fit(gpui::ObjectFit::Contain)),
            None => player.child(div().size_full().flex().items_center().justify_center().child(icon("video", 40., t.text_ghost))),
        };
        player = player.child(
            div().absolute().inset_0().flex().items_center().justify_center().child(
                div()
                    .size(px(72.))
                    .rounded_full()
                    .bg(gpui::black().opacity(0.6))
                    .border_2()
                    .border_color(gpui::white().opacity(0.9))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(div().text_size(px(28.)).text_color(gpui::white()).child("▶")),
            ),
        );
        let (c_watch, c_video, c_vtt) = (card.clone(), card.clone(), card.clone());
        let play_here = crate::util::FileCard {
            name: card.file_name.clone().unwrap_or_else(|| format!("{}.mp4", card.title)),
            ext: "mp4".into(),
            url: card.href.clone(),
        };
        let video_side = v_flex()
            .flex_1()
            .min_w_0()
            .gap(px(14.))
            .child(player)
            .child(
                h_flex()
                    .gap(px(8.))
                    .child(button("recap-play", "Play here", "play", true).on_click(cx.listener(move |this, _, _, cx| this.open_video(play_here.clone(), poster.clone(), false, cx))))
                    .child(button("recap-watch", "Watch in browser", "video", false).on_click(cx.listener(move |_, _, _, cx| cx.open_url(&c_watch.href))))
                    .child(button("recap-dl-video", "Download video", "image", false).on_click(cx.listener(move |this, _, _, cx| this.download_recording(&c_video, cx)))),
            )
            .child(
                div().text_size(px(12.5)).text_color(t.text_tertiary).child(match &card.duration {
                    Some(d) => format!("Recorded {} · {} · Playback runs in your browser.", view.when, d),
                    None => format!("Recorded {} · Playback runs in your browser.", view.when),
                }),
            );
        let query = self.recap_search.read(cx).value().trim().to_lowercase();
        let cues = self.transcripts.get(&card.href);
        let mut list = v_flex().id("recap-transcript").flex_1().min_h_0().overflow_y_scroll().px(px(14.)).py(px(10.)).gap(px(12.));
        if view.loading {
            list = list.child(div().text_size(px(13.)).text_color(t.text_tertiary).child("Loading the transcript…"));
        } else if let Some(err) = &view.error {
            list = list.child(div().text_size(px(13.)).text_color(t.danger).child(err.clone()));
        } else if let Some(cues) = cues {
            let shown: Vec<(usize, &crate::util::VttCue)> = cues
                .iter()
                .enumerate()
                .filter(|(_, c)| query.is_empty() || c.text.to_lowercase().contains(&query) || c.speaker.as_deref().is_some_and(|sp| sp.to_lowercase().contains(&query)))
                .collect();
            if shown.is_empty() {
                list = list.child(div().text_size(px(13.)).text_color(t.text_tertiary).child(if cues.is_empty() { "The transcript is empty." } else { "Nothing matches." }));
            }
            for (n, cue) in shown {
                let name = cue.speaker.clone().unwrap_or_else(|| "Unknown".into());
                let id = self.names.iter().find(|(_, v)| **v == name).map(|(k, _)| k.clone());
                list = list.child(
                    h_flex()
                        .items_start()
                        .gap(px(10.))
                        .child(div().pt(px(1.)).child(self.look().avatar_el(&self.shown_name(&name), &name, id.as_deref(), 26.)))
                        .child(
                            v_flex()
                                .min_w_0()
                                .flex_1()
                                .gap(px(2.))
                                .child(
                                    h_flex()
                                        .gap(px(8.))
                                        .items_baseline()
                                        .child(div().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child(self.name_el(&name)))
                                        .child(div().text_size(px(11.)).text_color(t.text_ghost).child(cue.start.clone())),
                                )
                                .child(
                                    div().text_size(px(13.)).text_color(t.text_secondary).child(
                                        TextView::html(SharedString::from(format!("vtt-{}-{n}", card.href.len())), escape_text(&cue.text)).selectable(true),
                                    ),
                                ),
                        ),
                );
            }
        }
        let transcript_side = v_flex()
            .w(px(400.))
            .flex_none()
            .h_full()
            .rounded(px(10.))
            .overflow_hidden()
            .border_1()
            .border_color(t.border)
            .bg(t.inset)
            .child(
                v_flex()
                    .px(px(14.))
                    .pt(px(12.))
                    .pb(px(10.))
                    .gap(px(10.))
                    .border_b_1()
                    .border_color(t.border)
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).child("Transcript"))
                            .child(button("recap-dl-vtt", "Download", "paperclip", false).on_click(cx.listener(move |this, _, _, cx| this.download_transcript(&c_vtt, cx)))),
                    )
                    .child(
                        div()
                            .h(px(30.))
                            .px(px(9.))
                            .rounded(px(7.))
                            .border_1()
                            .border_color(t.border_strong)
                            .bg(t.raised)
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .child(icon("search", 13., t.text_tertiary))
                            .child(div().flex_1().min_w_0().child(Input::new(&self.recap_search).appearance(false))),
                    ),
            )
            .child(list);
        let panel = v_flex()
            .id("recap-panel")
            .w(px(1140.))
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
                    .px(px(18.))
                    .h(px(50.))
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(t.border)
                    .child(
                        h_flex()
                            .gap(px(10.))
                            .items_center()
                            .child(icon("video", 16., t.accent))
                            .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(self.text_with_names(&card.title)))
                            .child(div().text_size(px(12.5)).text_color(t.text_tertiary).child(view.when.clone())),
                    )
                    .child(
                        div()
                            .id("recap-close")
                            .size(px(26.))
                            .rounded(px(6.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(move |d| d.bg(hover_bg))
                            .child(icon("x", 14., t.text_secondary))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.close_layer(overlay::Layer::Recap, cx);
                            })),
                    ),
            )
            .child(h_flex().flex_1().min_h_0().p(px(18.)).gap(px(18.)).items_start().child(video_side).child(transcript_side));
        overlay::Overlay::modal("recap").render(
            panel.into_any_element(),
            overlay::Layer::Recap,
            cx,
        )
    }

    /// Fetch the thumbnails of the loaded transcript's recording cards: AMS
    /// objects like message images, through their thumbnail rendition.
    pub(super) fn fetch_recording_thumbs(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<String> = chat!(self)
            .messages
            .iter()
            .filter_map(|m| m.recording.as_ref()?.thumbnail_id.clone())
            .collect();
        for oid in ids {
            if !self.msg_images_requested.insert(oid.clone()) {
                continue;
            }
            if let Some(bytes) = store::load_image(&format!("msgimg-{oid}")) {
                let fmt = guess_image_format(&bytes);
                self.msg_images.insert(oid, Arc::new(gpui::Image::from_bytes(fmt, bytes)));
                continue;
            }
            let client = self.client.clone();
            let fetch_id = oid.clone();
            self.spawn_api(
                cx,
                async move { client.fetch_object_thumbnail(&fetch_id).await },
                move |this, result, cx| {
                    if let Ok(Some(bytes)) = result {
                        store::save_image(&format!("msgimg-{oid}"), &bytes);
                        let fmt = guess_image_format(&bytes);
                        this.msg_images.insert(oid.clone(), Arc::new(gpui::Image::from_bytes(fmt, bytes)));
                        cx.notify();
                    }
                },
            );
        }
    }
}
