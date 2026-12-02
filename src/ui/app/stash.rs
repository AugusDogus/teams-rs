//! The message stash, after T3 Code's prompt stash (see
//! `teams_model::stash`): the stash shortcut sets the message being
//! written aside with its pictures and files and empties the box; in an
//! empty box it brings the one stashed message back, or opens the list
//! when there are several. A tab over the box's right shoulder says how
//! many are set aside and opens the list.
//!
//! What T3 Code's has and this does not: the tab's pulse as a message is
//! stashed. What differs: a stashed picture or file is kept whole on disk
//! beside the stash (T3 Code re-encodes pictures into the browser's
//! storage, and drops what does not fit), so nothing is left out or
//! expires. A reply's banner is the chat's, not the message's, and stays.

use super::*;
use teams_model::stash::{Stash, StashEntry, StashedFile, StashedMention};

/// The stash's list, open over a pane's box.
pub(in crate::ui) struct StashMenu {
    pub pane: Pane,
    /// The row the keys act on.
    pub highlighted: usize,
}

const STASH_FILE: &str = "stash.json";

impl AppRoot {
    pub(super) fn load_stash() -> Stash {
        store::load(STASH_FILE).unwrap_or_default()
    }

    /// Where the stashed pictures and files are kept: beside the stash, or
    /// for a copy that keeps nothing, in a folder of its own that goes
    /// with the session.
    fn stash_dir() -> std::path::PathBuf {
        if store::persists() {
            store::cache_dir().join("stash")
        } else {
            std::env::temp_dir().join(format!("teams-stash-{}", std::process::id()))
        }
    }

    fn stashed_path(id: &str, place: usize, name: &str) -> std::path::PathBuf {
        // The name alone: a file's own name never names a folder.
        let name = std::path::Path::new(name).file_name().and_then(|n| n.to_str()).unwrap_or("file");
        Self::stash_dir().join(id).join(place.to_string()).join(name)
    }

    fn save_stash(&self) {
        store::save(STASH_FILE, &self.stash);
    }

    fn forget_stashed_files(id: &str) {
        let _ = std::fs::remove_dir_all(Self::stash_dir().join(id));
    }

    /// The stash's menu, when it is open over the pane being drawn.
    fn stash_menu_here(&self) -> Option<&StashMenu> {
        self.stash_menu.as_ref().filter(|menu| menu.pane == self.pane)
    }

    pub(in crate::ui) fn stash_menu_open_here(&self) -> bool {
        self.stash_menu_here().is_some()
    }

    pub(in crate::ui) fn close_stash_menu(&mut self, cx: &mut Context<Self>) -> bool {
        let open = self.stash_menu.take().is_some();
        if open {
            cx.notify();
        }
        open
    }

    pub(in crate::ui) fn toggle_stash_menu(&mut self, cx: &mut Context<Self>) {
        self.stash_menu = match self.stash_menu.take() {
            Some(menu) if menu.pane == self.pane => None,
            _ => Some(StashMenu { pane: self.pane, highlighted: 0 }),
        };
        chat!(self).composer_focus_pending = true;
        cx.notify();
    }

    /// The stash shortcut (T3 Code's `composer.stash`): with a message in
    /// the box, set it aside; with an empty box, bring the one stashed
    /// message back, or open the list where there is another number of
    /// them. A message being edited is not stashed: the shortcut is taken
    /// and does nothing.
    pub(in crate::ui) fn stash_shortcut(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.enter_focused_pane(window, cx);
        if self.view != AppView::Chat || chat!(self).editing_msg.is_some() || chat!(self).sending {
            return;
        }
        let empty = self.composer_markdown(cx).trim().is_empty() && !chat!(self).has_pending_attachments();
        if !empty {
            self.stash_current_message(cx);
        } else if let [only] = self.stash.entries() {
            let id = only.id.clone();
            self.restore_stashed(&id, cx);
        } else {
            self.toggle_stash_menu(cx);
        }
    }

