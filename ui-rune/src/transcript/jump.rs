//! Landing on a message: a forward's header on the original (a chat,
//! unread or not, opens at its newest, as the GPUI app's). The row is
//! revealed (rune builds it if it is outside the virtual window), then on
//! the next frame put 48 pt below the viewport's top, as the GPUI app's
//! jump leaves context above it (`JUMP_CONTEXT`), and its bubble flashes:
//! an accent wash at 35% that fades out over 1.6 s (`flash_overlay`). A
//! message not loaded yet waits for the conversation's newest page while
//! one is on its way (a chat just opened). Look up distant chat messages
//! directly and keep bounded backwards paging as a fallback.

use std::time::Duration;

use rune::{Curve, Easing, El, Transition, Tx, el};

use crate::look::Look;
use crate::state::{Pane, Teams};
use crate::sync::{Fetch, Older};
use crate::timers::Timer;

/// How far below the viewport's top a jumped-to message lands.
pub const CONTEXT: f32 = 48.0;
/// How many older pages a jump looks through for its message.
const PAGES: u8 = 8;
/// How long a jumped-to bubble's flash takes to fade (the GPUI app's
/// `FLASH`), in seconds.
pub const FLASH: f64 = 1.6;
/// The flash's wash at its brightest.
const FLASH_ALPHA: f32 = 0.35;

/// A jumped-to message's flash in a pane.
#[derive(Clone, Debug, PartialEq)]
pub struct Flash {
    /// The message's id.
    pub id: String,
    /// Lit, on the first frame it shows; fading after it, until `until`
    /// on the poll clock.
    pub lit: bool,
    pub until: f64,
}

/// A jump under way in a pane.
#[derive(Clone, Debug, PartialEq)]
pub struct Jump {
    /// The message's id.
    pub id: String,
    pub phase: Phase,
    pages_left: u8,
    // An ordinary jump highlights the message. A restored position is silent.
    restored_offset: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// A channel's last message may be a reply or an unrendered system event.
    UnreadChannel,
    /// Reveal its row.
    Seek,
    /// Waiting on the page centered on this message.
    LookingUp,
    /// The timestamp lookup failed. Try the ordinary history cursor.
    PageBack,
    /// Its row is built: place it.
    Place,
}

impl Teams {
    /// Land `pane` on message `id` from the next frame on.
    pub fn jump_to_message(&mut self, pane: Pane, id: &str) {
        self.ui.transcript.jumps[pane.ix()] = Some(Jump { id: id.to_owned(), phase: Phase::Seek, pages_left: PAGES, restored_offset: None });
    }

