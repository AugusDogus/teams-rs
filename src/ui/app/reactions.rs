use super::*;
pub(super) use teams_model::reactions::{reaction_fallback, reaction_key, REACTION_SET};

impl AppRoot {
    /// Fetch (and transcode) animated artwork for the emoji-only messages
    /// currently in the transcript. Cached on disk as ready-to-play GIFs.
    pub(super) fn fetch_emoji_anims(&mut self, cx: &mut Context<Self>) {
        let keys: Vec<String> = chat!(self)
            .messages
            .iter()
            .flat_map(|m| m.only_emoji.iter().cloned())
            .collect();
        for key in keys {
            self.fetch_emoji_anim(key, cx);
        }
        // Every emoji in a message's words moves too, where it has an
        // animation: its picture's address is given its frames.
        let chat = &chat!(self);
        let stills: Vec<String> =
            chat.messages.iter().chain(chat.channel_threads.values().flatten()).flat_map(|m| super::html::emoticon_picture_urls(&m.html)).filter(|still| !self.inline_emoji_requested.contains(*still)).map(str::to_string).collect();
        for still in stills {
            self.fetch_inline_emoji(still, cx);
        }
    }

    /// The animation of the emoji whose still picture is at `still`, once:
    /// its sprite sheet from the disk cache, else fetched, as frames the
    /// text renderer draws in the picture's place
    /// (`gpui_component::text::InlineImages`), alpha kept, so it sits on
    /// any bubble. The official client plays each emoji of a message
    /// (twice, by Augie's tenant's setting, and again under the pointer);
    /// here it loops while the window is active, by Augie's choice
    /// (2026-12-03). Most emoji have no animation (a sheet of one frame:
    /// 26 of 45 sampled that day), and keep their still picture.
    fn fetch_inline_emoji(&mut self, still: String, cx: &mut Context<Self>) {
        if !self.inline_emoji_requested.insert(still.clone()) {
            return;
        }
        let Some(sheet) = super::html::emoticon_anim_url(&still) else { return };
        let cache_key = format!("emojistrip-{}", sheet.rsplit("/emoticons/").next().unwrap_or(&sheet).replace('/', "-"));
        let client = self.client.clone();
        self.spawn_api(
            cx,
            async move {
                let strip = match store::load_image(&cache_key) {
                    Some(strip) => strip,
                    None => {
                        let strip = client.fetch_public(&sheet).await?;
                        store::save_image(&cache_key, &strip);
                        strip
                    }
                };
                emoji_strip_to_frames(&strip)
            },
            move |_, frames, cx| {
                let Ok(frames) = frames else { return };
                if frames.frame_count() > 1 {
                    cx.default_global::<gpui_component::text::InlineImages>().0.insert(still.into(), frames);
                    cx.notify();
                }
            },
        );
    }

