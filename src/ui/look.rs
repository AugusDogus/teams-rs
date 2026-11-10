//! How people and names are drawn, shared by the app's views: round avatars
//! (picture, or coloured initials) and names as plain text or, in streamer
//! mode, scrambled smudges. A `Look` is a cheap snapshot of the two inputs
//! (the mode, and the loaded pictures), so views rendered outside `AppRoot`
//! can draw the same thing without reading the app.

use std::collections::HashMap;
use std::sync::Arc;

use gpui::prelude::*;
use gpui::{div, px, AnyElement, FontWeight, Styled};

use super::app::{avatar_colors, clip_name, initials, ChatVm};

#[derive(Clone)]
pub struct Look {
    pub streamer: bool,
    /// Profile pictures by user id.
    pub avatars: Arc<HashMap<String, Arc<gpui::Image>>>,
}

impl PartialEq for Look {
    fn eq(&self, other: &Self) -> bool {
        self.streamer == other.streamer && Arc::ptr_eq(&self.avatars, &other.avatars)
    }
}

/// A meeting's avatar: the meeting is not its people, so the calendar
/// glyph on a purple disc, as the official client draws it.
/// The round tile a group's faces sit in: a mid grey that shows faintly
/// on a dark sidebar and a light one alike.
fn group_tile(size: f32) -> gpui::Div {
    div().flex_shrink_0().size(px(size)).relative().rounded_full().bg(gpui::hsla(0., 0., 0.5, 0.2))
}

/// The lit half of a segmented switch: a translucent wash on a dark
/// track; on a light one an opaque raised pill over its shadow (a shadow
/// under a translucent fill shows through it as a smudge).
pub fn lit_segment<E: gpui::Styled>(el: E, t: &crate::theme::Theme) -> E {
    // (Clearly lifted off its track: the choice reads without comparing
    // two greys.)
    if t.is_dark { el.bg(crate::theme::mix(t.canvas, t.text, 0.2)).font_weight(gpui::FontWeight::SEMIBOLD) } else { el.bg(t.raised).shadow_sm().font_weight(gpui::FontWeight::SEMIBOLD) }
}

pub fn meeting_disc(size: f32) -> AnyElement {
    div()
        .flex_shrink_0()
        .size(px(size))
        .rounded_full()
        .bg(gpui::hsla(0.66, 0.5, 0.57, 0.28))
        .flex()
        .items_center()
        .justify_center()
        .child(super::icons::icon("meeting", size * 0.55, gpui::hsla(0.66, 0.75, 0.82, 1.)))
        .into_any_element()
}

impl Look {
    /// Render a round avatar: the real profile picture if fetched (blurred in
    /// streamer mode), else a colored disc of initials. The color is keyed by
    /// `color_key` (a user id where possible) so distinct people never
    /// collide. `name` is shown as given: pass [`Self::shown_name`] /
    /// [`Self::avatar_title`] for people so streamer mode scrambles it.
    pub fn avatar_el(&self, name: &str, color_key: &str, user_id: Option<&str>, size: f32) -> AnyElement {
        let base = div()
            .flex_shrink_0()
            .size(px(size))
            .rounded_full()
            .overflow_hidden();
        if let Some(image) = user_id.and_then(|u| self.avatars.get(u)) {
            if self.streamer {
                if let Some(blurred) = super::streamer::blurred_avatar(image, size) {
                    return base
                        .child(gpui::img(blurred).size_full().rounded_full())
                        .into_any_element();
                }
            } else {
                return base
                    .child(gpui::img(image.clone()).size_full().rounded_full())
                    .into_any_element();
            }
        }
        let (bg, fg) = avatar_colors(color_key);
        base.flex()
            .items_center()
            .justify_center()
            .bg(bg)
            .text_color(fg)
            .text_size(px((size * 0.4).max(9.)))
            .font_weight(FontWeight::BOLD)
            .child(initials(name))
            .into_any_element()
    }

    /// A person's name as shown in the UI: plain text, or a smudge in
    /// streamer mode. Inherits the caller's text style.
    pub fn name_el(&self, name: &str) -> AnyElement {
        if self.streamer {
            super::streamer::redacted(name.to_string())
        } else {
            name.to_string().into_any_element()
        }
    }

    /// A person's name as it may be shown in plain text: scrambled in
    /// streamer mode (for initials of people without a known id).
    pub fn shown_name(&self, name: &str) -> String {
        if self.streamer { super::streamer::scramble(name) } else { name.to_string() }
    }

    /// A chat's title for its initials: scrambled in streamer mode (group and
    /// team names can identify an employer as surely as a person's name).
    pub fn avatar_title(&self, chat: &ChatVm) -> String {
        self.shown_name(&chat.title)
    }

    /// A chat's avatar. Group chats with known members get their members'
    /// faces inside one shared round tile, so a group reads as one thing the
    /// size of a person's disc; everything else a single disc (picture, or
    /// initials from the title).
    pub fn chat_avatar_el(&self, chat: &ChatVm, size: f32) -> AnyElement {
        if chat.is_meeting() {
            return meeting_disc(size);
        }
        if chat.user_id.is_none() && chat.member_ids.len() >= 2 {
            // The members' names joined with ", ", in the ids' order, so
            // each disc's initials are its owner's (the picture wins when
            // loaded).
            let names: Vec<&str> = chat.members_label.split(", ").collect();
            if chat.member_ids.len() >= 3 {
                // Three discs: one below, two above.
                let d = size * 0.5;
                let inset = size * 0.04;
                let disc = |i: usize| {
                    self.avatar_el(
                        &self.shown_name(names.get(i).copied().unwrap_or("?")),
                        &chat.member_ids[i],
                        Some(&chat.member_ids[i]),
                        d,
                    )
                };
                return group_tile(size)
                    .child(div().absolute().top(px(inset * 2.)).left(px(inset)).child(disc(1)))
                    .child(div().absolute().top(px(inset * 2.)).right(px(inset)).child(disc(2)))
                    .child(div().absolute().bottom(px(inset)).left(px((size - d) / 2.)).child(disc(0)))
                    .into_any_element();
            }
            let d = size * 0.6;
            let inset = size * 0.06;
            let back = self.avatar_el(
                &self.shown_name(names.get(1).copied().unwrap_or("?")),
                &chat.member_ids[1],
                Some(&chat.member_ids[1]),
                d,
            );
            let front = self.avatar_el(
                &self.shown_name(names.first().copied().unwrap_or("?")),
                &chat.member_ids[0],
                Some(&chat.member_ids[0]),
                d,
            );
            return group_tile(size)
                .child(div().absolute().top(px(inset)).right(px(inset)).child(back))
                .child(div().absolute().bottom(px(inset)).left(px(inset)).child(front))
                .into_any_element();
        }
        let color_key = chat.user_id.clone().unwrap_or_else(|| chat.id.clone());
        self.avatar_el(&self.avatar_title(chat), &color_key, chat.user_id.as_deref(), size)
    }

    /// A chat's title, smudged in streamer mode: people's names, and group,
    /// channel and team names alike.
    pub fn chat_title_el(&self, chat: &ChatVm) -> AnyElement {
        self.name_el(&chat.title)
    }

    /// How a box holding a name clips: truncating normally, but in streamer
    /// mode the smudge clips itself (its blur must spill past the text box),
    /// so the parent only keeps the text on one line.
    pub fn name_clip<E: Styled>(&self, e: E) -> E {
        clip_name(e, self.streamer)
    }
}