    /// Set the current pane's message aside: written to the stash first,
    /// the box emptied only once that held, so a failure costs nothing.
    fn stash_current_message(&mut self, cx: &mut Context<Self>) {
        let created_ms = chrono::Utc::now().timestamp_millis();
        self.stash_serial += 1;
        let id = format!("{created_ms}-{}", self.stash_serial);
        let chat = &chat!(self);
        let pictures: Vec<(StashedFile, &[u8])> = chat.pending_images.iter().map(|p| (StashedFile { name: p.name.clone(), anonymise: p.anonymise }, p.bytes.as_slice())).collect();
        let files: Vec<(StashedFile, &[u8])> = chat.pending_files.iter().map(|f| (StashedFile { name: f.name.clone(), anonymise: f.anonymise }, f.bytes.as_slice())).collect();
        for (place, (file, bytes)) in pictures.iter().chain(&files).enumerate() {
            let path = Self::stashed_path(&id, place, &file.name);
            let written = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&path, bytes));
            if let Err(e) = written {
                Self::forget_stashed_files(&id);
                self.status = Some(format!("The message was not stashed: {} could not be written to {} ({e}). It is still in the box, with everything attached to it.", file.name, path.display()));
                cx.notify();
                return;
            }
        }
        let entry = StashEntry {
            id,
            created_ms,
            text: self.composer_markdown(cx).trim().to_string(),
            mentions: chat.composer_mentions.borrow().iter().map(|m| StashedMention { name: m.name.clone(), mri: m.mri.clone(), kind: m.kind.clone() }).collect(),
            pictures: pictures.into_iter().map(|(file, _)| file).collect(),
            files: files.into_iter().map(|(file, _)| file).collect(),
        };
        if let Some(evicted) = self.stash.push(entry) {
            Self::forget_stashed_files(&evicted.id);
            self.status = Some(format!("The oldest stashed message was discarded: the stash holds {}, and it was removed to make room.", Stash::MAX_ENTRIES));
        }
        self.save_stash();
        let chat = &mut chat!(self);
        chat.pending_images.clear();
        chat.pending_files.clear();
        chat.composer_mentions.borrow_mut().clear();
        chat.mention_picker = None;
        chat.emoji_completion = None;
        chat.pending_clear = true;
        chat.composer_focus_pending = true;
        self.stash_menu = None;
        // (A suggested draft set aside is no longer the box's.)
        self.suggested_left_box(cx);
        cx.notify();
    }

    /// Bring the stashed message `id` back into the current pane's box,
    /// after what is there, and take it out of the stash.
    pub(in crate::ui) fn restore_stashed(&mut self, id: &str, cx: &mut Context<Self>) {
        if chat!(self).editing_msg.is_some() {
            self.status = Some("A stashed message can't be brought into a message being edited. Finish or cancel the edit first; the stash is as it was.".into());
            cx.notify();
            return;
        }
        let Some(entry) = self.stash.take(id) else { return };
        self.save_stash();
        self.stash_menu = None;
        let anonymise = |file: &StashedFile| file.anonymise;
        let mut missing: Vec<String> = Vec::new();
        let pictures_in_box = chat!(self).editing_images.len() + chat!(self).pending_images.len();
        let mut text = entry.text.clone();
        // A picture that can't be read back goes, its token with it; the
        // ones after it count one lower.
        let mut place_in_box = 0usize;
        for (place, picture) in entry.pictures.iter().enumerate() {
            match std::fs::read(Self::stashed_path(&entry.id, place, &picture.name)) {
                Ok(bytes) => {
                    let (format, dims) = (guess_image_format(&bytes), image_dimensions(&bytes));
                    chat!(self).pending_images.push(PendingImage::new(bytes, format, dims, picture.name.clone(), anonymise(picture)));
                    place_in_box += 1;
                }
                Err(_) => {
                    text = crate::util::renumber_image_tokens(&text, place_in_box + 1);
                    missing.push(picture.name.clone());
                }
            }
        }
        for (place, file) in entry.files.iter().enumerate() {
            match std::fs::read(Self::stashed_path(&entry.id, entry.pictures.len() + place, &file.name)) {
                Ok(bytes) => chat!(self).pending_files.push(PendingFile::new(bytes, file.name.clone(), anonymise(file))),
                Err(_) => missing.push(file.name.clone()),
            }
        }
        Self::forget_stashed_files(&entry.id);
        {
            let mut mentions = chat!(self).composer_mentions.borrow_mut();
            for m in &entry.mentions {
                if !mentions.iter().any(|have| have.mri == m.mri && have.name == m.name) {
                    mentions.push(crate::util::Mention { name: m.name.clone(), mri: m.mri.clone(), kind: m.kind.clone() });
                }
            }
        }
        let current = self.composer_markdown(cx);
        let next = Stash::restored_text(&current, &text, pictures_in_box);
        if next != current {
            // The box takes it at the next frame, by hand, which raises no
            // change: the chat's draft is noted here.
            if let Some(conv) = chat!(self).selected.clone() {
                self.drafts.insert(conv.clone(), next.clone());
                self.draft_changes.insert(conv, Some(next.clone()));
            }
            chat!(self).pending_prefill = Some(next);
        }
        chat!(self).composer_focus_pending = true;
        if !missing.is_empty() {
            self.status = Some(format!(
                "The stashed message is back in the box without {}: {} no longer in the stash's folder ({}). Attach {} again before sending.",
                missing.join(", "),
                if missing.len() == 1 { "it is" } else { "they are" },
                Self::stash_dir().display(),
                if missing.len() == 1 { "it" } else { "them" },
            ));
        }
        cx.notify();
    }

    pub(in crate::ui) fn delete_stashed(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(entry) = self.stash.take(id) {
            Self::forget_stashed_files(&entry.id);
            self.save_stash();
        }
        if self.stash.is_empty() {
            self.stash_menu = None;
        } else if let Some(menu) = &mut self.stash_menu {
            menu.highlighted = menu.highlighted.min(self.stash.len() - 1);
        }
        cx.notify();
    }

    /// The list's keys, while it is open over the current pane: the
    /// arrows move the highlight round.
    pub(in crate::ui) fn move_stash_highlight(&mut self, down: bool, cx: &mut Context<Self>) -> bool {
        let count = self.stash.len();
        let Some(menu) = self.stash_menu.as_mut().filter(|menu| menu.pane == self.pane) else { return false };
        if count > 0 {
            menu.highlighted = if down { (menu.highlighted + 1) % count } else { (menu.highlighted + count - 1) % count };
            cx.notify();
        }
        true
    }

    /// Enter brings the highlighted message back.
    pub(in crate::ui) fn restore_highlighted_stash(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(menu) = self.stash_menu_here() else { return false };
        match self.stash.entries().get(menu.highlighted).map(|entry| entry.id.clone()) {
            Some(id) => self.restore_stashed(&id, cx),
            None => {
                self.close_stash_menu(cx);
            }
        }
        true
    }

    /// The stash shortcut's delete (T3 Code's Mod+Backspace in the list).
    pub(in crate::ui) fn delete_highlighted_stash(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(menu) = self.stash_menu_here() else { return false };
        if let Some(id) = self.stash.entries().get(menu.highlighted).map(|entry| entry.id.clone()) {
            self.delete_stashed(&id, cx);
        }
        true
    }

    /// What the stash adds over the box: its list while that is open, else
    /// its tab while anything is stashed.
    pub(super) fn render_stash_dock(&self, cx: &mut Context<Self>) -> (Option<AnyElement>, Option<AnyElement>) {
        match self.stash_menu_here() {
            Some(menu) => (Some(self.render_stash_menu(menu.highlighted, cx)), None),
            None if !self.stash.is_empty() => (None, Some(self.render_stash_tab(cx))),
            None => (None, None),
        }
    }

    /// T3 Code's `ComposerStashBadge`: a banner as wide as its words at the
    /// box's right shoulder, a bookmark, "Stash" and the count.
    fn render_stash_tab(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = Theme::current(cx);
        let count = self.stash.len();
        let hover = t.text;
        super::composer::attached_banner(&t)
            .id("stash-tab")
            .flex_none()
            .ml_auto()
            .pl(px(10.))
            .pr(px(10.))
            .gap(px(6.))
            .text_color(t.text_secondary)
            .cursor_pointer()
            .hover(move |d| d.text_color(hover))
            .a11y_button(format!("Stashed messages: {count}. Open stash."))
            .child(icon("bookmark", 14., t.text_secondary))
            .child("Stash")
            .child(div().text_color(t.text_tertiary).child(count.to_string()))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_stash_menu(cx)))
            .into_any_element()
    }

    /// T3 Code's `ComposerStashMenu`: the banner opened into a list, its
    /// head closing it, a row a message (its words, what it holds, how
    /// long ago, and a cross that deletes it).
    fn render_stash_menu(&self, highlighted: usize, cx: &mut Context<Self>) -> AnyElement {
        let t = Theme::current(cx);
        let now = chrono::Utc::now().timestamp_millis();
        let head = h_flex()
            .id("stash-head")
            .min_h(px(24.))
            .px(px(6.))
            .gap(px(6.))
            .items_center()
            .rounded(px(8.))
            .cursor_pointer()
            .a11y_button("Close stash")
            .child(icon("bookmark", 14., t.text_secondary))
            .child(div().flex_1().text_color(t.text_secondary).child("Stash"))
            .child(div().text_color(t.text_tertiary).child(self.stash.len().to_string()))
            .child(icon("chevron-down", 14., t.text_tertiary))
            .on_click(cx.listener(|this, _, _, cx| {
                this.close_stash_menu(cx);
            }));
        let rows: Vec<AnyElement> = if self.stash.is_empty() {
            let key = self.prefs.keybindings.label(crate::ui::keymap::Command::ComposerStash);
            let how = key.map(|key| format!(" Press {key} with a message in the box to stash it.")).unwrap_or_default();
            vec![div().min_h(px(24.)).px(px(26.)).flex().items_center().text_color(t.text_secondary).child(format!("Nothing stashed yet.{how}")).into_any_element()]
        } else {
            self.stash.entries().iter().enumerate().map(|(ix, entry)| self.render_stash_row(ix, entry, ix == highlighted, now, &t, cx)).collect()
        };
        super::composer::attached_banner(&t)
            .id("stash-menu")
            .flex_col()
            .items_stretch()
            .gap(px(2.))
            .a11y_list("Stashed messages")
            .child(head)
            .child(v_flex().id("stash-rows").max_h(px(208.)).overflow_y_scroll().gap(px(1.)).children(rows))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.close_stash_menu(cx);
            }))
            .into_any_element()
    }

    fn render_stash_row(&self, ix: usize, entry: &StashEntry, highlighted: bool, now_ms: i64, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let snippet = match &self.body_smudge {
            Some(_) if !entry.text.trim().is_empty() => "Stashed message".to_string(),
            _ => Stash::snippet(entry),
        };
        // (With no words the row already says what it holds.)
        let held = Some(entry.pictures.len() + entry.files.len()).filter(|held| *held > 0 && !snippet.starts_with('('));
        let (id, delete_id) = (entry.id.clone(), entry.id.clone());
        let hover_bg = t.overlay;
        let cross_hover = t.overlay_strong;
        h_flex()
            .id(SharedString::from(format!("stash-row-{}", entry.id)))
            .min_h(px(24.))
            .px(px(6.))
            .gap(px(6.))
            .items_center()
            .rounded(px(6.))
            .cursor_pointer()
            .when(highlighted, |d| d.bg(t.overlay))
            .hover(move |d| d.bg(hover_bg))
            .a11y_row(format!("Restore stashed message: {snippet}"), highlighted)
            .on_mouse_move(cx.listener(move |this, _, _, cx| {
                if let Some(menu) = this.stash_menu.as_mut().filter(|menu| menu.highlighted != ix) {
                    menu.highlighted = ix;
                    cx.notify();
                }
            }))
            .child(icon("file", 14., t.text_tertiary))
            .child(div().flex_1().min_w_0().truncate().text_color(t.text).child(snippet))
            .children(held.map(|held| h_flex().flex_none().gap(px(3.)).items_center().text_color(t.text_tertiary).child(icon("paperclip", 12., t.text_tertiary)).child(held.to_string())))
            .child(div().flex_none().text_color(t.text_tertiary).child(stashed_ago(entry.created_ms, now_ms)))
            .child(
                div()
                    .id(SharedString::from(format!("stash-delete-{}", entry.id)))
                    .flex_none()
                    .size(px(20.))
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .hover(move |d| d.bg(cross_hover))
                    .a11y_button("Delete stashed message")
                    .child(icon("x", 13., t.text_secondary))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.delete_stashed(&delete_id, cx);
                    })),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.restore_stashed(&id, cx)))
            .into_any_element()
    }
}

/// How long ago a message was stashed, as short as the sidebar's times.
fn stashed_ago(created_ms: i64, now_ms: i64) -> String {
    let minutes = (now_ms - created_ms).max(0) / 60_000;
    match minutes {
        0 => "now".to_string(),
        1..=59 => format!("{minutes}m"),
        60..=1439 => format!("{}h", minutes / 60),
        _ => format!("{}d", minutes / 1440),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_stashed_message_says_how_long_ago_briefly() {
        let at = |minutes: i64| super::stashed_ago(0, minutes * 60_000);
        assert_eq!((at(0), at(1), at(59), at(60), at(1439), at(1440), at(4000)), ("now".into(), "1m".into(), "59m".into(), "1h".into(), "23h".into(), "1d".into(), "2d".into()));
        // A clock set back does not count down.
        assert_eq!(super::stashed_ago(5_000_000, 0), "now");
    }
}