    /// One emoji's animated artwork, once: from the disk cache, else fetched
    /// and transcoded. Kept for the transcript and given to the composers'
    /// styler as well.
    pub(super) fn fetch_emoji_anim(&mut self, key: String, cx: &mut Context<Self>) {
        if !self.emoji_anim_requested.insert(key.clone()) {
            return;
        }
        let t = Theme::current(cx);
        let matte = {
            let rgba = gpui::Rgba::from(t.canvas);
            [
                (rgba.r * 255.) as u8,
                (rgba.g * 255.) as u8,
                (rgba.b * 255.) as u8,
            ]
        };
        let cache_key = format!("emojianim-{key}-{}", if t.is_dark { "d" } else { "l" });
        if let Some(bytes) = store::load_image(&cache_key) {
            self.take_emoji_anim(key, Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Gif, bytes)), cx);
            return;
        }
        let client = self.client.clone();
        let fetch_key = key.clone();
        let pane = self.pane;
        self.spawn_api(
            cx,
            async move {
                let url = super::html::emoticon_asset_url(&fetch_key, "40_anim_f");
                let strip = client.fetch_public(&url).await?;
                emoji_strip_to_gif(&strip, matte)
            },
            move |this, result, cx| {
                this.enter(pane);
                if let Ok(gif) = result {
                    store::save_image(&cache_key, &gif);
                    reflow_log(&format!("emoji anim loaded (network) {key}"));
                    this.take_emoji_anim(key, Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Gif, gif)), cx);
                }
            },
        );
    }

    fn take_emoji_anim(&mut self, key: String, image: Arc<gpui::Image>, cx: &mut Context<Self>) {
        self.emoji_art.borrow_mut().set_anim(&key, image.clone());
        self.emoji_anim.insert(key, image);
        // The composers draw the picture on their next paint.
        for pane in Pane::ALL {
            self.panes[pane as usize].input.update(cx, |_, cx| cx.notify());
        }
        cx.notify();
    }

    pub(in crate::ui) fn toggle_reaction(&mut self, msg_id: &str, key: &str, on: bool, cx: &mut Context<Self>) {
        let Some(loc) = self.locate_by_id(msg_id) else { return };
        let Some(conv_id) = self.loc_conv(&loc) else { return };
        if on {
            *self.reaction_usage.entry(key.to_string()).or_insert(0) += 1;
            store::save("reaction-usage.json", &self.reaction_usage);
            self.note_recent_reaction(key, cx);
        }
        let msg = match &loc {
            MsgLoc::Feed(ix) => chat!(self).messages.get_mut(*ix),
        };
        if let Some(msg) = msg {
            match msg.reactions.iter_mut().find(|(k, ..)| k == key) {
                Some((_, count, mine)) => {
                    if on && !*mine {
                        *count += 1;
                        *mine = true;
                    } else if !on && *mine {
                        *count = count.saturating_sub(1);
                        *mine = false;
                    }
                }
                None if on => msg.reactions.push((key.to_string(), 1, true)),
                None => {}
            }
            msg.reactions.retain(|(_, count, _)| *count > 0);
            cx.notify();
        }
        let client = self.client.clone();
        let (msg_id, key) = (msg_id.to_string(), key.to_string());
        let pane = self.pane;
        self.spawn_api(
            cx,
            async move { client.set_reaction(&conv_id, &msg_id, &key, on).await },
            move |this, result, cx| {
                this.enter(pane);
                if let Err(e) = result {
                    log::warn!("reaction not saved: {e:#}");
                }
                this.load_messages(true, cx);
            },
        );
    }

    /// The any-emoji reaction picker: a search box over the whole Fluent
    /// catalog and the tenant's custom emoji, sectioned like the official
    /// client's, anchored where the smiley was clicked.
    pub(super) fn render_reaction_picker(&self, msg_id: String, pos: gpui::Point<Pixels>, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::current(cx);
        let hover_bg = t.overlay;
        let mine = self.my_reactions(&msg_id);
        let rows = std::rc::Rc::new(self.emoji_picker_rows(&mine, msg_id == COMPOSER_PICKER));
        let app = cx.entity();
        let grid = gpui::uniform_list("emoji-picker-grid", rows.len(), {
            let rows = rows.clone();
            move |range, _window, _cx| {
                range
                    .map(|ix| match &rows[ix] {
                        PickerRow::Header(title) => div()
                            .h(px(PICKER_ROW))
                            .px(px(4.))
                            .flex()
                            .items_end()
                            .pb(px(4.))
                            .text_size(px(11.))
                            .text_color(t.text_tertiary)
                            .child(title.clone())
                            .into_any_element(),
                        PickerRow::Cells(cells) => {
                            let mut r = h_flex().h(px(PICKER_ROW)).gap(px(2.));
                            for cell in cells {
                                let face: AnyElement = match &cell.art {
                                    PickerArt::Image(img) => gpui::img(img.clone()).size(px(24.)).into_any_element(),
                                    PickerArt::Cdn(url) => {
                                        gpui::img(gpui::SharedUri::from(url.clone())).size(px(24.)).into_any_element()
                                    }
                                    PickerArt::Pending => div().size(px(24.)).into_any_element(),
                                    PickerArt::Add => icon("plus", 18., t.text_secondary).into_any_element(),
                                };
                                let (app, msg_id, key, on) = (app.clone(), msg_id.clone(), cell.key.clone(), cell.on);
                                r = r.child(
                                    div()
                                        .size(px(32.))
                                        .rounded(px(6.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .when(on, |d| d.bg(hover_bg))
                                        .hover(move |d| d.bg(hover_bg))
                                        .child(face)
                                        .on_mouse_down(gpui::MouseButton::Left, move |_, _, cx| {
                                            app.update(cx, |this, cx| {
                                                this.close_layer(overlay::Layer::ReactionPicker, cx);
                                                if key == ADD_CUSTOM_EMOJI {
                                                    this.pick_custom_emoji_picture(cx);
                                                } else if msg_id == COMPOSER_PICKER {
                                                    this.insert_emoji_into_composer(&key, cx);
                                                } else {
                                                    this.toggle_reaction(&msg_id, &key, !on, cx);
                                                }
                                            });
                                        }),
                                );
                            }
                            r.into_any_element()
                        }
                    })
                    .collect()
            }
        })
        .track_scroll(&self.emoji_scroll)
        .size_full();
        let emoji_target = uniform_target(&self.emoji_scroll);
        let grid = div()
            .id("emoji-picker-scroll")
            .relative()
            .w_full()
            .h(px(PICKER_GRID_H))
            .on_scroll_wheel(cx.listener(|this, e: &gpui::ScrollWheelEvent, window, cx| {
                this.emoji_smooth.on_wheel(&uniform_target(&this.emoji_scroll), e, window.viewport_size(), true);
                cx.notify();
            }))
            .map(|d| self.autoscroll_on_middle_click(d, &emoji_target, cx))
            .child(grid)
            .child(crate::ui::scrollbar::vertical(&emoji_target, &self.emoji_bar));
        let panel = v_flex()
            .w(px(PICKER_W))
            .map(|d| t.glass(d))
            .rounded(px(10.))
            .occlude()
            .child(self.pane_scope(self.pane, cx))
            .child(
                h_flex()
                    .px(px(10.))
                    .py(px(4.))
                    .gap(px(6.))
                    .items_center()
                    .border_b_1()
                    .border_color(t.border)
                    .child(icon("search", 14., t.text_tertiary))
                    .child(div().flex_1().child(Input::new(&self.emoji_search).appearance(false))),
            )
            .child(div().p(px(6.)).child(grid))
            .on_mouse_move(cx.listener(|_, _, _, cx| cx.notify()))
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation());
        overlay::Overlay::popover("reaction-picker", pos, 60).render(
            panel.into_any_element(),
            overlay::Layer::ReactionPicker,
            cx,
        )
    }

    /// Reaction badges under a message; hovering one lists who reacted.
    pub(super) fn render_reactions(&self, msg: &MessageVm, t: Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let mut row = h_flex().gap(px(4.));
        for (key, count, mine) in &msg.reactions {
            let open = chat!(self).reaction_hover.is_open()
                && chat!(self).reaction_hover_key.as_ref().is_some_and(|(m, k)| *m == msg.id && k == key);
            // Nothing to learn from a list of just me.
            let people: Vec<(String, String)> = msg
                .reaction_users
                .get(key)
                .filter(|ids| ids.iter().any(|id| *id != self.my_id))
                .map(|ids| {
                    ids.iter()
                        .map(|id| {
                            let name = if *id == self.my_id {
                                "You".to_string()
                            } else {
                                self.names.get(id).cloned().unwrap_or_else(|| "Unknown".into())
                            };
                            (id.clone(), name)
                        })
                        .collect()
                })
                .unwrap_or_default();
            let (toggle_msg, toggle_key, was_mine) = (msg.id.clone(), key.clone(), *mine);
            let (hover_msg, hover_key) = (msg.id.clone(), key.clone());
            let (move_msg, move_key) = (msg.id.clone(), key.clone());
            let badge = h_flex()
                .id(SharedString::from(format!("rx-{}-{}", msg.id, key)))
                .a11y_toggle(format!("{key}, {count}"), *mine)
                .relative()
                .gap(px(3.))
                .items_center()
                .px(px(7.))
                .py(px(2.))
                .rounded(px(11.))
                .cursor_pointer()
                // Yours a step firmer, its count bold, in neutral tones: a ring
                // reads as focus, and the accent is kept for what is unread or
                // to act on.
                .bg(if *mine { t.overlay_strong } else { t.raised })
                .border_1()
                .border_color(if *mine { t.border_strong } else { t.border })
                .child(reaction_face(&self.reaction_images, &self.emoji_unicode, key, 16.))
                // Always its count: a face beside it is then never taken
                // for who reacted.
                .child(div().text_size(px(12.)).when(*mine, |d| d.font_weight(FontWeight::SEMIBOLD)).text_color(if *mine { t.text } else { t.text_tertiary }).child(count.to_string()))
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(move |this, _, _, cx| this.toggle_reaction(&toggle_msg, &toggle_key, !was_mine, cx)),
                )
                .when(!people.is_empty(), |d| {
                    d.on_hover(cx.listener(move |this, h: &bool, _, cx| this.note_reaction_hover(&hover_msg, &hover_key, *h, cx)))
                        .on_mouse_move(cx.listener(move |this, _, _, cx| this.note_reaction_hover(&move_msg, &move_key, true, cx)))
                })
                .when(open, |d| {
                    d.child(zone_recorder(&chat!(self).reaction_hover.anchor_zone))
                        .child(self.render_reaction_people(key, &people, &t, cx))
                });
            row = row.child(badge);
        }
        row
    }

    pub(super) fn note_reaction_hover(&mut self, msg_id: &str, key: &str, hovered: bool, cx: &mut Context<Self>) {
        let same = chat!(self).reaction_hover_key.as_ref().is_some_and(|(m, k)| m == msg_id && k == key);
        if hovered {
            let mut changed = false;
            if !same {
                chat!(self).reaction_hover_key = Some((msg_id.to_string(), key.to_string()));
                chat!(self).reaction_hover.reset();
                // The badge's bounds are recorded as it draws open; the
                // last badge's would place the list a frame too far.
                chat!(self).reaction_hover.anchor_zone.set(None);
                changed = true;
            }
            changed |= chat!(self).reaction_hover.note_anchor(true, false);
            if changed {
                cx.notify();
            }
        } else if same && chat!(self).reaction_hover.note_anchor(false, false) {
            cx.notify();
        }
    }

    /// The list over a reaction badge: who reacted with it.
    pub(super) fn render_reaction_people(&self, key: &str, people: &[(String, String)], t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let mut list = v_flex()
            .p(px(4.))
            .gap(px(1.))
            .map(|d| t.glass(d))
            .rounded(px(8.))
            .text_color(t.text)
            .child(
                h_flex()
                    .gap(px(6.))
                    .items_center()
                    .px(px(8.))
                    .pt(px(4.))
                    .pb(px(2.))
                    .child(reaction_face(&self.reaction_images, &self.emoji_unicode, key, 14.))
                    .child(div().text_size(px(11.)).text_color(t.text_tertiary).child(format!("{}", people.len()))),
            );
        for (id, name) in people {
            list = list.child(
                h_flex()
                    .gap(px(8.))
                    .items_center()
                    .px(px(8.))
                    .py(px(3.))
                    .child(self.avatar_el(&self.shown_name(name), id, Some(id), 18., cx))
                    .child(div().map(|d| self.name_clip(d)).text_size(px(12.5)).whitespace_nowrap().child(self.selectable_name(id, name))),
            );
        }
        // The list, and under it a pad reaching down over the badge: no gap
        // on the way up, and its own hover keeps it open once there. The pad
        // is only as wide as the badge, and the list and pad each take the
        // pointer on their own: a pad as wide as the list lay over the next
        // badge along, which then never saw the pointer, and the list stayed
        // on the first badge as the pointer moved between them.
        let badge = chat!(self).reaction_hover.anchor_zone.get();
        let list = div()
            .id("reaction-people-list")
            .child(zone_recorder(&chat!(self).reaction_hover.panel_zone))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                if chat!(this).reaction_hover.note_panel(*h, false) {
                    cx.notify();
                }
            }))
            .occlude()
            .cursor_pointer()
            .child(if chat!(self).reaction_hover.instant() {
                list.into_any_element()
            } else {
                crate::ui::motion::pop_in("reaction-people-in", list, 0., 4.)
            });
        let pad = div()
            .id("reaction-people-pad")
            .h(px(24.))
            .w(badge.map(|b| b.size.width).unwrap_or(px(24.)))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                if chat!(this).reaction_hover.note_panel(*h, false) {
                    cx.notify();
                }
            }))
            .occlude();
        let panel = v_flex().items_start().child(list).child(pad);
        // Over the badge's bottom-left corner, kept inside the window: a
        // badge near the right edge (our own messages) would push the list
        // off screen otherwise. The badge's bounds are the last frame's;
        // until there are any, the list hangs off the badge itself.
        match badge {
            Some(badge) => gpui::deferred(
                gpui::anchored()
                    .position(gpui::point(badge.left(), badge.bottom()))
                    .anchor(gpui::Anchor::BottomLeft)
                    .snap_to_window_with_margin(gpui::Edges::all(px(8.)))
                    .child(panel),
            )
            .with_priority(50)
            .into_any_element(),
            None => div().absolute().bottom(px(0.)).left(px(0.)).child(panel).into_any_element(),
        }
    }

    pub(super) fn load_recent_reactions(&mut self, cx: &mut Context<Self>) {
        let client = self.client.clone();
        let pane = self.pane;
        self.spawn_api(cx, async move { client.get_user_properties().await }, move |this, result, cx| {
            this.enter(pane);
            if let Ok(props) = result {
                if let Some(list) = props.get("recentReactions").and_then(|r| r.as_str()) {
                    if let Ok(keys) = serde_json::from_str::<Vec<String>>(list) {
                        this.recent_reactions = keys;
                        cx.notify();
                    }
                }
            }
        });
    }

    /// A reaction was used: move it to the front of the recent list and
    /// tell the service (the official client shows the same list).
    pub(super) fn note_recent_reaction(&mut self, key: &str, cx: &mut Context<Self>) {
        self.recent_reactions.retain(|k| k != key);
        self.recent_reactions.insert(0, key.to_string());
        self.recent_reactions.truncate(48);
        let keys = self.recent_reactions.clone();
        let client = self.client.clone();
        self.spawn_api(cx, async move { client.set_recent_reactions(&keys).await }, |_, result, _| {
            if let Err(e) = result {
                log::warn!("recent reactions not saved: {e:#}");
            }
        });
    }

    /// Fetch artwork for reaction keys with no bundled image: Fluent ones
    /// from the CDN (a static 40 px frame, drawn at badge size), custom
    /// emoji from their AMS document; both cached on disk.
    pub(super) fn fetch_reaction_art(&mut self, cx: &mut Context<Self>) {
        let keys: Vec<String> = chat!(self)
            .messages
            .iter()
            .flat_map(|m| m.reactions.iter().map(|(k, ..)| k.clone()))
            .chain(REACTION_SET.iter().map(|(k, _)| k.to_string()))
            .chain(self.recent_reactions.iter().take(PICKER_COLS * 2).cloned())
            .chain(self.custom_emoji.iter().map(|e| e.id.clone()))
            .filter(|k| !self.reaction_images.contains_key(k))
            .collect();
        for key in keys {
            if !self.reaction_art_requested.insert(key.clone()) {
                continue;
            }
            let cache_key = format!("reaction-{key}");
            if let Some(bytes) = store::load_image(&cache_key) {
                self.reaction_images.insert(key, image_from_bytes(bytes));
                continue;
            }
            let client = self.client.clone();
            let fetch_key = key.clone();
            let pane = self.pane;
            self.spawn_api(
                cx,
                async move {
                    match fetch_key.split_once(';') {
                        Some((_, document_id)) => client
                            .fetch_custom_emoji_image(document_id)
                            .await?
                            .ok_or_else(|| anyhow::anyhow!("no artwork for custom emoji {fetch_key}")),
                        None => client.fetch_public(&emoticon_art_url(&fetch_key)).await,
                    }
                },
                move |this, result, cx| match this.entered(pane, result) {
                    Ok(bytes) => {
                        store::save_image(&cache_key, &bytes);
                        this.reaction_images.insert(key.clone(), image_from_bytes(bytes));
                        cx.notify();
                    }
                    Err(e) => log::warn!("reaction art for {key} not loaded: {e:#}"),
                },
            );
        }
    }

    /// The emoji the picker offers: the Fluent catalog from the cache, then
    /// refreshed weekly; the tenant's custom emoji likewise, refreshed every
    /// start (they come and go).
    pub(super) fn load_emoji_catalog(&mut self, cx: &mut Context<Self>) {
        if let Some(c) = store::load::<EmojiCatalog>("emoji-catalog.json") {
            self.set_emoji_catalog(c);
        }
        if let Some(c) = store::load::<EmojiCatalog>("custom-emoji.json") {
            self.set_custom_emoji(c, cx);
        }
        let fresh = store::age("emoji-catalog.json").is_some_and(|a| a < Duration::from_secs(7 * 86_400));
        if !fresh || self.emoji_catalog.is_empty() {
            let client = self.client.clone();
            let pane = self.pane;
            self.spawn_api(cx, async move { client.emoji_catalog().await }, move |this, result, cx| match this.entered(pane, result) {
                Ok(c) => {
                    store::save("emoji-catalog.json", &c);
                    this.set_emoji_catalog(c);
                    cx.notify();
                }
                Err(e) => log::warn!("emoji catalog not loaded: {e:#}"),
            });
        }
        let client = self.client.clone();
        let pane = self.pane;
        self.spawn_api(cx, async move { client.custom_emoji().await }, move |this, result, cx| match this.entered(pane, result) {
            Ok(c) => {
                store::save("custom-emoji.json", &c);
                this.set_custom_emoji(c, cx);
                cx.notify();
            }
            Err(e) => log::warn!("custom emoji not loaded: {e:#}"),
        });
    }

    pub(super) fn set_emoji_catalog(&mut self, catalog: EmojiCatalog) {
        // A glyph two emoticons share is resolved to the first of them:
        // the one it means goes ahead (👍 the hand, not the face).
        let mut emoticons: Vec<&Emoticon> = catalog.categories.iter().flat_map(|c| c.emoticons.iter()).collect();
        super::html::glyph_meaning_first(&mut emoticons, |e| e.id.as_str());
        let ordered: Vec<(String, String)> = emoticons.iter().filter_map(|e| e.unicode.clone().map(|u| (e.id.clone(), u))).collect();
        self.emoji_unicode = ordered.iter().cloned().collect();
        self.emoji_art.borrow_mut().set_catalog(&ordered);
        set_emoji_table(emoticons.iter().filter_map(|e| e.unicode.clone().map(|u| (u, e.id.clone(), e.description.clone()))).collect());
        self.emoji_catalog = catalog.categories;
    }

    pub(super) fn set_custom_emoji(&mut self, catalog: EmojiCatalog, cx: &mut Context<Self>) {
        self.custom_emoji = catalog
            .categories
            .into_iter()
            .flat_map(|c| c.emoticons)
            .filter(|e| !e.is_deleted)
            .collect();
        self.fetch_reaction_art(cx);
    }

    /// See [`reaction_face`].
    pub(super) fn reaction_face(&self, key: &str, size: f32) -> AnyElement {
        reaction_face(&self.reaction_images, &self.emoji_unicode, key, size)
    }

    pub(super) fn open_reaction_picker(&mut self, msg_id: String, pos: gpui::Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        chat!(self).msg_menu = None;
        self.emoji_search.update(cx, |state, cx| state.set_value("", window, cx));
        self.emoji_query.clear();
        self.emoji_focus_pending = true;
        chat!(self).reaction_picker = Some((msg_id, pos));
        cx.notify();
    }

    /// The pane whose emoji picker is open, if one is.
    pub(super) fn picker_pane(&self) -> Option<Pane> {
        Pane::ALL.into_iter().find(|pane| self.chat_at(*pane).reaction_picker.is_some())
    }

    /// Enter in the picker's search: react with the first match. (The
    /// search box is no pane's: the picker's pane is made current here.)
    pub(super) fn pick_first_emoji(&mut self, cx: &mut Context<Self>) {
        let Some(pane) = self.picker_pane() else { return };
        self.enter(pane);
        let Some((msg_id, _)) = chat!(self).reaction_picker.clone() else { return };
        let mine = self.my_reactions(&msg_id);
        let first = self.emoji_picker_rows(&mine, msg_id == COMPOSER_PICKER).into_iter().find_map(|row| match row {
            PickerRow::Cells(cells) => cells.into_iter().next(),
            PickerRow::Header(_) => None,
        });
        if let Some(cell) = first {
            chat!(self).reaction_picker = None;
            if msg_id == COMPOSER_PICKER {
                self.insert_emoji_into_composer(&cell.key, cx);
            } else {
                self.toggle_reaction(&msg_id, &cell.key, !cell.on, cx);
            }
        }
    }

    /// The keys of the reactions I have on a message.
    pub(super) fn my_reactions(&self, msg_id: &str) -> Vec<String> {
        chat!(self).messages
            .iter()
            .find(|m| m.id == msg_id)
            .map(|m| m.reactions.iter().filter(|(_, _, mine)| *mine).map(|(k, ..)| k.clone()).collect())
            .unwrap_or_default()
    }

    /// The picker's rows: section headers and rows of cells. Without a
    /// query, the sections are recent, the tenant's custom emoji, and the
    /// catalog's categories; with one, whatever matches by name, shortcut
    /// or keyword. Before the catalog has loaded, the built-in set.
    pub(super) fn emoji_picker_rows(&self, mine: &[String], for_composer: bool) -> Vec<PickerRow> {
        // The same art a badge draws the key with: the bundled picture
        // for the built-in six, a custom emoji's, else the CDN's.
        let cell = |key: &str| PickerCell {
            key: key.to_string(),
            on: mine.iter().any(|k| k == key),
            art: match self.reaction_images.get(key) {
                Some(img) => PickerArt::Image(img.clone()),
                None if key.contains(';') => PickerArt::Pending,
                None => PickerArt::Cdn(emoticon_art_url(key)),
            },
        };
        let q = self.emoji_query.trim().to_lowercase();
        let mut sections: Vec<(String, Vec<PickerCell>)> = Vec::new();
        // Custom emoji go into a message as `:name:`, which the send turns
        // into their picture (see `custom_emoji_to_teams_markup`).
        let usable = |_key: &str| true;
        // A reaction's `like` is the plain thumb, the emoticon `like` a
        // face giving a thumbs up, and the official picker has both (the
        // face among the smileys, the thumb, `yes`, among the hands). For
        // a message, then, a reaction key (the recent list's, the built-in
        // set's) is the emoticon it is drawn as, and a catalog cell is its
        // own emoticon in its own picture.
        let as_reaction = |key: &str| if for_composer { cell(&reaction_art_key(key)) } else { cell(key) };
        let of_catalog = |key: &str| {
            if for_composer && reaction_art_key(key) != key {
                PickerCell { key: key.to_string(), on: false, art: PickerArt::Cdn(super::html::emoticon_asset_url(key, "40_f")) }
            } else {
                cell(key)
            }
        };
        if q.is_empty() {
            let recent: Vec<PickerCell> = self
                .distinct_reactions(self.recent_reactions.iter().map(String::as_str).filter(|k| usable(k)), PICKER_COLS * 2)
                .iter()
                .map(|k| as_reaction(k))
                .collect();
            if !recent.is_empty() {
                sections.push(("Recent".into(), recent));
            }
            // The tenant's custom emoji, then a cell that makes a new one.
            let mut custom: Vec<PickerCell> = self.custom_emoji.iter().map(|e| cell(&e.id)).collect();
            custom.push(PickerCell { key: ADD_CUSTOM_EMOJI.into(), on: false, art: PickerArt::Add });
            sections.push(("Custom emoji".into(), custom));
            if self.emoji_catalog.is_empty() {
                sections.push(("Reactions".into(), REACTION_SET.iter().map(|(k, _)| as_reaction(k)).collect()));
            }
            for c in &self.emoji_catalog {
                sections.push((c.title.clone(), c.emoticons.iter().map(|e| of_catalog(&e.id)).collect()));
            }
        } else {
            let matches = |e: &Emoticon| {
                e.id.to_lowercase().contains(&q)
                    || e.description.to_lowercase().contains(&q)
                    || e.shortcuts.iter().any(|s| s.to_lowercase().contains(&q))
                    || e.keywords.iter().any(|k| k.to_lowercase().contains(&q))
            };
            let found: Vec<PickerCell> = self
                .custom_emoji
                .iter()
                .chain(self.emoji_catalog.iter().flat_map(|c| c.emoticons.iter()))
                .filter(|e| matches(e))
                .take(PICKER_COLS * 12)
                .map(|e| of_catalog(&e.id))
                .collect();
            let title = if found.is_empty() { "No matches" } else { "Results" };
            sections.push((title.into(), found));
        }
        let mut rows = Vec::new();
        for (title, cells) in sections {
            rows.push(PickerRow::Header(title));
            for chunk in cells.chunks(PICKER_COLS) {
                rows.push(PickerRow::Cells(chunk.to_vec()));
            }
        }
        rows
    }

    /// The character a reaction key draws as, from the catalog (the
    /// built-in set before it loads). Two keys can share one: "like" and
    /// "yes" are both a thumbs up.
    fn reaction_glyph(&self, key: &str) -> Option<String> {
        let (base, tone) = super::html::split_tone(key);
        let glyph = self
            .emoji_catalog
            .iter()
            .flat_map(|c| c.emoticons.iter())
            .find(|e| e.id == base)
            .and_then(|e| e.unicode.clone())
            .or_else(|| REACTION_SET.iter().find(|(k, _)| *k == base).map(|(_, g)| g.to_string()))?;
        Some(match tone {
            Some(n) => super::html::toned_glyph(&glyph, n),
            None => glyph,
        })
    }

    /// The first `n` of `keys` that draw differently from each other.
    fn distinct_reactions<'a>(&self, keys: impl Iterator<Item = &'a str>, n: usize) -> Vec<String> {
        distinct_by_glyph(keys, |k| self.reaction_glyph(k), n)
    }

    /// The three reactions the hover bar offers: the official client's
    /// recent list, topped up from local usage; each a different picture
    /// (the recent list can hold "like" and "yes", both a thumbs up).
    pub(super) fn top_reactions(&self) -> Vec<String> {
        let mut fallback: Vec<&'static str> = REACTION_SET.iter().map(|(k, _)| *k).collect();
        fallback.sort_by_key(|k| std::cmp::Reverse(self.reaction_usage.get(*k).copied().unwrap_or(0)));
        self.distinct_reactions(self.recent_reactions.iter().map(String::as_str).chain(fallback), 3)
    }

    /// The composer's emoji button: the same picker as reactions, inserting
    /// the emoji into the message instead.
    /// The picker for a box's emoji button, set against the box and not
    /// where the pointer was on the button: over the box, its left edge
    /// the button's, so what is being typed stays in view, as a chat's box
    /// at the window's foot has room for; under the box where there is no
    /// room above (a dialog's, high in a short window).
    /// The forward dialog's opens beside the dialog, level with its box,
    /// where the window has the room: nothing of the dialog is under it.
    pub(in crate::ui) fn open_composer_emoji(&mut self, button: gpui::Bounds<Pixels>, boxed: gpui::Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        const GAP: f32 = 6.;
        let dialog = self.forward.as_ref().filter(|_| self.pane == Pane::Forward).and_then(|forward| forward.zone.get());
        if let Some(left) = dialog.map(|dialog| dialog.right() + px(GAP)).filter(|left| *left + px(PICKER_W + 8.) <= window.viewport_size().width) {
            return self.open_reaction_picker(COMPOSER_PICKER.to_string(), gpui::point(left, boxed.top()), window, cx);
        }
        let above = boxed.top() - px(GAP + PICKER_H);
        let top = if above >= px(8.) { above } else { boxed.bottom() + px(GAP) };
        // (Where the dialog's does not fit beside it: its right edge the
        // box's, the button being at the box's right.)
        let left = if dialog.is_some() { boxed.right() - px(PICKER_W) } else { button.left() };
        self.open_reaction_picker(COMPOSER_PICKER.to_string(), gpui::point(left, top), window, cx);
    }

    /// Insert an emoji (by catalog key) into the composer at the cursor.
    pub(super) fn insert_emoji_into_composer(&mut self, key: &str, cx: &mut Context<Self>) {
        // A custom emoji is typed as its shortcode; the send makes it the picture.
        let glyph = match key.split_once(';') {
            Some((name, _)) => format!(":{name}:"),
            // The glyph may be another emoticon's too: it goes in marked
            // as the one picked, which the box and the send keep.
            None => super::html::emoticon_text(key).unwrap_or_else(|| glyph_for(&self.emoji_unicode, key)),
        };
        chat!(self).composer_insert_pending = Some(glyph);
        cx.notify();
    }

    /// Making a custom emoji: a picture is picked, then its name asked
    /// for in a dialog, then both go to the service.
    pub(in crate::ui) fn pick_custom_emoji_picture(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(gpui::PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Choose".into()) });
        let handle = self.window_handle;
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await {
                let Some(path) = paths.into_iter().next() else { return };
                let _ = handle.update(cx, |_, window, cx| {
                    let _ = this.update(cx, |this, cx| {
                        let stem: String = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                        let name: String = stem.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' }).collect();
                        this.custom_emoji_name.update(cx, |state, cx| state.set_value(name, window, cx));
                        this.new_custom_emoji = Some(NewCustomEmoji { path, busy: false, error: None });
                        cx.notify();
                    });
                });
            }
        })
        .detach();
    }

    /// The dialog's Add: read the picture, send it up, refresh the list.
    pub(in crate::ui) fn add_custom_emoji(&mut self, cx: &mut Context<Self>) {
        let Some(new) = self.new_custom_emoji.as_mut() else { return };
        if new.busy {
            return;
        }
        let name = self.custom_emoji_name.read(cx).value().trim().to_string();
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            new.error = Some("The name is letters, digits and underscores, nothing else.".into());
            cx.notify();
            return;
        }
        let bytes = match std::fs::read(&new.path) {
            Ok(b) if b.len() <= 2 << 20 => b,
            Ok(_) => {
                new.error = Some("The picture is over 2 MB; Teams wants a smaller one.".into());
                cx.notify();
                return;
            }
            Err(e) => {
                new.error = Some(format!("The picture could not be read: {e}"));
                cx.notify();
                return;
            }
        };
        new.busy = true;
        new.error = None;
        cx.notify();
        let client = self.client.clone();
        let pane = self.pane;
        self.spawn_api(
            cx,
            async move {
                let id = client.create_custom_emoji(&name, bytes).await?;
                let catalog = client.custom_emoji().await?;
                Ok((id, catalog))
            },
            move |this, result, cx| match this.entered(pane, result) {
                Ok((id, catalog)) => {
                    this.new_custom_emoji = None;
                    this.set_custom_emoji(catalog, cx);
                    this.status = Some(format!("Added :{}:", id.split(';').next().unwrap_or(&id)));
                    this.status_shown = None;
                    cx.notify();
                }
                Err(e) => {
                    if let Some(new) = this.new_custom_emoji.as_mut() {
                        new.busy = false;
                        new.error = Some(format!("{e:#}"));
                    }
                    cx.notify();
                }
            },
        );
    }

    /// The dialog over the window while a custom emoji is being made.
    pub(in crate::ui) fn render_new_custom_emoji_dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let new = self.new_custom_emoji.as_ref()?;
        let t = Theme::current(cx);
        let hover_bg = t.overlay;
        let button = |id: &'static str, text: String, filled: bool| {
            div()
                .id(id)
                .h(px(30.))
                .px(px(12.))
                .rounded(px(7.))
                .flex()
                .items_center()
                .text_size(px(12.5))
                .cursor_pointer()
                .map(|d| if filled { d.bg(t.accent).text_color(gpui::white()).font_weight(FontWeight::SEMIBOLD) } else { d.border_1().border_color(t.border_strong).text_color(t.text).hover(move |d| d.bg(hover_bg)) })
                .child(text)
        };
        let picture = gpui::img(new.path.clone()).size(px(64.)).object_fit(gpui::ObjectFit::Contain).rounded(px(8.));
        let card = v_flex()
            .w(px(360.))
            .map(|d| t.glass(d))
            .rounded(px(12.))
            .p(px(18.))
            .gap(px(12.))
            .occlude()
            .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child("New custom emoji"))
            .child(
                h_flex().gap(px(14.)).items_center().child(picture).child(
                    v_flex()
                        .flex_1()
                        .gap(px(4.))
                        .child(div().text_size(px(12.)).text_color(t.text_secondary).child("Name, typed as :name: in a message"))
                        .child(div().px(px(8.)).py(px(4.)).rounded(px(6.)).border_1().border_color(t.border_strong).child(Input::new(&self.custom_emoji_name).appearance(false))),
                ),
            )
            .child(div().text_size(px(12.)).text_color(t.text_tertiary).child("Everyone in the organization gets it, in their picker and reactions."))
            .children(new.error.clone().map(|e| div().text_size(px(12.5)).text_color(t.danger).child(e)))
            .child(
                h_flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(button("new-emoji-cancel", "Cancel".into(), false).on_click(cx.listener(|this, _, _, cx| {
                        this.new_custom_emoji = None;
                        cx.notify();
                    })))
                    .child(
                        button("new-emoji-add", if new.busy { "Adding…".into() } else { "Add".into() }, true)
                            .when(new.busy, |d| d.opacity(0.6))
                            .on_click(cx.listener(|this, _, _, cx| this.add_custom_emoji(cx))),
                    ),
            )
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation());
        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui::black().opacity(0.45))
                .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| {
                    if this.new_custom_emoji.as_ref().is_some_and(|n| !n.busy) {
                        this.new_custom_emoji = None;
                        cx.notify();
                    }
                }))
                .child(card)
                .into_any_element(),
        )
    }
}

