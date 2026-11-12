use super::*;

impl AppRoot {
    pub(in crate::ui) fn start_edit(&mut self, loc: MsgLoc, cx: &mut Context<Self>) {
        let Some(msg) = self.msg_at(&loc) else { return };
        if !msg.from_me {
            return;
        }
        // The message as the markdown the composer sends: its quotes as
        // `> ` lines, its marks and links as markers, every blank line
        // kept, its pictures as `[image N]` tokens that go back as they
        // were (or out, when the token is).
        let (html, pictures) = super::html::lift_pictures(&msg.html, &msg.images);
        let text = crate::util::message_markdown(&html);
        // Its emoji stay the ones it was sent with.
        let picks = super::html::emoji_picks_in(&msg.html);
        let id = msg.id.clone();
        chat!(self).msg_menu = None;
        let MsgLoc::Feed(_) = loc;
        chat!(self).composing_reply = None;
        chat!(self).editing_msg = Some(id);
        chat!(self).editing_images = pictures;
        *chat!(self).composer_emoji.borrow_mut() = picks;
        chat!(self).pending_images.clear();
        chat!(self).pending_prefill = Some(text);
        cx.notify();
    }

    pub(in crate::ui) fn start_reply(&mut self, loc: MsgLoc, cx: &mut Context<Self>) {
        let Some(msg) = self.msg_at(&loc) else { return };
        // In a channel, replying means answering the thread, not quoting;
        // inside the thread, it quotes the reply as a chat's would.
        if self.pane != Pane::Thread {
            if let Some(root_id) = msg.thread_root.clone() {
                chat!(self).msg_menu = None;
                self.set_open_thread(Some(root_id), cx);
                return;
            }
        }
        let author = if msg.from_me { self.my_name.clone() } else { msg.sender.clone() };
        let mri = format!("8:orgid:{}", msg.sender_id.clone().unwrap_or_else(|| self.my_id.clone()));
        let preview: String = html_to_text(&msg.html).trim().chars().take(150).collect();
        let id = msg.id.clone();
        chat!(self).editing_msg = None;
        chat!(self).composing_reply = Some(ReplyTo { id, author, mri, preview });
        chat!(self).msg_menu = None;
        // The reply is typed at once: the composer takes focus.
        chat!(self).composer_focus_pending = true;
        cx.notify();
    }

    /// Delete one of our messages (soft delete, like the official client),
    /// dropping it locally at once.
    pub(in crate::ui) fn delete_own_message(&mut self, loc: MsgLoc, cx: &mut Context<Self>) {
        let Some(msg) = self.msg_at(&loc) else { return };
        if !msg.from_me {
            return;
        }
        let Some(conv_id) = self.loc_conv(&loc) else { return };
        let id = msg.id.clone();
        chat!(self).msg_menu = None;
        chat!(self).messages.retain(|m| m.id != id);
        self.persist_messages();
        // The sidebar row follows at once: the transcript's newest remaining
        // message is what the service will report as the last one.
        let newest = chat!(self).messages.last().map(|m| (Self::preview_of_message(m), m.id.clone(), m.iso.clone()));
        for c in self
            .folders
            .iter_mut()
            .flat_map(|f| f.chats.iter_mut())
            .chain(self.recent.iter_mut())
            .chain(self.teams.iter_mut().flat_map(|t| t.channels.iter_mut()))
            .filter(|c| c.id == conv_id)
        {
            match &newest {
                Some((p, last_id, iso)) => {
                    c.preview = p.text.clone();
                    c.preview_icon = p.icon;
                    c.last_id = Some(last_id.clone());
                    if !iso.is_empty() {
                        c.last_time = Some(iso.clone());
                    }
                }
                None => {
                    let empty = Preview::line("", false);
                    c.preview = empty.text;
                    c.preview_icon = empty.icon;
                    c.last_id = None;
                }
            }
        }
        self.recent.sort_by(|a, b| b.last_time.cmp(&a.last_time));
        self.persist_sidebar();
        cx.notify();
        let client = self.client.clone();
        let pane = self.pane;
        self.spawn_api(cx, async move { client.delete_message(&conv_id, &id).await }, move |this, result, cx| match this.entered(pane, result) {
            Ok(()) => {
                this.load_messages(true, cx);
                this.load_updates(true, cx);
            }
            Err(e) => {
                this.status = Some(format!("Delete failed: {e}"));
                this.load_messages(true, cx);
                this.load_updates(true, cx);
            }
        });
    }

    /// Forward: the search overlay narrowed to chats; picking one forwards the
    /// message through the service's own forward call.
    pub(in crate::ui) fn start_forward(&mut self, loc: MsgLoc, cx: &mut Context<Self>) {
        let Some(id) = self.msg_at(&loc).map(|m| m.id.clone()) else { return };
        self.forward_source = self.loc_conv(&loc);
        self.search_open = true;
        self.search_mode = SearchMode::Forward(id);
        self.search_focus_pending = true;
        chat!(self).msg_menu = None;
        cx.notify();
    }

    pub(super) fn forward_to(&mut self, conv_id: String, msg_id: &str, cx: &mut Context<Self>) {
        self.close_search(cx);
        let Some(source) = self.forward_source.take().or_else(|| chat!(self).selected.clone()) else { return };
        let same = chat!(self).selected.as_deref() == Some(conv_id.as_str());
        let client = self.client.clone();
        let msg_id = msg_id.to_string();
        let pane = self.pane;
        self.spawn_api(
            cx,
            async move { client.forward_messages(&source, &[msg_id], &[conv_id]).await },
            move |this, result, cx| match this.entered(pane, result) {
                Ok(()) => {
                    this.status = None;
                    if same {
                        this.load_messages(true, cx);
                    }
                }
                Err(e) => this.status = Some(format!("Forward failed: {e}")),
            },
        );
        self.status = Some("Forwarding…".into());
        cx.notify();
    }

    /// Chip over the composer while editing or replying.
    /// What is attached to the composer box's top edge (T3 Code's
    /// ComposerBanner.Dock, the other way round): the typing tab at its
    /// left, the reply or edit banner filling what is beside it. Both are
    /// inset from each side by the box's corner radius, so their sides
    /// come down where the box's top edge is straight, and run 1px into
    /// the box (which sits 4px down its own column). The banner has its
    /// height in the column; the tab alone has none, so that the
    /// transcript stays where it is as typing comes and goes.
    pub(super) fn render_composer_dock(&self, has_selection: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = Theme::current(cx);
        let banner = has_selection.then(|| self.render_compose_context(cx)).flatten();
        let typing = has_selection.then(|| self.render_typing(&t)).flatten();
        if banner.is_none() && typing.is_none() {
            return None;
        }
        let in_column = banner.is_some();
        let under = px(-(crate::ui::composer::BOX_TOP_GAP + 1.));
        let dock = crate::ui::composer::composer_column(
            h_flex()
                .mx(px(crate::ui::composer::BOX_RADIUS))
                .items_end()
                .gap(px(4.))
                .children(typing)
                .children(banner.map(|banner| banner.flex_1().min_w_0())),
        );
        Some(if in_column {
            dock.mb(under).into_any_element()
        } else {
            div().relative().h(px(0.)).child(dock.absolute().left_0().right_0().bottom(under)).into_any_element()
        })
    }

