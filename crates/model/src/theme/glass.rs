//! Frosted glass, as T3 Code layers it: a translucent surface with an
//! outline, a blur (and a saturation) of what is behind, a hair of light
//! along its top edge in the dark, and a shadow to float by. What a UI
//! does with these is its own; these are the numbers.

use super::{Rgba, Theme};

/// A box shadow: colour, offset, blur radius and spread, in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shadow {
    pub color: Rgba,
    pub x: f32,
    pub y: f32,
    pub blur: f32,
    pub spread: f32,
    /// Drawn inside the box (a highlight along an edge) rather than under it.
    pub inset: bool,
}

/// A frosted-glass surface: see [`Theme::glass_surface`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glass {
    pub surface: Rgba,
    pub outline: Rgba,
    /// A hair of light along the top edge inside (the dark).
    pub highlight: Option<Rgba>,
    pub shadow: Option<Shadow>,
    /// The blur's standard deviation (CSS `blur()`'s length).
    pub blur: f32,
    /// `saturate()` on what is behind.
    pub saturation: f32,
}

impl Glass {
    /// The shadow under the glass (a default deep one when the theme names
    /// none), and the highlight along its top edge inside when it has one.
    pub fn shadows(&self) -> Vec<Shadow> {
        let mut shadows = vec![self.shadow.unwrap_or(Shadow { color: Rgba::BLACK.opacity(0.5), x: 0., y: 12., blur: 32., spread: -14., inset: false })];
        if let Some(highlight) = self.highlight {
            shadows.push(Shadow { color: highlight, x: 0., y: 1., blur: 0., spread: 0., inset: true });
        }
        shadows
    }
}

/// How far what is behind a dialog's backdrop is blurred.
pub const BACKDROP_BLUR: f32 = 4.;

impl Theme {
    /// The frosted glass the composer is made of (T3 Code's composer's):
    /// its surface at the glass opacity, in the dark a little lighter than
    /// the canvas with a hair of light along its top edge, in the light the
    /// card colour under a soft shadow; a faint outline either way; and
    /// what is under it blurred and saturated. Menus, pickers and cards
    /// float on the same glass.
    pub fn glass_surface(&self) -> Glass {
        if self.is_dark {
            Glass {
                surface: Rgba::mix(self.canvas, Rgba::WHITE, 0.04).with_alpha(self.glass_opacity),
                outline: Rgba::WHITE.opacity(0.05),
                highlight: Some(Rgba::WHITE.opacity(0.03)),
                shadow: None,
                blur: 16.,
                saturation: 1.08,
            }
        } else {
            Glass {
                surface: self.composer.with_alpha(self.glass_opacity),
                outline: Rgba::BLACK.opacity(0.08),
                highlight: None,
                blur: 12.,
                saturation: 1.14,
                shadow: Some(Shadow { color: Rgba::BLACK.opacity(0.4), x: 0., y: 12., blur: 28., spread: -18., inset: false }),
            }
        }
    }

    /// The glass a dialog (and the command palette) sits on (T3 Code's
    /// dialog glass): the canvas at the glass opacity, frosted as the
    /// composer is, with its own outline and a deep shadow (in the dark, a
    /// hair of light along the top edge inside as well).
    pub fn dialog_glass(&self) -> Glass {
        let dark = self.is_dark;
        Glass {
            surface: self.canvas.with_alpha(self.glass_opacity),
            outline: if dark { Rgba::WHITE.opacity(0.08) } else { self.text.with_alpha(0.10) },
            highlight: dark.then(|| Rgba::WHITE.opacity(0.04)),
            shadow: Some(Shadow {
                color: Rgba::BLACK.opacity(if dark { 0.9 } else { 0.65 }),
                x: 0.,
                y: 24.,
                blur: if dark { 72. } else { 64. },
                spread: if dark { -20. } else { -24. },
                inset: false,
            }),
            blur: if dark { 16. } else { 12. },
            saturation: if dark { 1.08 } else { 1.14 },
        }
    }

    /// What a dialog dims the window with (T3 Code's dialog backdrop): the
    /// canvas at 60 % (64 % in the dark), over a light blur
    /// ([`BACKDROP_BLUR`]).
    pub fn backdrop(&self) -> Rgba {
        self.canvas.with_alpha(if self.is_dark { 0.64 } else { 0.60 })
    }
}