/// An emoji-only message's body: for each emoji (its key, and its
/// animated artwork once transcoded) a fixed 40x40 slot showing the
/// artwork, or the static CDN frame until then: the same size either way,
/// so the swap never shifts the transcript layout. The emoticon's own
/// picture: in a message `like` is the face giving a thumbs up.
pub(super) fn emoji_run_el(msg_id: &str, emoji: Vec<(&String, Option<Arc<gpui::Image>>)>) -> AnyElement {
    let slots = emoji.into_iter().enumerate().map(|(ix, (key, anim))| {
        let inner: AnyElement = match anim {
            Some(a) => gpui::img(a).id(SharedString::from(format!("emoji-{msg_id}-{ix}"))).size_full().into_any_element(),
            None => gpui::img(gpui::SharedUri::from(super::html::emoticon_asset_url(key, "40_f"))).size_full().into_any_element(),
        };
        div().w(px(40.)).h(px(40.)).flex_none().child(inner)
    });
    h_flex().flex_wrap().gap(px(4.)).children(slots).into_any_element()
}

/// The first `n` keys whose pictures differ: a key with no known picture
/// stands for itself.
fn distinct_by_glyph<'a>(keys: impl Iterator<Item = &'a str>, glyph: impl Fn(&str) -> Option<String>, n: usize) -> Vec<String> {
    let mut seen: Vec<String> = Vec::new();
    let mut out = Vec::new();
    for key in keys {
        if out.len() >= n {
            break;
        }
        let picture = glyph(key).unwrap_or_else(|| key.to_string());
        if seen.contains(&picture) {
            continue;
        }
        seen.push(picture);
        out.push(key.to_string());
    }
    out
}

