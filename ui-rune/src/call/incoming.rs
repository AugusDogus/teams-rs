//! A call placed to us, ringing: the GPUI app's card at the top of the
//! main window (`render_incoming_call`), with the caller's face and name
//! and Decline and Accept. The ring repeats on a timer while the card
//! shows (`Teams::ring_again`), and the card goes when the caller gives
//! up.

use rune::{El, Transition, col, row, text};

use crate::chrome::{self, Tone};
use crate::icons;
use crate::look::{self, Look};
use crate::media::Pic;
use crate::state::Teams;

/// The card while a call rings: on the floating surface, its Decline and
/// Accept filled red and green (ours on the Kit's tokens: rune-kit has no
/// filled danger or success button, G13), coming down from the top with a
/// fade and leaving the same way.
pub fn view(s: &Teams, t: &Look) -> Option<El> {
    let k = &t.kit;
    let m = s.m.read();
    let ring = m.call.incoming.as_ref()?;
    let caller = ring.caller_mri.trim_start_matches("8:orgid:").to_owned();
    let picture = s.m.read().media.picture(&Pic::Avatar(caller.clone()));
    let card = chrome::floating(t, row().key("incoming-call").radius(k.radius.xl).px(16.0).py(12.0).gap(14.0).items_center().shrink().min_w(0.0))
        .child(crate::avatar::person(&ring.caller_name, &caller, picture.as_ref(), 44.0))
        // (A long name is cut short: Decline and Accept stay in the window.)
        .child(col().gap(2.0).shrink().min_w(0.0).child(text("Incoming call").font(look::META).color(t.tertiary)).child(t.name(&ring.caller_name).key("incoming-caller").font(k.ty.body_medium).color(t.text).truncate().min_w(0.0)))
        .child(
            row()
                .ml(8.0)
                .gap(8.0)
                .child(chrome::filled(k, "Decline", Some(&icons::PHONE_OFF), Tone::Danger).key("incoming-decline").on_press(|s: &mut Teams| s.decline_incoming()))
                .child(chrome::filled(k, "Accept", Some(&icons::PHONE), Tone::Success).key("incoming-accept").on_press(|s: &mut Teams| s.accept_incoming())),
        )
        .on_press(|_: &mut Teams| {}).cursor(rune::Cursor::Default);
    let arrive = Transition::offset(0.0, -12.0).combined(Transition::opacity());
    Some(row().key("incoming-strip").pin(Some(0.0), Some(14.0), Some(0.0), None).px(14.0).justify_center().transition(arrive).motion(k.motion.overlay).child(card))
}