    pub(crate) fn jump_to_unread_channel_message(&mut self, id: String) {
        self.ui.transcript.jumps[Pane::Main.ix()] = Some(Jump { id, phase: Phase::UnreadChannel, pages_left: 0, restored_offset: None });
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn resume_message(&mut self, id: &str, offset: f32) {
        self.ui.transcript.jumps[Pane::Main.ix()] = Some(Jump {
            id: id.to_owned(), phase: Phase::Seek, pages_left: PAGES, restored_offset: Some(offset),
        });
    }

    /// A scroll supersedes a delayed jump, except when a draft needs the
    /// original to determine whether it can safely be inserted as a reply.
    pub(crate) fn cancel_scroll_jump(&mut self, pane: Pane) {
        if self.composer(pane).pending_suggestion.is_none() {
            self.ui.transcript.jumps[pane.ix()] = None;
        }
    }

    pub(crate) fn history_page_failed(&mut self, pane: Pane) -> bool {
        let Some(jump) = &mut self.ui.transcript.jumps[pane.ix()] else { return false };
        // Don't retry the same failing page eight times. The reader can
        // still scroll to retry, and a new jump can still try by timestamp.
        jump.pages_left = 0;
        true
    }

    /// Whether `pane` has a jump under way.
    pub fn jumping(&self, pane: Pane) -> bool {
        self.ui.transcript.jumps[pane.ix()].is_some()
    }

    pub(crate) fn finding_message(&self, pane: Pane) -> bool {
        self.ui.transcript.jumps[pane.ix()].as_ref().is_some_and(|j| j.phase == Phase::LookingUp)
    }

    fn lookup_message(&mut self, pane: Pane, id: &str) -> bool {
        let Ok(timestamp) = id.parse::<i64>() else { return false };
        if timestamp <= 0 || timestamp.to_string() != id {
            return false;
        }
        let (chat, visit) = {
            let model = self.m.read();
            let Some(conv) = &model.panes[pane.ix()].conv else { return false };
            if teams_model::is_channel(&conv.id) || teams_model::send::draft_members(&conv.id).is_some() {
                return false;
            }
            (conv.id.clone(), conv.net.opened_at)
        };
        self.svc.spawn(
            move |client| async move { client.get_messages_around(&chat, timestamp).await },
            move |s, result, _| {
                if !s.same_visit(pane, visit) {
                    return false;
                }
                let Some(jump) = &mut s.ui.transcript.jumps[pane.ix()] else { return false };
                if jump.phase != Phase::LookingUp || jump.id != timestamp.to_string() {
                    return false;
                }
                jump.phase = Phase::PageBack;
                if let Ok(page) = result {
                    s.merge_context(pane, timestamp, page);
                }
                true
            },
        )
    }

    /// Take each pane's jump a step: reveal the row, then place it and
    /// light its flash, which starts fading the frame after. Called at the
    /// start of every frame (the app's poll) and when a chat opens.
    pub fn advance_jumps(&mut self, tx: &mut Tx) -> bool {
        let mut changed = false;
        for pane in Pane::ALL {
            // A flash lit by the last poll has been drawn lit: it fades
            // now, not in the poll that lights it.
            if self.fade_flash(pane) {
                tx.animated();
                changed = true;
            }
            changed |= self.advance_jump(pane, tx);
        }
        changed
    }

    /// The message `pane`'s flash is on, and whether it is still lit.
    pub fn flash_of(&self, pane: Pane, id: &str) -> Option<bool> {
        self.ui.transcript.flash[pane.ix()].as_ref().filter(|f| f.id == id).map(|f| f.lit)
    }

    /// A lit flash, shown for a frame, starts fading: its wash goes to
    /// nothing on a 1.6 s tween, and a timer takes it away then.
    fn fade_flash(&mut self, pane: Pane) -> bool {
        let Some(flash) = self.ui.transcript.flash[pane.ix()].as_mut().filter(|f| f.lit) else { return false };
        let until = self.ui.clock.now() + FLASH;
        flash.lit = false;
        flash.until = until;
        self.ui.timers.arm(until, Timer::FlashOver(pane));
        true
    }

    /// `pane`'s flash timer fired at `now`: a flash done fading goes.
    pub fn end_flash(&mut self, pane: Pane, now: f64) -> bool {
        let over = self.ui.transcript.flash[pane.ix()].as_ref().is_some_and(|f| !f.lit && f.until <= now);
        if over {
            self.ui.transcript.flash[pane.ix()] = None;
        }
        over
    }

    fn advance_jump(&mut self, pane: Pane, tx: &mut Tx) -> bool {
        let Some(mut jump) = self.ui.transcript.jumps[pane.ix()].clone() else { return false };
        // A channel notification can name a reply without its parent.
        // Retry this lookup when the channel's posts arrive after the click.
        if pane == Pane::Main && matches!(jump.phase, Phase::Seek | Phase::UnreadChannel) && jump.restored_offset.is_none() {
            let parent = self.m.read().panes[pane.ix()].conv.as_ref().and_then(|conv| {
                conv.threads.iter().find(|(_, replies)| replies.iter().any(|m| m.id == jump.id)).map(|(root, _)| root.clone())
            });
            if let Some(root) = parent {
                let was_open = self.thread_open();
                self.open_thread(&root);
                self.thread_slides_open(was_open, tx);
                self.jump_to_message(Pane::Thread, &jump.id);
                jump.id = root;
                jump.phase = Phase::Seek;
            }
        }
        // The jump moves the list: a glide or fling on it stops, before the
        // poll would ask for its step (`scrollbars_poll` runs after this).
        self.ui.scrollbars.stop(crate::scrollbar::Surface::Transcript(pane));
        let was = jump.phase;
        let loaded = self.m.read().panes[pane.ix()].conv.as_ref().is_some_and(|c| c.messages().iter().any(|m| m.id == jump.id));
        let key = format!("m-{}", jump.id);
        let next = match (jump.phase, jump.restored_offset) {
            (Phase::UnreadChannel | Phase::Seek | Phase::LookingUp | Phase::PageBack, _) if loaded => {
                // An unmounted row needs a single ancestor key as its scope.
                // The transcript path contains several keys, so use the pane.
                tx.scroll_into_view_in(pane.key(), key);
                tx.wake_after(Duration::ZERO);
                Some(Jump { phase: Phase::Place, ..jump })
            }
            // On startup the network waits for the native window's first frame.
            (Phase::Seek, Some(_)) if matches!(&self.svc.backend, crate::Backend::Online(online) if !online.started) => Some(jump),
            (Phase::LookingUp, _) => Some(jump),
            (Phase::UnreadChannel, _) => {
                let loading = self.m.read().panes[pane.ix()].conv.as_ref().is_some_and(|c| c.net.fetch != Fetch::Idle);
                loading.then_some(jump)
            }
            (Phase::Seek | Phase::PageBack, _) => {
                // Wait for pages in flight before choosing a cursor. Prefer
                // one direct lookup to walking back through the entire chat.
                let net = self.m.read().panes[pane.ix()].conv.as_ref().map(|c| (c.net.fetch, c.net.older.clone()));
                match net {
                    Some((fetch, _)) if fetch != Fetch::Idle => Some(jump),
                    Some((_, Older::Loading)) => Some(jump),
                    Some(_) if jump.phase == Phase::Seek && self.lookup_message(pane, &jump.id) => {
                        Some(Jump { phase: Phase::LookingUp, ..jump })
                    }
                    Some((_, Older::Next(_))) if jump.pages_left > 0 => {
                        self.load_older(pane);
                        Some(Jump { phase: Phase::PageBack, pages_left: jump.pages_left - 1, ..jump })
                    }
                    _ => {
                        log::info!("jump: message {} isn't in the loaded history", jump.id);
                        if jump.restored_offset.is_none() {
                            self.notify(if self.svc.online() {
                                "Couldn’t load the original message. It may be unavailable."
                            } else {
                                "The original message is further back than the loaded history"
                            });
                        }
                        None
                    }
                }
            }
            (Phase::Place, Some(offset)) => {
                tx.scroll_key_to(row_path(pane, &jump.id), offset);
                tx.instant();
                None
            }
            (Phase::Place, None) => {
                // By its key path in this pane's list: the other pane can
                // hold a row keyed the same (a thread's root is in the
                // channel and in its thread), and a bare key would move
                // whichever is first.
                tx.scroll_key_to(row_path(pane, &jump.id), CONTEXT);
                // Lit on the next frame's drawing, fading from the one after.
                self.ui.transcript.flash[pane.ix()] = Some(Flash { id: jump.id.clone(), lit: true, until: f64::INFINITY });
                tx.wake_after(Duration::ZERO);
                None
            }
        };
        let changed = next.as_ref().map(|j| j.phase) != Some(was);
        self.ui.transcript.jumps[pane.ix()] = next;
        changed
    }
}

/// Message `id`'s row in `pane`'s list, as a key path (the row's nearest
/// keyed ancestors are the list and its viewport, inside the pane).
pub fn row_path(pane: Pane, id: &str) -> String {
    format!("{}/messages/m-{id}", pane.transcript_key())
}

/// A jumped-to bubble's flash over it (the GPUI app's `flash_overlay`), its
/// corners the bubble's:
/// the accent wash at 35% while `lit`, fading to nothing over [`FLASH`]
/// once not. It takes no input.
pub fn flash_overlay(lit: bool, t: &Look) -> El {
    el().key("flash")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .radius(t.kit.radius.lg)
        .fill(t.accent.alpha(FLASH_ALPHA))
        .opacity(if lit { 1.0 } else { 0.0 })
        .opacity_motion(Curve::tween(FLASH as f32, Easing::LINEAR))
        // Lit at once, and gone once faded, with no motion of its own.
        .transition(Transition::none())
}