#[cfg(test)]
mod distinct_tests {
    use super::distinct_by_glyph;

    #[test]
    fn keys_that_draw_alike_count_once() {
        let glyph = |k: &str| match k {
            "like" | "yes" => Some("👍".to_string()),
            "heart" => Some("❤️".to_string()),
            _ => None,
        };
        let keys = ["heart", "like", "yes", "custom;1", "custom;1", "laugh"];
        assert_eq!(distinct_by_glyph(keys.into_iter(), glyph, 3), vec!["heart", "like", "custom;1"]);
        assert_eq!(distinct_by_glyph(keys.into_iter(), glyph, 10), vec!["heart", "like", "custom;1", "laugh"]);
    }
}

/// A reaction key drawn at `size`: the bundled picture for the built-in
/// six, a custom emoji's picture (an empty slot while it is on its way),
/// else the CDN's Fluent picture, the same art a message draws the emoji
/// with. The system's emoji font is never used here: its thumbs up is not
/// Teams', and a reaction must look like the message it is on.
pub(super) fn reaction_face(
    images: &HashMap<String, Arc<gpui::Image>>,
    _unicode: &HashMap<String, String>,
    key: &str,
    size: f32,
) -> AnyElement {
    match images.get(key) {
        Some(img) => gpui::img(img.clone()).size(px(size)).into_any_element(),
        None if key.contains(';') => div().size(px(size)).into_any_element(),
        None => gpui::img(gpui::SharedUri::from(emoticon_art_url(key))).size(px(size)).into_any_element(),
    }
}

