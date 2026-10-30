//! Round avatars as the GPUI app draws them before a picture arrives
//! (`src/ui/look.rs`): a disc of initials on a hue of its own per person,
//! two or three overlapping discs for a group, the calendar glyph for a
//! meeting's chat. Pictures come later, in place of the initials.

use rune::{Color, El, TextStyle, col, el, icon, text};
use teams_model::ChatVm;

use crate::icons;
use crate::look::{self, color};

/// How a chat's avatar is drawn, all of what it draws from.
#[derive(Clone, Hash, PartialEq)]
pub enum Face {
    /// One disc: the initials of `name`, on `key`'s hue.
    One { name: String, key: String },
    /// A group's members, front first: two or three discs.
    Group(Vec<(String, String)>),
    Meeting,
}

impl Face {
    /// A chat's face: a meeting's glyph; a group with known members as
    /// those members (their names from `members_label`, in their ids'
    /// order); else the chat's title on its person's hue (the chat's own
    /// when it has no person).
    pub fn of(chat: &ChatVm) -> Face {
        if chat.is_meeting() {
            return Face::Meeting;
        }
        if chat.user_id.is_none() && chat.member_ids.len() >= 2 {
            let names: Vec<&str> = chat.members_label.split(", ").collect();
            let shown = chat.member_ids.len().min(3);
            let members = (0..shown).map(|i| (names.get(i).copied().unwrap_or("?").to_owned(), chat.member_ids[i].clone())).collect();
            return Face::Group(members);
        }
        Face::One { name: chat.title.clone(), key: chat.user_id.clone().unwrap_or_else(|| chat.id.clone()) }
    }

    /// The avatar, `size` points across.
    pub fn el(&self, size: f32) -> El {
        match self {
            Face::One { name, key } => disc(name, key, size),
            Face::Meeting => {
                let glyph = icon(&icons::MEETING, size * 0.55).color(color(teams_model::theme::Rgba::hsla(0.66, 0.75, 0.82, 1.)));
                col().size(size, size).radius(size / 2.0).fill(color(teams_model::theme::Rgba::hsla(0.66, 0.5, 0.57, 0.28))).center().child(glyph)
            }
            Face::Group(members) if members.len() >= 3 => {
                // Three discs: two above, one below between them.
                let d = size * 0.58;
                let at = |i: usize| disc(&members[i].0, &members[i].1, d);
                el().size(size, size)
                    .child(at(1).pin(Some(0.0), Some(0.0), None, None))
                    .child(at(2).pin(None, Some(0.0), Some(0.0), None))
                    .child(at(0).pin(Some((size - d) / 2.0), None, None, Some(0.0)))
            }
            Face::Group(members) => {
                let d = size * 0.68;
                let at = |i: usize| members.get(i).map(|(name, key)| disc(name, key, d)).unwrap_or_else(el);
                el().size(size, size).child(at(1).pin(None, Some(0.0), Some(0.0), None)).child(at(0).pin(Some(0.0), None, None, Some(0.0)))
            }
        }
    }
}

/// A disc of `name`'s initials on `key`'s hue, `size` points across.
pub fn disc(name: &str, key: &str, size: f32) -> El {
    let (bg, fg) = look::avatar(key);
    initials(name, size, bg, fg, size / 2.0, (size * 0.4).max(9.0))
}

/// A team's rounded square of initials, 20 points across.
pub fn team_square(name: &str, key: &str) -> El {
    let (bg, fg) = look::avatar(key);
    initials(name, 20.0, bg, fg, 5.0, 10.0)
}

fn initials(name: &str, size: f32, bg: Color, fg: Color, radius: f32, font: f32) -> El {
    let label = text(teams_model::initials(name)).font(TextStyle::new(font, 700.0)).color(fg);
    col().size(size, size).radius(radius).fill(bg).center().child(label)
}