    fn render_compose_context(&self, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let t = Theme::current(cx);
        let (label, detail): (&str, AnyElement) = if chat!(self).editing_msg.is_some() {
            ("Editing message", div().into_any_element())
        } else if let Some(r) = &chat!(self).composing_reply {
            ("Replying to", {
                let preview: String = r.preview.chars().take(80).collect();
                h_flex()
                    .min_w_0()
                    .gap(px(4.))
                    .child(div().flex_none().font_weight(FontWeight::MEDIUM).text_color(t.text).child(self.name_el(&r.author)))
                    .child(div().min_w_0().truncate().child(preview))
                    .into_any_element()
            })
        } else {
            return None;
        };
        // T3 Code's attached composer banner (ComposerBanner.Attachment and
        // Surface, placement "attached"): its top corners 16px; the same
        // glass and outline as the box; and it runs into the box, which is
        // drawn over it (`render_composer_dock`). T3 slides it 17px under
        // the box and masks all but the first row of that away, as the box
        // is glass; here it simply stops 1px inside the box's top edge,
        // with no bottom border.
        let glass = t.glass_surface();
        let hover_bg = t.overlay;
        Some(
                h_flex()
                    // Root, density "comfortable": 4px across, 5px above and
                    // below the row (the 1px inside the box added under).
                    .px(px(4.))
                    .pt(px(5.))
                    .pb(px(6.))
                    .rounded_t(px(16.))
                    .border_1()
                    .border_b_0()
                    .border_color(glass.outline)
                    .bg(glass.surface)
                    .backdrop_blur(px(glass.blur))
                    .backdrop_matrix(crate::theme::saturate(glass.saturation))
                    // Row: 24px tall; Content without an icon starts 6px in,
                    // the title medium weight, the detail muted beside it.
                    .min_h(px(24.))
                    .items_center()
                    .gap(px(4.))
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .child(div().flex_none().pl(px(6.)).font_weight(FontWeight::MEDIUM).text_color(t.text).child(label.to_string()))
                    .child(div().flex_1().min_w_0().text_color(t.text_secondary).child(detail))
                    // Dismiss: a ghost icon-xs button, 24px, the x 14px.
                    .child(
                        div()
                            .id("compose-ctx-cancel")
                            .flex_none()
                            .size(px(24.))
                            .rounded(px(8.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(move |d| d.bg(hover_bg))
                            .child(icon("x", 14., t.text_secondary))
                            .on_click(cx.listener(|this, _, _, cx| this.cancel_compose_context(cx))),
                    ),
        )
    }

    pub(in crate::ui) fn cancel_compose_context(&mut self, cx: &mut Context<Self>) {
        if chat!(self).editing_msg.take().is_some() {
            chat!(self).pending_clear = true;
            chat!(self).composer_emoji.borrow_mut().clear();
        }
        chat!(self).editing_images.clear();
        chat!(self).composing_reply = None;
        chat!(self).pending_images.clear();
        chat!(self).pending_files.clear();
        cx.notify();
    }

    pub(in crate::ui) fn send_current_message(&mut self, cx: &mut Context<Self>) {
        if chat!(self).sending {
            return;
        }
        let Some(conv_id) = chat!(self).selected.clone() else {
            return;
        };
        let text = self.composer_markdown(cx).trim().to_string();
        if text.is_empty() && !chat!(self).has_pending_attachments() {
            // An edit emptied out and sent is a delete.
            if let Some(edit_id) = chat!(self).editing_msg.take() {
                if let Some(loc) = self.locate_by_id(&edit_id) {
                    chat!(self).pending_clear = true;
                    self.delete_own_message(loc, cx);
                }
                cx.notify();
            }
            return;
        }
        // Sending ends this typing spell; the next keystroke tells again.
        chat!(self).typing_sent = None;
        // A picture's token becomes a slot: an edit's kept pictures first,
        // then the staged ones the upload fills in.
        let kept = chat!(self).editing_images.len();
        let text = image_tokens_to_slots(&text, kept + chat!(self).pending_images.len());
        let (body, mentions) = if text.is_empty() {
            (String::new(), None)
        } else {
            crate::util::compose_html_mentions(&text, &chat!(self).composer_mentions.borrow())
        };
        // Emoji go out as the official clients' pictures.
        let body = emoji_to_teams_markup(&body, &chat!(self).composer_emoji.borrow());
        let body = super::html::custom_emoji_to_teams_markup(&body, &self.custom_emoji);
        chat!(self).composer_mentions.borrow_mut().clear();
        chat!(self).composer_emoji.borrow_mut().clear();
        chat!(self).mention_picker = None;
        chat!(self).pending_clear = true;
        chat!(self).sending = true;
        cx.notify();
        let client = self.client.clone();
        if let Some(edit_id) = chat!(self).editing_msg.take() {
            let pane = self.pane;
            let kept_tags = std::mem::take(&mut chat!(self).editing_images);
            // A reply stays one: the message it quotes goes back before
            // the new words, as it was sent.
            let quote = self.locate_by_id(&edit_id).and_then(|loc| self.msg_at(&loc)).and_then(|msg| msg.reply.as_ref()).map(|reply| reply.quote.clone()).filter(|quote| !quote.is_empty());
            let staged: Vec<OutgoingImage> = std::mem::take(&mut chat!(self).pending_images)
                .into_iter()
                .map(|p| {
                    let name = p.upload_name().to_string();
                    (p.bytes, name, p.dims)
                })
                .collect();
            self.spawn_api(
                cx,
                async move {
                    // The kept pictures go back in their slots as they were;
                    // the staged ones are uploaded and take theirs, or follow
                    // the text when their token was taken out.
                    let mut html = match quote {
                        Some(quote) => format!("{quote}\r\n{body}"),
                        None => body,
                    };
                    let mut ids: Vec<String> = Vec::new();
                    for (k, tag) in kept_tags.iter().enumerate() {
                        let slot = image_slot(k);
                        if html.contains(&slot) {
                            html = html.replacen(&slot, tag, 1);
                            ids.extend(super::html::attr(tag, "src").as_deref().and_then(super::html::ams_object_id));
                        }
                    }
                    for (n, (bytes, name, dims)) in staged.into_iter().enumerate() {
                        let ext = name.rsplit('.').next().unwrap_or("png").to_ascii_lowercase();
                        let id = client.upload_image(&conv_id, &name, bytes).await?;
                        let tag = super::html::ams_image_tag(&id, &ext, dims);
                        let slot = image_slot(kept_tags.len() + n);
                        if html.contains(&slot) {
                            html = html.replacen(&slot, &tag, 1);
                        } else {
                            html.push_str(&format!("<p>{tag}</p>"));
                        }
                        ids.push(id);
                    }
                    client.edit_message(&conv_id, &edit_id, &html, mentions.as_deref(), &ids).await
                },
                move |this, result, cx| {
                    this.enter(pane);
                    chat!(this).sending = false;
                    match result {
                        Ok(()) => this.load_messages(true, cx),
                        Err(e) => this.status = Some(format!("Edit failed: {e}")),
                    }
                    cx.notify();
                },
            );
            return;
        }
        let html = match chat!(self).composing_reply.take() {
            // The quote block official clients render as a reply card (the
            // exact shape they send; see `split_reply`'s test fixture).
            Some(r) => format!(
                "<blockquote itemscope=\"\" itemtype=\"http://schema.skype.com/Reply\" itemid=\"{id}\">\r\n<strong itemprop=\"mri\" itemid=\"{mri}\">{author}</strong><span itemprop=\"time\" itemid=\"{id}\"></span>\r\n<p itemprop=\"preview\">{preview}</p>\r\n</blockquote>\r\n{body}",
                id = r.id,
                mri = r.mri,
                author = escape_text(&r.author),
                preview = escape_text(&r.preview),
            ),
            None => body,
        };
        let images: Vec<OutgoingImage> = std::mem::take(&mut chat!(self).pending_images)
            .into_iter()
            .map(|p| {
                let name = p.upload_name().to_string();
                (p.bytes, name, p.dims)
            })
            .collect();
        let files: Vec<(Vec<u8>, String)> = std::mem::take(&mut chat!(self).pending_files)
            .into_iter()
            .map(|f| {
                let name = f.upload_name().to_string();
                (f.bytes, name)
            })
            .collect();
        let _ = client;
        let pending_id = self.show_pending_message(&html, &images, &files, cx);
        self.send_payload(Outgoing { conv_id, html, images, files, mentions, pending_id }, cx);
    }

    /// Put the message just sent into the transcript at once, marked
    /// pending, so it reads as sent the moment Enter is pressed; the
    /// service's copy replaces it when the next page lands.
    pub(super) fn show_pending_message(&mut self, html: &str, images: &[OutgoingImage], files: &[(Vec<u8>, String)], cx: &mut Context<Self>) -> String {
        let now = chrono::Utc::now();
        let ms = now.timestamp_millis();
        let id = format!("{PENDING_ID}{ms}");
        let pending_id = id.clone();
        // The pictures in the order their slots come in the text, then
        // those with no slot; each slot becomes the mark the transcript
        // draws its picture at.
        let mut html = html.to_string();
        let mut order: Vec<(usize, usize)> = (0..images.len()).filter_map(|n| html.find(&image_slot(n)).map(|at| (at, n))).collect();
        order.sort();
        let mut order: Vec<usize> = order.into_iter().map(|(_, n)| n).collect();
        for n in &order {
            html = html.replacen(&image_slot(*n), super::html::PICTURE_MARK, 1);
        }
        let unplaced: Vec<usize> = (0..images.len()).filter(|n| !order.contains(n)).collect();
        order.extend(unplaced);
        let (body, mut vm_images) = process_message_html(&html);
        let (body, reply) = split_reply(&body);
        for n in order {
            let (bytes, _name, dims) = &images[n];
            let img_id = format!("{id}-img{n}");
            let fmt = guess_image_format(bytes);
            let dims = dims.or_else(|| image_dimensions(bytes));
            if let Some(d) = dims {
                self.msg_image_dims.insert(img_id.clone(), d);
            }
            self.msg_images.insert(img_id.clone(), Arc::new(gpui::Image::from_bytes(fmt, bytes.clone())));
            vm_images.push(MsgImage { id: img_id, w: dims.map(|d| d.0), h: dims.map(|d| d.1), url: None });
        }
        let iso = now.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        chat!(self).messages.push(MessageVm {
            id,
            sender: self.my_name.clone(),
            sender_id: Some(self.my_id.clone()),
            html: body,
            time: crate::util::short_time(&iso),
            iso,
            from_me: true,
            reactions: Vec::new(),
            reaction_users: HashMap::new(),
            images: vm_images,
            links: Vec::new(),
            links_raw: None,
            files: files
                .iter()
                .map(|(_, name)| crate::util::FileCard {
                    name: name.clone(),
                    ext: name.rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_default(),
                    url: String::new(),
                })
                .collect(),
            forwarded: None,
            recording: None,
            thread_root: None,
            standalone_emoji: None,
            reply,
            call_event: None,
            member_event: None,
            subject: None,
            pending: true,
        });
        chat!(self).transcript_list.set_follow_mode(FollowMode::Tail);
        cx.notify();
        pending_id
    }

    /// Drop pending placeholders the service has since answered for: any
    /// from before its newest message of ours (a minute of clock slack).
    /// One whose send is still under way is kept whatever its age: files
    /// can take minutes to upload, and a message of ours from just before
    /// it is not its answer.
    pub(super) fn settle_pending_messages(&mut self) {
        let newest_mine = chat!(self)
            .messages
            .iter()
            .filter(|m| m.from_me && !m.pending)
            .filter_map(|m| m.id.parse::<i64>().ok())
            .max();
        let Some(newest) = newest_mine else { return };
        let in_flight = &self.sends_in_flight;
        self.panes[self.pane as usize].messages.retain(|m| !m.pending || pending_kept(&m.id, newest, in_flight));
    }

    /// Send a composed message (text with any quote, plus staged images) to
    /// a conversation; on failure the toast offers Retry.
    pub(super) fn send_payload(&mut self, outgoing: Outgoing, cx: &mut Context<Self>) {
        let client = self.client.clone();
        let retry = outgoing.clone();
        let my_id = self.my_id.clone();
        let sent_from = outgoing.conv_id.clone();
        let Outgoing { conv_id, html, images, files, mentions, pending_id } = outgoing;
        // Each file's upload reports how far it is to the pending card.
        let files: Vec<(Vec<u8>, String, Arc<std::sync::atomic::AtomicU64>)> = files
            .into_iter()
            .map(|(bytes, name)| {
                let done = Arc::new(std::sync::atomic::AtomicU64::new(0));
                chat!(self).upload_progress.insert(format!("{pending_id}/{name}"), (done.clone(), bytes.len() as u64));
                (bytes, name, done)
            })
            .collect();
        let progress_prefix = format!("{pending_id}/");
        let pane = self.pane;
        self.sends_in_flight.insert(pending_id.clone());
        self.spawn_api(
            cx,
            async move {
                // A draft group: the thread is made now, for this message.
                let conv_id = match super::members::draft_members(&conv_id) {
                    Some(others) => {
                        let mut all = vec![my_id];
                        all.extend(others);
                        client.create_group_chat(&all).await.context("making the group")?
                    }
                    None => conv_id,
                };
                // The official client's properties for every message (the
                // 2026-10-27 capture), the mentions, files and link preview
                // filled in below.
                use serde_json::Value::{Null, String as Str};
                let mut properties: serde_json::Map<String, serde_json::Value> = [
                    ("importance", Str(String::new())),
                    ("subject", Str(String::new())),
                    ("title", Str(String::new())),
                    ("cards", Str("[]".into())),
                    ("links", Str("[]".into())),
                    ("mentions", Str("[]".into())),
                    ("onbehalfof", Null),
                    ("files", Str("[]".into())),
                    ("policyViolation", Null),
                    ("formatVariant", Str("TEAMS".into())),
                ]
                .into_iter()
                .map(|(k, v)| (k.to_string(), v))
                .collect();
                if let Some(m) = mentions {
                    properties.insert("mentions".into(), serde_json::Value::String(m));
                }
                // Files go to my OneDrive's chat folder, each shared to the
                // organisation, and ride along as the message's file cards.
                if !files.is_empty() {
                    let (_, site) = client.my_drive().await?;
                    let mut entries = Vec::new();
                    for (bytes, name, done) in files {
                        let uploaded = client.upload_chat_file(&name, bytes, Some(done)).await?;
                        let (share_url, share_id) = client.create_org_link(&uploaded.id).await?;
                        entries.push(crate::util::file_property_entry(&uploaded, &site, &share_url, &share_id));
                    }
                    properties.insert("files".into(), serde_json::Value::String(serde_json::Value::Array(entries).to_string()));
                }
                // The first link's preview, as the official client attaches
                // it when a URL is composed; a page that won't describe
                // itself just goes without.
                if let Some(url) = crate::util::composed_hrefs(&html).into_iter().next() {
                    match client.url_info(&url).await {
                        Ok((title, description, thumbnail)) if !title.is_empty() => {
                            let entry = crate::util::link_property_entry(0, &url, &title, &description, &thumbnail);
                            properties.insert("links".into(), serde_json::Value::String(serde_json::Value::Array(vec![entry]).to_string()));
                        }
                        Ok(_) => {}
                        Err(e) => log::debug!("no link preview for {url}: {e:#}"),
                    }
                }
                let properties = serde_json::Value::Object(properties);
                // A message that is only files still needs a body.
                let html = if html.is_empty() && images.is_empty() { "<p></p>".to_string() } else { html };
                if images.is_empty() {
                    client.send_message_with(&conv_id, &html, properties, &[]).await?;
                    return Ok(conv_id);
                }
                // Upload each image, then send one message referencing them
                // all (the official client's AMSImage markup): each in the
                // slot its token left in the text, or after the text when
                // its token was taken out.
                let mut html = html;
                let mut ids = Vec::new();
                for (n, (bytes, name, dims)) in images.into_iter().enumerate() {
                    let ext = name.rsplit('.').next().unwrap_or("png").to_ascii_lowercase();
                    let id = client.upload_image(&conv_id, &name, bytes).await?;
                    let tag = super::html::ams_image_tag(&id, &ext, dims);
                    let slot = image_slot(n);
                    if html.contains(&slot) {
                        html = html.replacen(&slot, &tag, 1);
                    } else {
                        html.push_str(&format!("<p>{tag}</p>"));
                    }
                    ids.push(id);
                }
                client.send_message_with(&conv_id, &html, properties, &ids).await?;
                Ok(conv_id)
            },
            move |this, result, cx| {
                this.enter(pane);
                chat!(this).sending = false;
                chat!(this).upload_progress.retain(|key, _| !key.starts_with(&progress_prefix));
                this.sends_in_flight.remove(&pending_id);
                match result {
                    Ok(sent_to) => {
                        chat!(this).failed_send = None;
                        // (Sent while its chat was not the one shown: its
                        // placeholder isn't put back there.)
                        this.pending_by_conv.retain(|_, held| {
                            held.retain(|m| m.id != pending_id);
                            !held.is_empty()
                        });
                        if sent_to != sent_from {
                            this.draft_became(&sent_from, sent_to, cx);
                        }
                        this.load_messages(false, cx);
                    }
                    Err(e) => {
                        this.status = Some(format!("Send failed: {e}"));
                        chat!(this).failed_send = Some(retry);
                    }
                }
                cx.notify();
            },
        );
    }

    pub(super) fn retry_failed_send(&mut self, cx: &mut Context<Self>) {
        let Some(failed) = chat!(self).failed_send.take() else { return };
        self.status = None;
        self.status_shown = None;
        chat!(self).sending = true;
        cx.notify();
        self.send_payload(failed, cx);
    }

    /// Stage image files on the composer (dropped or picked); other kinds
    /// are skipped with a note, since files go through OneDrive, which
    /// isn't wired up.
    /// Stage dropped, picked or pasted files: pictures and files each to
    /// their strip, and a token for each picture put into the text at the
    /// caret, where the picture will go in the message (with no window to
    /// type into, the pictures go after the text).
    pub(super) fn stage_files(&mut self, paths: &[std::path::PathBuf], window: Option<&mut Window>, cx: &mut Context<Self>) {
        // Graph takes files of this size through an upload session; past
        // it, keep the composer honest rather than tie the app up.
        const MAX_FILE: u64 = 250 * 1024 * 1024;
        let mut skipped: Vec<String> = Vec::new();
        let first_picture = chat!(self).pending_images.len();
        for path in paths {
            let name = path.file_name().and_then(|n| n.to_str()).map(str::to_string).unwrap_or_else(|| "file".into());
            let too_big = std::fs::metadata(path).map(|m| m.len() > MAX_FILE).unwrap_or(false);
            let bytes = (!too_big).then(|| std::fs::read(path).ok()).flatten();
            let Some(bytes) = bytes else {
                skipped.push(name);
                continue;
            };
            let is_image = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp"));
            let anonymise = self.prefs.anonymise_file_names;
            if is_image {
                let format = guess_image_format(&bytes);
                let dims = image_dimensions(&bytes);
                chat!(self).pending_images.push(PendingImage::new(bytes, format, dims, name, anonymise));
            } else {
                chat!(self).pending_files.push(PendingFile::new(bytes, name, anonymise));
            }
        }
        if !skipped.is_empty() {
            self.status = Some(format!(
                "Couldn't stage {}: unreadable, or over 250 MB (the limit here for now).",
                skipped.join(", ")
            ));
        }
        if let Some(window) = window {
            self.insert_image_tokens(first_picture, window, cx);
        }
        cx.notify();
    }

    /// Put the tokens of the pictures staged from `first` on into the
    /// text at the caret, one line each.
    pub(super) fn insert_image_tokens(&mut self, first: usize, window: &mut Window, cx: &mut Context<Self>) {
        let count = chat!(self).pending_images.len();
        if first >= count {
            return;
        }
        // An edit's kept pictures hold the first numbers.
        let kept = chat!(self).editing_images.len();
        let tokens: Vec<String> = (first + 1..=count).map(|n| crate::util::image_token(kept + n)).collect();
        let tokens = tokens.join("\n");
        chat!(self).input.update(cx, |state, cx| state.insert(tokens, window, cx));
    }

    /// Take a staged picture off the strip, and its token out of the text
    /// (the later pictures' tokens counting one lower).
    pub(super) fn remove_pending_image(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if ix >= chat!(self).pending_images.len() {
            return;
        }
        chat!(self).pending_images.remove(ix);
        let kept = chat!(self).editing_images.len();
        let text = chat!(self).input.read(cx).value().to_string();
        let renumbered = crate::util::renumber_image_tokens(&text, kept + ix + 1);
        if renumbered != text {
            chat!(self).input.update(cx, |state, cx| state.set_value(renumbered, window, cx));
        }
        cx.notify();
    }


    /// The composer's attach button: a file picker, staged like a drop.
    pub(in crate::ui) fn pick_files_to_send(&mut self, cx: &mut Context<Self>) {
        if chat!(self).selected.is_none() {
            return;
        }
        let picked = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Attach".into()),
        });
        let pane = self.pane;
        let handle = self.window_handle;
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await {
                let _ = handle.update(cx, |_, window, cx| {
                    let _ = this.update(cx, |this, cx| {
                        this.enter(pane);
                        this.stage_files(&paths, Some(window), cx)
                    });
                });
            }
        })
        .detach();
    }

    /// Who can be @mentioned here: the chat's members, or, in a channel
    /// (whose roster isn't loaded), everyone we know by name. `(object id,
    /// name)`, by name.
    /// The channel the current pane is on, itself or through one of its
    /// threads (`<channel>;messageid=<root>`).
    pub(super) fn current_channel(&self) -> Option<String> {
        let selected = chat!(self).selected.as_deref()?;
        let channel = selected.split(";messageid=").next().unwrap_or(selected);
        self.channel_team(channel).map(|_| channel.to_string())
    }

    /// Fetch the current channel's roster once, for its @ picker, as the
    /// web client's mention picker reads it: the chat service's thread
    /// members, named through the profile fetch.
    pub(super) fn ensure_channel_members(&mut self, cx: &mut Context<Self>) {
        let Some(channel) = self.current_channel() else { return };
        if self.channel_members.contains_key(&channel) || !self.channel_members_loading.insert(channel.clone()) {
            return;
        }
        let client = self.client.clone();
        let c = channel.clone();
        self.spawn_api(
            cx,
            async move {
                let ids = client.thread_members(&c).await?;
                let mris: Vec<String> = ids.iter().map(|id| format!("8:orgid:{id}")).collect();
                let names = client.fetch_profiles(&mris).await.unwrap_or_default();
                Ok(ids
                    .into_iter()
                    .map(|id| {
                        let name = names.get(&format!("8:orgid:{id}")).cloned().unwrap_or_default();
                        Person { object_id: id, display_name: name, email: None }
                    })
                    .collect::<Vec<Person>>())
            },
            move |this, result, cx| {
                this.channel_members_loading.remove(&channel);
                match result {
                    Ok(mut people) => {
                        for p in &mut people {
                            if p.display_name.is_empty() {
                                p.display_name = this.names.get(&p.object_id).cloned().unwrap_or_default();
                            }
                        }
                        people.retain(|p| !p.display_name.is_empty());
                        this.learn_names(people.iter().map(|p| (p.object_id.as_str(), p.display_name.as_str())));
                        this.channel_members.insert(channel, people);
                        // A picker open on it fills in.
                        this.update_mention_picker(cx);
                    }
                    Err(e) => log::warn!("channel members for {channel}: {e:#}"),
                }
            },
        );
    }

    pub(super) fn mention_candidates(&self) -> Vec<(String, String)> {
        // A channel, or one of its threads: the channel's members, always
        // (a thread's chain is no listed chat, and had fallen through to
        // everyone known).
        if let Some(channel) = self.current_channel() {
            let mut people: Vec<(String, String)> = self
                .channel_members
                .get(&channel)
                .map(|people| people.iter().filter(|p| p.object_id != self.my_id).map(|p| (p.object_id.clone(), p.display_name.clone())).collect())
                .unwrap_or_default();
            people.sort_by_key(|a| a.1.to_lowercase());
            people.dedup_by(|a, b| a.0 == b.0);
            return people;
        }
        let chat = chat!(self).selected.as_deref().and_then(|id| self.find_chat(id));
        let ids: Vec<String> = match chat {
            Some(c) if c.user_id.is_some() => c.user_id.clone().into_iter().collect(),
            Some(c) if !c.member_ids.is_empty() => c.member_ids.clone(),
            _ => self.names.keys().filter(|id| **id != self.my_id).cloned().collect(),
        };
        let mut people: Vec<(String, String)> = ids
            .into_iter()
            .filter_map(|id| {
                let name = self.names.get(&id).cloned().or_else(|| (id == self.my_id).then(|| self.my_name.clone()))?;
                Some((id, name))
            })
            .collect();
        people.sort_by_key(|a| a.1.to_lowercase());
        people.dedup_by(|a, b| a.0 == b.0);
        people
    }

    /// The `@query` the cursor is at the end of, as `(offset of the '@',
    /// query)`: an `@` at the start of a line or after whitespace, with no
    /// line break since.
    pub(super) fn mention_query(text: &str, cursor: usize) -> Option<(usize, &str)> {
        let before = text.get(..cursor)?;
        let line_start = before.rfind('\n').map_or(0, |i| i + 1);
        let at = before[line_start..].rfind('@').map(|i| i + line_start)?;
        if at > line_start && !before[..at].ends_with(char::is_whitespace) {
            return None;
        }
        Some((at, &before[at + 1..]))
    }

    /// Recompute the mention picker from the composer's text and cursor.
    pub(super) fn update_mention_picker(&mut self, cx: &mut Context<Self>) {
        // A channel restored at launch was never opened through
        // `select_conversation`: its roster is asked for here, once.
        self.ensure_channel_members(cx);
        let (text, cursor) = {
            let state = chat!(self).input.read(cx);
            (state.value().to_string(), state.cursor())
        };
        let picker = Self::mention_query(&text, cursor).and_then(|(at, query)| {
            let query = query.trim_end();
            // A pick just made: the name sits complete after its `@`.
            if chat!(self).composer_mentions.borrow().iter().any(|m| m.name == query) {
                return None;
            }
            let query = query.to_lowercase();
            let items: Vec<(String, String)> = self
                .mention_candidates()
                .into_iter()
                .filter(|(_, name)| {
                    let name = name.to_lowercase();
                    query.is_empty() || name.starts_with(&query) || name.split_whitespace().any(|w| w.starts_with(&query))
                })
                .take(8)
                .collect();
            (!items.is_empty()).then_some(MentionPicker { at, items, selected: 0 })
        });
        self.set_mention_picker(picker, cx);
    }

    pub(super) fn set_mention_picker(&mut self, picker: Option<MentionPicker>, cx: &mut Context<Self>) {
        chat!(self).mention_picker = picker;
        self.refresh_composer(cx);
        cx.notify();
    }

    pub(super) fn move_mention_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        if let Some(picker) = &mut chat!(self).mention_picker {
            let n = picker.items.len() as isize;
            picker.selected = (picker.selected as isize + delta).rem_euclid(n) as usize;
            self.refresh_composer(cx);
            cx.notify();
        }
    }

    pub(super) fn pick_selected_mention(&mut self, cx: &mut Context<Self>) {
        if let Some(ix) = chat!(self).mention_picker.as_ref().map(|p| p.selected) {
            self.pick_mention(ix, cx);
        }
    }

    /// Backspace with the caret right after a chip edits the chip (see
    /// [`backspace_into_chip`]). True when it did.
    pub(super) fn backspace_into_chip(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let (text, cursor, focused) = {
            let state = chat!(self).input.read(cx);
            if !state.selected_range().is_empty() {
                return false;
            }
            (state.value().to_string(), state.cursor(), state.focus_handle(cx).is_focused(window))
        };
        if !focused {
            return false;
        }
        let edit = backspace_into_chip(&text, cursor, &chat!(self).composer_mentions.borrow());
        match edit {
            None => false,
            Some(ChipBackspace::Replace(range, replacement)) => {
                if let Some(first) = replacement.strip_prefix('@') {
                    let mut mentions = chat!(self).composer_mentions.borrow_mut();
                    if !mentions.iter().any(|m| m.name == first) {
                        let mri = mentions.iter().find(|m| text[range.clone()].strip_prefix('@') == Some(m.name.as_str())).map(|m| m.mri.clone());
                        if let Some(mri) = mri {
                            mentions.push(crate::util::Mention { name: first.to_string(), mri });
                        }
                    }
                }
                chat!(self).composer_replace_pending = Some((range, replacement));
                self.refresh_composer(cx);
                cx.notify();
                true
            }
            Some(ChipBackspace::RemoveImage(range, n)) => {
                let kept = chat!(self).editing_images.len();
                if n >= 1 && n <= kept {
                    // One of the edited message's own pictures: out it goes.
                    chat!(self).editing_images.remove(n - 1);
                    let renumbered = crate::util::renumber_image_tokens(&text, n);
                    chat!(self).input.update(cx, |state, cx| state.set_value(renumbered, window, cx));
                    let now = chat!(self).input.read(cx).value().to_string();
                    let at = text.bytes().zip(now.bytes()).take_while(|(a, b)| a == b).count().min(range.start).min(now.len());
                    chat!(self).input.update(cx, |state, cx| state.set_selected_range(at..at, cx));
                    cx.notify();
                } else if n > kept && n - kept - 1 < chat!(self).pending_images.len() {
                    self.remove_pending_image(n - kept - 1, window, cx);
                    // The caret stays where the token was (a space beside
                    // it may have gone with it).
                    let now = chat!(self).input.read(cx).value().to_string();
                    let at = text.bytes().zip(now.bytes()).take_while(|(a, b)| a == b).count().min(range.start).min(now.len());
                    chat!(self).input.update(cx, |state, cx| state.set_selected_range(at..at, cx));
                } else {
                    chat!(self).composer_replace_pending = Some((range, String::new()));
                    self.refresh_composer(cx);
                    cx.notify();
                }
                true
            }
        }
    }

    /// Put the picker's `ix`th person into the composer over the `@query`
    /// as `@Name `, and remember them for the send.
    /// Redraw the current pane's composer view. Deferred to after the
    /// current update: the app is often reached from inside that view's own
    /// handlers (a click on a mention row), and updating a view from within
    /// its own update is a panic (it took the app down on such a click).
    pub(in crate::ui) fn refresh_composer(&self, cx: &mut Context<Self>) {
        let composer = chat!(self).composer.clone();
        cx.defer(move |cx| composer.update(cx, |v, cx| v.refresh(cx)));
    }

    pub(in crate::ui) fn pick_mention(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(picker) = chat!(self).mention_picker.take() else { return };
        let Some((id, name)) = picker.items.get(ix).cloned() else { return };
        let cursor = chat!(self).input.read(cx).cursor().max(picker.at);
        chat!(self).composer_replace_pending = Some((picker.at..cursor, format!("@{name} ")));
        let mut mentions = chat!(self).composer_mentions.borrow_mut();
        if !mentions.iter().any(|m| m.name == name) {
            mentions.push(crate::util::Mention { name, mri: format!("8:orgid:{id}") });
        }
        drop(mentions);
        self.refresh_composer(cx);
        cx.notify();
    }

    /// Thumbnails of images staged for the next send, each removable.
    pub(super) fn render_pending_images(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = Theme::current(cx);
        let mut strip = h_flex().mx(px(4.)).mt(px(4.)).mb(px(2.)).gap(px(8.)).flex_wrap();
        for (ix, pending) in chat!(self).pending_images.iter().enumerate() {
            // A small round button over the thumbnail's top-right corner.
            let corner_button = |id: String, glyph: &'static str, on: bool| {
                div()
                    .id(SharedString::from(id))
                    .size(px(20.))
                    .rounded_full()
                    .bg(if on { t.accent } else { gpui::black().opacity(0.6) })
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .active(|d| d.opacity(0.7))
                    .child(icon(glyph, 12., gpui::white()))
            };
            let anonymised = pending.anonymise;
            strip = strip.child(
                v_flex()
                    .w(px(132.))
                    .gap(px(3.))
                    .child(
                        div()
                            .relative()
                            .h(px(80.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(t.border)
                            .overflow_hidden()
                            .bg(t.inset)
                            .child(gpui::img(pending.preview.clone()).size_full().object_fit(gpui::ObjectFit::Cover))
                            .child(
                                h_flex()
                                    .absolute()
                                    .top(px(3.))
                                    .right(px(3.))
                                    .gap(px(3.))
                                    // Anonymise: the file goes out under a
                                    // made-up name (lit when it will).
                                    .child(
                                        corner_button(format!("anon-img-{ix}"), "venetian-mask", anonymised)
                                            .tooltip(move |window, cx| {
                                                gpui_component::tooltip::Tooltip::new(if anonymised { "Sent under a made-up name; click to send its real name" } else { "Sent under its real name; click to make one up" }).build(window, cx)
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if let Some(p) = chat!(this).pending_images.get_mut(ix) {
                                                    p.anonymise = !p.anonymise;
                                                }
                                                cx.notify();
                                            })),
                                    )
                                    .child(corner_button(format!("rm-img-{ix}"), "x", false).on_click(cx.listener(move |this, _, window, cx| {
                                        this.remove_pending_image(ix, window, cx);
                                    }))),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .px(px(2.))
                            .text_size(px(11.))
                            .text_color(if anonymised { t.text_tertiary } else { t.text_secondary })
                            .truncate()
                            .child(pending.upload_name().to_string()),
                    ),
            );
        }
        for (ix, pending) in chat!(self).pending_files.iter().enumerate() {
            let corner_button = |id: String, glyph: &'static str, on: bool| {
                div()
                    .id(SharedString::from(id))
                    .size(px(20.))
                    .rounded_full()
                    .bg(if on { t.accent } else { gpui::black().opacity(0.6) })
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .active(|d| d.opacity(0.7))
                    .child(icon(glyph, 12., gpui::white()))
            };
            let anonymised = pending.anonymise;
            let ext = pending.name.rsplit_once('.').map(|(_, e)| e.to_uppercase()).unwrap_or_default();
            strip = strip.child(
                v_flex()
                    .w(px(132.))
                    .gap(px(3.))
                    .child(
                        div()
                            .relative()
                            .h(px(80.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(t.border)
                            .bg(t.inset)
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .gap(px(4.))
                            .child(icon("file", 26., t.text_tertiary))
                            .child(div().text_size(px(10.5)).font_weight(FontWeight::SEMIBOLD).text_color(t.text_tertiary).child(ext))
                            .child(
                                h_flex()
                                    .absolute()
                                    .top(px(3.))
                                    .right(px(3.))
                                    .gap(px(3.))
                                    .child(
                                        corner_button(format!("anon-file-{ix}"), "venetian-mask", anonymised)
                                            .tooltip(move |window, cx| {
                                                gpui_component::tooltip::Tooltip::new(if anonymised { "Sent under a made-up name; click to send its real name" } else { "Sent under its real name; click to make one up" }).build(window, cx)
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if let Some(p) = chat!(this).pending_files.get_mut(ix) {
                                                    p.anonymise = !p.anonymise;
                                                }
                                                cx.notify();
                                            })),
                                    )
                                    .child(corner_button(format!("rm-file-{ix}"), "x", false).on_click(cx.listener(move |this, _, _, cx| {
                                        if ix < chat!(this).pending_files.len() {
                                            chat!(this).pending_files.remove(ix);
                                        }
                                        cx.notify();
                                    }))),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .px(px(2.))
                            .text_size(px(11.))
                            .text_color(if anonymised { t.text_tertiary } else { t.text_secondary })
                            .truncate()
                            .child(pending.upload_name().to_string()),
                    ),
            );
        }
        crate::ui::composer::composer_column(strip).into_any_element()
    }

    /// The drop zone over the transcript while files are dragged over the
    /// window: a dashed frame with what dropping does. It takes the drop
    /// itself, painted over everything else: the composer floats over the
    /// transcript and keeps presses to itself, so a drop released over
    /// its box reached no listener at all.
    pub(super) fn render_drop_zone(&self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let zone = div()
            .absolute()
            .inset(px(10.))
            .occlude()
            .on_drop(cx.listener(|this, paths: &gpui::ExternalPaths, window, cx| this.drop_files(paths, window, cx)))
            .rounded(px(12.))
            .border_2()
            .border_dashed()
            .border_color(t.accent)
            .bg(t.accent.opacity(0.08))
            .flex()
            .items_center()
            .justify_center()
            .child(
                v_flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(24.))
                    .py(px(18.))
                    .rounded(px(12.))
                    .bg(t.raised)
                    .border_1()
                    .border_color(t.border_strong)
                    .child(icon("paperclip", 28., t.accent))
                    .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child("Drop to attach"))
                    .child(div().text_size(px(12.)).text_color(t.text_tertiary).child(format!("Staged on the message to {}", chat!(self).selected_title))),
            );
        gpui::deferred(zone).with_priority(1).into_any_element()
    }
    /// Ctrl+V in a composer: a URL over selected text makes it a link,
    /// copied HTML comes in as markdown, and pictures are staged beside
    /// the box; plain text is left to the box. `true` when taken. The pane
    /// is the one whose box has the keyboard, not the current one: a
    /// keystroke bound to an action is dispatched as the action ahead of
    /// every key listener, so the panes' key claims never see it, and the
    /// current pane is whatever the last render left.
    pub(super) fn paste_into_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(pane) = self.focused_pane(window, cx) else { return false };
        self.enter(pane);
        if chat!(self).selected.is_none() {
            return false;
        }
        let Some(item) = cx.read_from_clipboard() else { return false };
        // A URL pasted over selected text makes that text a link.
        let url = match item.entries() {
            [gpui::ClipboardEntry::String(s)] => Some(s.text().to_string()),
            _ => None,
        };
        if let Some(url) = url {
            if self.link_composer_selection(&url, window, cx) {
                return true;
            }
        }
        // Text copied with its HTML (from a browser, a message here):
        // the links and formatting come along, as markdown the box
        // reads, rather than the plain text alone.
        let markdown = item.entries().iter().find_map(|entry| match entry {
            gpui::ClipboardEntry::String(s) if item.entries().len() == 1 => {
                let html = s.metadata.as_deref()?;
                let has_markup = ["<a ", "<strong", "<b>", "<em", "<i>", "<code", "<li", "<blockquote", "<s>", "<del"].iter().any(|t| html.contains(t));
                has_markup.then(|| crate::util::html_to_markdown(html)).filter(|md| !md.trim().is_empty())
            }
            _ => None,
        });
        if let Some(markdown) = markdown {
            chat!(self).input.update(cx, |state, cx| state.insert(markdown, window, cx));
            cx.notify();
            return true;
        }
        let images: Vec<gpui::Image> = item
            .into_entries()
            .filter_map(|entry| match entry {
                gpui::ClipboardEntry::Image(image) => Some(image),
                _ => None,
            })
            .collect();
        if images.is_empty() {
            return false;
        }
        let first = chat!(self).pending_images.len();
        for image in images {
            let dims = image_dimensions(&image.bytes);
            let name = format!("image.{}", image.format.extension());
            let anonymise = self.prefs.anonymise_file_names;
            chat!(self).pending_images.push(PendingImage::new(image.bytes, image.format, dims, name, anonymise));
        }
        // The picture goes where the caret is.
        self.insert_image_tokens(first, window, cx);
        cx.notify();
        true
    }

    /// Which chat a drag at `pos` in the main window is over: the call's
    /// chat when the call is drawn in this window with its chat panel open
    /// and the pointer is over that panel's transcript, else the main one.
    pub(super) fn drop_pane(&self, pos: gpui::Point<Pixels>) -> Pane {
        self.pane_under(pos)
    }

    /// Light `pane`'s drop zone, putting out any other's.
    pub(super) fn light_drop_zone(&mut self, pane: Pane, cx: &mut Context<Self>) {
        let mut changed = false;
        for (ix, p) in self.panes.iter_mut().enumerate() {
            let on = ix == pane as usize;
            changed |= p.file_drag_over != on;
            p.file_drag_over = on;
        }
        if changed {
            cx.notify();
        }
    }

    /// Files dropped on the window: staged on the composer like pasted ones.
    pub(in crate::ui) fn drop_files(&mut self, paths: &gpui::ExternalPaths, window: &mut Window, cx: &mut Context<Self>) {
        log::info!("files dropped: {:?}", paths.paths());
        chat!(self).file_drag_over = false;
        if chat!(self).selected.is_some() {
            self.stage_files(paths.paths(), Some(window), cx);
        }
        cx.notify();
    }

    /// The composer as a cached child view (see `render_sidebar_view` for
    /// the pattern and the debug outline).
    pub(super) fn render_composer_view(&self, visible: bool, sending: bool, cx: &mut Context<Self>) -> AnyElement {
        chat!(self).composer.update(cx, |v, cx| v.set_state(visible, sending, cx));
        if !visible {
            return div().into_any_element();
        }
        let debug = std::env::var_os("TEAMS_DEBUG_FRAMES").is_some();
        let rendered_recently = debug && chat!(self).composer.read(cx).last_render.elapsed() < Duration::from_millis(300);
        // Not cached: the composer grows with its text, so it sizes itself.
        div()
            .relative()
            .w_full()
            .child(chat!(self).composer.clone())
            .when(rendered_recently, |d| {
                d.child(div().absolute().inset_0().border_2().border_color(gpui::rgba(0xff5500cc)))
            })
            .into_any_element()
    }
}