/// The CDN's static 40 px frame of a Fluent emoji. A reaction's `like` is
/// drawn as the plain thumb (`yes`, what a message's thumbs up is): the
/// CDN's `like` emoticon is a face giving a thumbs up, which is not what
/// the official client shows for the reaction. A call's `applause` is a
/// shortcut, not an emoticon: its art is `clappinghands`'s.
pub(super) fn emoticon_art_url(key: &str) -> String {
    super::html::emoticon_asset_url(&reaction_art_key(key), "40_f")
}

/// The emoticon whose pictures a reaction is drawn with (see
/// [`emoticon_art_url`]).
pub(super) fn reaction_art_key(key: &str) -> String {
    match super::html::split_tone(key) {
        ("like", Some(n)) => format!("yes-tone{n}"),
        ("like", None) => "yes".to_string(),
        ("applause", tone) => format!("clappinghands{}", tone.map(|n| format!("-tone{n}")).unwrap_or_default()),
        _ => key.to_string(),
    }
}

/// A key's Unicode from `unicode` (the catalog's), a toned key's from its
/// base with the tone's modifier, else the built-in set's, else a thumb.
pub(super) fn glyph_for(unicode: &HashMap<String, String>, key: &str) -> String {
    if let Some(g) = unicode.get(key) {
        return g.clone();
    }
    let (base, tone) = super::html::split_tone(key);
    let glyph = unicode.get(base).cloned().unwrap_or_else(|| reaction_fallback(base).to_string());
    match tone {
        Some(n) => super::html::toned_glyph(&glyph, n),
        None => glyph,
    }
}

