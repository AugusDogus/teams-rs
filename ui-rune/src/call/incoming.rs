//! A call placed to us, ringing: the GPUI app's card at the top of the
//! main window (`render_incoming_call`), with the caller's face and name
//! and Decline and Accept. The ring repeats on a timer while the card
//! shows (`Teams::ring_again`), and the card goes when the caller gives
//! up.

use rune::{Color, Cursor, El, Icon, TextStyle, col, icon, row, text};

use crate::icons;
use crate::look::{self, Look};
use crate::media::Pic;
use crate::state::Teams;

const NAME: TextStyle = TextStyle::new(15.0, 600.0).lh(20.0);

/// The card while a call rings.
pub fn view(s: &Teams, t: &Look) -> Option<El> {
    let m = s.m.read();
    let ring = m.call.incoming.as_ref()?;
    let caller = ring.caller_mri.trim_start_matches("8:orgid:").to_owned();
    let picture = s.m.read().media.picture(&Pic::Avatar(caller.clone()));
    let button = |key: &str, label: &str, bg: Color, glyph: &'static Icon| {
        row()
            .key(key)
            .h(34.0)
            .px(14.0)
            .gap(8.0)
            .items_center()
            .radius(17.0)
            .fill(bg)
            // The GPUI app's 0.9 under the pointer and 0.7 pressed, as
            // overlays of the card they sit on.
            .hover(look::faded(t.raised, 0.9))
            .press(look::faded(t.raised, 0.7))
            .cursor(Cursor::Pointer)
            .child(icon(glyph, 14.0).color(Color::WHITE))
            .child(text(label.to_owned()).font(look::LABEL_STRONG).color(Color::WHITE))
    };
    // The GPUI app's own red and green for these two.
    let red = rune::color::hex("#d13438").unwrap_or(t.danger);
    let green = rune::color::hex("#2e9e5b").unwrap_or(t.success);
    let card = crate::menu::glass(t, row().key("incoming-call").radius(14.0).px(16.0).py(12.0).gap(14.0).items_center())
        .child(crate::avatar::person(&ring.caller_name, &caller, picture.as_ref(), 44.0))
        .child(col().gap(2.0).child(text("Incoming call").font(look::SMALL).color(t.tertiary)).child(t.name(&ring.caller_name).key("incoming-caller").font(NAME).color(t.text)))
        .child(
            row()
                .ml(8.0)
                .gap(8.0)
                .child(button("incoming-decline", "Decline", red, &icons::PHONE_OFF).on_press(|s: &mut Teams| s.decline_incoming()))
                .child(button("incoming-accept", "Accept", green, &icons::PHONE).on_press(|s: &mut Teams| s.accept_incoming())),
        )
        .on_press(|_: &mut Teams| {});
    Some(row().key("incoming-strip").pin(Some(0.0), Some(14.0), Some(0.0), None).justify_center().child(card))
}
