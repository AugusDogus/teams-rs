//! Round avatars as the GPUI app draws them (`src/ui/look.rs`): a person's
//! picture once it has come, else a disc of initials on a hue of its own
//! per person; two or three overlapping discs for a group, each its
//! member's picture or initials; the calendar glyph for a meeting's chat.
//! In streamer mode (the look's) a picture is blurred inside its round
//! frame and initials are a scrambled name's, as are the labels.

use rune::{Color, El, SurfaceFit, TextStyle, col, el, icon, text};
use teams_model::ChatVm;

use crate::icons;
use crate::look::{self, Look, color};
use crate::media::{Pic, Picture};
use crate::state::Model;

/// How a chat's avatar is drawn, all of what it draws from.
#[derive(Clone, Hash, PartialEq)]
pub enum Face {
    /// One disc: a person's picture, or the initials of `name` on `key`'s
    /// hue.
    One(Disc),
    /// A group's members, front first: two or three discs.
    Group(Vec<Disc>),
    Meeting,
}

/// One person's disc.
#[derive(Clone, Hash, PartialEq)]
pub struct Disc {
    pub name: String,
    /// What its hue is keyed by: a person's id where there is one.
    pub key: String,
    pub picture: Option<Picture>,
}

impl Disc {
    fn el(&self, size: f32) -> El {
        person(&self.name, &self.key, self.picture.as_ref(), size)
    }
}

pub(crate) fn chat_picture(chat: &ChatVm, model: &Model) -> Option<Picture> {
    let pic = chat.user_id.clone().map(Pic::Avatar).or_else(|| model.sidebar.bot_icon(chat))?;
    model.media.picture(&pic)
}

impl Face {
    /// A chat's face: a meeting's glyph; a group with known members as
    /// those members (their names from `members_label`, in their ids'
    /// order); else the chat's title, with its person's picture when it
    /// has one and it has come, on its person's hue (the chat's own when
    /// it has no person).
    pub fn of(chat: &ChatVm, model: &Model) -> Face {
        FaceState::of(chat, model).to_face(chat)
    }

    /// The people whose pictures a chat's face draws: its person, or a
    /// group's first two or three members.
    pub fn people(chat: &ChatVm) -> Vec<String> {
        if chat.is_meeting() {
            return Vec::new();
        }
        match &chat.user_id {
            Some(id) => vec![id.clone()],
            None if chat.member_ids.len() >= 2 => chat.member_ids.iter().take(3).cloned().collect(),
            None => Vec::new(),
        }
    }

    /// The avatar, `size` points across.
    pub fn el(&self, size: f32) -> El {
        match self {
            Face::One(disc) => disc.el(size),
            Face::Meeting => {
                let glyph = icon(&icons::MEETING, size * 0.55).color(color(teams_model::theme::Rgba::hsla(0.66, 0.75, 0.82, 1.)));
                col().size(size, size).radius(size / 2.0).fill(color(teams_model::theme::Rgba::hsla(0.66, 0.5, 0.57, 0.28))).center().child(glyph)
            }
            Face::Group(members) if members.len() >= 3 => {
                // Three discs: two above, one below between them.
                let d = size * 0.58;
                let at = |i: usize| members[i].el(d);
                el().size(size, size)
                    .child(at(1).pin(Some(0.0), Some(0.0), None, None))
                    .child(at(2).pin(None, Some(0.0), Some(0.0), None))
                    .child(at(0).pin(Some((size - d) / 2.0), None, None, Some(0.0)))
            }
            Face::Group(members) => {
                let d = size * 0.68;
                let at = |i: usize| members.get(i).map(|m| m.el(d)).unwrap_or_else(el);
                el().size(size, size).child(at(1).pin(None, Some(0.0), Some(0.0), None)).child(at(0).pin(Some(0.0), None, None, Some(0.0)))
            }
        }
    }
}

/// Borrowed avatar inputs hashed by `memo`; converted into `Face` only on miss.
#[derive(Hash)]
#[cfg_attr(not(target_arch = "wasm32"), expect(clippy::large_enum_variant, reason = "Hash borrowed avatar inputs on the stack without allocating per visible group on every render."))]
pub(crate) enum FaceState<'a> {
    Meeting,
    Group {
        members_label: &'a str,
        ids: &'a [String],
        pics: [Option<Picture>; 3],
    },
    One {
        key: &'a str,
        pic: Option<Picture>,
    },
}