pub(super) const PICKER_COLS: usize = 9;
pub(super) const PICKER_ROW: f32 = 34.;
/// The picker's width, its grid, and the picker with its search row over it.
const PICKER_W: f32 = 332.;
const PICKER_GRID_H: f32 = 320.;
const PICKER_H: f32 = PICKER_GRID_H + 55.;

#[derive(Clone)]
pub(super) enum PickerArt {
    Image(Arc<gpui::Image>),
    Cdn(String),
    Pending,
    /// The cell that makes a new custom emoji.
    Add,
}

#[derive(Clone)]
pub(super) struct PickerCell {
    key: String,
    on: bool,
    art: PickerArt,
}

/// The picker cell that makes a new custom emoji.
const ADD_CUSTOM_EMOJI: &str = "+custom";

/// A custom emoji being made: the picture picked, and how the dialog is.
pub(in crate::ui) struct NewCustomEmoji {
    pub path: std::path::PathBuf,
    pub busy: bool,
    pub error: Option<String>,
}

pub(super) enum PickerRow {
    Header(String),
    Cells(Vec<PickerCell>),
}

/// Load the bundled Teams/Fluent reaction emoji images.
pub(super) fn load_reaction_images() -> HashMap<String, Arc<gpui::Image>> {
    let mut m = HashMap::new();
    macro_rules! add {
        ($k:literal, $path:literal) => {
            m.insert(
                $k.to_string(),
                Arc::new(gpui::Image::from_bytes(
                    gpui::ImageFormat::Png,
                    include_bytes!($path).to_vec(),
                )),
            );
        };
    }
    add!("like", "../../../assets/emoji/like.png");
    add!("heart", "../../../assets/emoji/heart.png");
    add!("laugh", "../../../assets/emoji/laugh.png");
    add!("surprised", "../../../assets/emoji/surprised.png");
    add!("sad", "../../../assets/emoji/sad.png");
    add!("angry", "../../../assets/emoji/angry.png");
    m
}