/// The slot a staged picture's token leaves in the text being sent, for
/// the upload to fill with the picture's tag: a character no one types,
/// around the picture's index.
fn image_slot(n: usize) -> String {
    format!("\u{FFFC}{n}\u{FFFC}")
}

/// `text` with the token of each of the `count` staged pictures replaced
/// by its slot; a token with no picture behind it stays as typed.
/// What Backspace does with the caret right after a chip.
#[derive(Debug, PartialEq)]
enum ChipBackspace {
    /// Put this text over the chip's: a mention of several words trimmed
    /// to its first (the chip stays, for that name), a single word taken
    /// out, as the official client's box has it.
    Replace(std::ops::Range<usize>, String),
    /// Take the picture token out, and the Nth staged picture with it.
    RemoveImage(std::ops::Range<usize>, usize),
}

/// The edit Backspace makes with the caret at `cursor`, when that is right
/// after a chip; elsewhere Backspace is the box's own.
fn backspace_into_chip(text: &str, cursor: usize, mentions: &[crate::util::Mention]) -> Option<ChipBackspace> {
    if let Some((range, ix)) = crate::util::mention_spans(text, mentions).into_iter().find(|(range, _)| range.end == cursor) {
        let name = &mentions[ix].name;
        let first = name.split_whitespace().next().filter(|first| first.len() < name.trim().len());
        return Some(ChipBackspace::Replace(range, first.map(|first| format!("@{first}")).unwrap_or_default()));
    }
    let (range, n) = crate::util::image_tokens(text).into_iter().find(|(range, _)| range.end == cursor)?;
    Some(ChipBackspace::RemoveImage(range, n))
}