impl<'a> FaceState<'a> {
    pub(crate) fn of(chat: &'a ChatVm, model: &Model) -> FaceState<'a> {
        let media = &model.media;
        if chat.is_meeting() {
            return FaceState::Meeting;
        }
        if chat.user_id.is_none() && chat.member_ids.len() >= 2 {
            let ids = &chat.member_ids[..chat.member_ids.len().min(3)];
            let pics = std::array::from_fn(|k| ids.get(k).and_then(|id| media.picture(&Pic::Avatar(id.clone()))));
            return FaceState::Group { members_label: &chat.members_label, ids, pics };
        }
        let pic = chat_picture(chat, model);
        FaceState::One { key: chat.user_id.as_deref().unwrap_or(chat.id.as_str()), pic }
    }

    pub(crate) fn to_face(&self, chat: &ChatVm) -> Face {
        match self {
            FaceState::Meeting => Face::Meeting,
            FaceState::Group { members_label, ids, pics } => {
                let mut names = members_label.split(", ");
                let members = ids
                    .iter()
                    .zip(pics.iter())
                    .map(|(id, picture)| Disc {
                        name: names.next().unwrap_or("?").to_owned(),
                        key: id.clone(),
                        picture: picture.clone(),
                    })
                    .collect();
                Face::Group(members)
            }
            FaceState::One { key, pic } => Face::One(Disc {
                name: chat.title.clone(),
                key: (*key).to_owned(),
                picture: pic.clone(),
            }),
        }
    }
}

/// A person's avatar, `size` points across: their picture, round, when
/// there is one; else their initials on `key`'s hue. In streamer mode the
/// picture is blurred as the GPUI app's `blurred_avatar` draws it, inside
/// a frame that keeps its round edge. Someone who dialled in (`4:` and
/// their number) has no picture and a number makes no initials: a phone
/// stands in on their hue (the GPUI app's `avatar_el`).
pub fn person(name: &str, key: &str, picture: Option<&Picture>, size: f32) -> El {
    let t = Look::current();
    let name = t.shown(name);
    let r = size / 2.0;
    if key.starts_with("4:") {
        let (bg, fg) = look::avatar(key);
        return col().role("image").label(name.into_owned()).size(size, size).radius(r).fill(bg).center().child(icon(&icons::PHONE, size * 0.45).color(fg));
    }
    match picture.and_then(|p| t.picture_pixels(p)) {
        Some(pixels) if t.streamer => el()
            .role("image")
            .label(name.into_owned())
            .size(size, size)
            .radius(r)
            .clip_rounded(r)
            .child(el().size(size, size).pixels_fit(pixels, SurfaceFit::Fill).blur(t.picture_blur())),
        Some(pixels) => el().role("image").label(name.into_owned()).size(size, size).radius(r).pixels_fit(pixels, SurfaceFit::Fill),
        None => {
            let (bg, fg) = look::avatar(key);
            initials(&name, size, bg, fg, r, (size * 0.4).max(9.0))
        }
    }
}

/// A disc of `name`'s initials (a scrambled name's in streamer mode) on
/// `key`'s hue, `size` points across.
pub fn disc(name: &str, key: &str, size: f32) -> El {
    person(name, key, None, size)
}

/// A team's rounded square of `letters` (its tile's, which no other
/// team's shows: `spaces::team_tile_labels`), 20 points across.
pub fn team_square(letters: &str, key: &str) -> El {
    let (bg, fg) = look::avatar(key);
    col().size(20.0, 20.0).shrink_by(0.0).radius(5.0).fill(bg).center().child(text(letters).font(TextStyle::new(10.0, 700.0)).color(fg))
}

fn initials(name: &str, size: f32, bg: Color, fg: Color, radius: f32, font: f32) -> El {
    let label = text(teams_model::initials(name)).font(TextStyle::new(font.min(size * 0.55), 700.0)).color(fg);
    col().size(size, size).radius(radius).fill(bg).center().child(label)
}