/// Transcode a Teams emoticon sprite strip (a tall PNG of stacked square
/// frames, stepped by CSS in the web client) into an animated GIF that gpui's
/// image element plays natively. Frames are matted onto `matte` (the canvas
/// color) because GIF alpha is 1-bit and would fringe the soft edges.
pub(super) fn emoji_strip_to_gif(strip: &[u8], matte: [u8; 3]) -> Result<Vec<u8>> {
    use image::codecs::gif::{GifEncoder, Repeat};
    let img = image::load_from_memory(strip)?.to_rgba8();
    let (w, h) = img.dimensions();
    if w == 0 || h < w {
        anyhow::bail!("emoji strip has unexpected dimensions {w}x{h}");
    }
    let frames = h / w;
    let mut out = Vec::new();
    {
        let mut enc = GifEncoder::new_with_speed(&mut out, 10);
        enc.set_repeat(Repeat::Infinite)?;
        for i in 0..frames {
            let sub = image::imageops::crop_imm(&img, 0, i * w, w, w).to_image();
            let mut frame = image::RgbaImage::from_pixel(
                w,
                w,
                image::Rgba([matte[0], matte[1], matte[2], 255]),
            );
            image::imageops::overlay(&mut frame, &sub, 0, 0);
            enc.encode_frame(image::Frame::from_parts(
                frame,
                0,
                0,
                image::Delay::from_numer_denom_ms(40, 1),
            ))?;
        }
    }
    Ok(out)
}