fn image_tokens_to_slots(text: &str, count: usize) -> String {
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    for (range, n) in crate::util::image_tokens(text) {
        out.push_str(&text[from..range.start]);
        if (1..=count).contains(&n) {
            out.push_str(&image_slot(n - 1));
        } else {
            out.push_str(&text[range.clone()]);
        }
        from = range.end;
    }
    out.push_str(&text[from..]);
    out
}

/// Whether a pending placeholder stays in the transcript: while its send
/// is under way, or when it was made more than a minute after the newest
/// message of ours the service has (`newest_mine`, in ms).
fn pending_kept(id: &str, newest_mine: i64, in_flight: &HashSet<String>) -> bool {
    in_flight.contains(id) || pending_created_ms(id).is_none_or(|created| created > newest_mine + 60_000)
}

#[cfg(test)]
mod image_slot_tests {
    use super::*;

    #[test]
    fn a_placeholder_is_kept_while_its_send_is_under_way() {
        let uploading = format!("{PENDING_ID}{}", 1_000_000);
        let in_flight: HashSet<String> = [uploading.clone()].into_iter().collect();
        // A message of ours from ten seconds before it is not its answer.
        assert!(pending_kept(&uploading, 990_000, &in_flight));
        // Once the send has returned, the service's copy settles it.
        assert!(!pending_kept(&uploading, 1_030_000, &HashSet::new()));
        // One made well after our newest is still waiting for its own.
        assert!(pending_kept(&uploading, 900_000, &HashSet::new()));
    }