/// A Teams emoticon sprite strip as an animation gpui plays with its
/// alpha kept (a GIF's is 1-bit, so the GIFs above are matted onto the
/// canvas): one frame per square, at the GIFs' pace.
pub(super) fn emoji_strip_to_frames(strip: &[u8]) -> Result<Arc<gpui::RenderImage>> {
    let img = image::load_from_memory(strip)?.to_rgba8();
    let (w, h) = img.dimensions();
    if w == 0 || h < w {
        anyhow::bail!("emoji strip has unexpected dimensions {w}x{h}");
    }
    let frames: Vec<image::Frame> = (0..h / w)
        .map(|i| {
            let mut frame = image::imageops::crop_imm(&img, 0, i * w, w, w).to_image();
            // gpui draws BGRA.
            for pixel in frame.chunks_exact_mut(4) {
                pixel.swap(0, 2);
            }
            image::Frame::from_parts(frame, 0, 0, image::Delay::from_numer_denom_ms(40, 1))
        })
        .collect();
    Ok(Arc::new(gpui::RenderImage::new(frames)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_smile_reaction_stays_a_smile() {
        // "smile" is the smiling face in Teams' emoticon catalog (what the
        // phone app sends for it), not another name for the heart.
        assert_eq!(reaction_key("smile"), "smile");
        assert_eq!(reaction_key("yes"), "like");
    }

    #[test]
    fn a_strip_becomes_one_frame_per_square() {
        let mut strip = image::RgbaImage::new(4, 12);
        strip.put_pixel(0, 4, image::Rgba([10, 20, 30, 128]));
        let mut png = Vec::new();
        image::DynamicImage::ImageRgba8(strip).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).expect("png");
        let anim = emoji_strip_to_frames(&png).expect("frames");
        assert_eq!(anim.frame_count(), 3);
        // The second frame's corner, blue first and its alpha kept.
        assert_eq!(anim.as_bytes(1).map(|b| b[..4].to_vec()), Some(vec![30, 20, 10, 128]));
    }

    #[test]
    fn a_like_reaction_draws_the_plain_thumb() {
        assert!(emoticon_art_url("like").ends_with("/emoticons/yes/default/40_f.png"));
        assert!(emoticon_art_url("like-tone3").ends_with("/emoticons/yes/default/40_f_s4.png"));
        assert!(emoticon_art_url("heart").ends_with("/emoticons/heart/default/40_f.png"));
    }

    #[test]
    fn a_call_applause_draws_the_clapping_hands() {
        // The CDN has no `applause` (404, checked 2026-10-28).
        assert!(emoticon_art_url("applause").ends_with("/emoticons/clappinghands/default/40_f.png"));
    }
}