    #[test]
    fn backspace_trims_a_mention_to_its_first_name_then_takes_it_out() {
        use super::ChipBackspace::*;
        let people = vec![
            crate::util::Mention { name: "Julian Ashford".into(), mri: "8:orgid:ko".into() },
            crate::util::Mention { name: "Julian".into(), mri: "8:orgid:ko".into() },
        ];
        let text = "hey @Julian Ashford and @Julian [image 2]";
        assert_eq!(backspace_into_chip(text, 18, &people), Some(Replace(4..18, "@Julian".to_string())));
        assert_eq!(backspace_into_chip(text, 28, &people), Some(Replace(23..28, String::new())));
        assert_eq!(backspace_into_chip(text, 38, &people), Some(RemoveImage(29..38, 2)));
        // Elsewhere, Backspace is the box's own.
        assert_eq!(backspace_into_chip(text, 17, &people), None);
        assert_eq!(backspace_into_chip(text, 22, &people), None);
        assert_eq!(backspace_into_chip(text, 37, &people), None);
    }

    #[test]
    fn tokens_with_a_picture_become_slots_and_survive_the_html() {
        let text = image_tokens_to_slots("see\n[image 1]\nand [image 2] here, not [image 3]", 2);
        assert_eq!(text, format!("see\n{}\nand {} here, not [image 3]", image_slot(0), image_slot(1)));
        let html = crate::util::compose_html(&text);
        assert_eq!(html, format!("<p>see<br>{}<br>and {} here, not [image 3]</p>", image_slot(0), image_slot(1)));
    }
}
