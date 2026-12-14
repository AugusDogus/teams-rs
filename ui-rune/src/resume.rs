//! Main-window state belongs to the signed-in user. Draft text still has
//! one owner, the draft store. Only apply a selection to that exact draft.
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::atomic::Ordering;

use rune::{App, Tx, WindowPlacement};
use serde::{Deserialize, Serialize};

use crate::composer::Context;
use crate::services::{Cache, Snapshot};
use crate::{Pane, Teams};

const FILE: &str = "window.json";
const MAIN: Pane = Pane::Main;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Saved {
    tenant: String,
    user: String,
    window: Option<Frame>,
    chat: Option<Chat>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Frame {
    position: (i32, i32),
    size: (u32, u32),
    scale: f64,
    maximized: bool,
}

impl Frame {
    fn valid(self) -> bool {
        let (w, h) = self.size;
        (0.25..=16.0).contains(&self.scale) && (1..=65536).contains(&w) && (1..=65536).contains(&h)
            && self.position.0.unsigned_abs() < 1_000_000 && self.position.1.unsigned_abs() < 1_000_000
    }

    fn capture(p: WindowPlacement, previous: Option<Self>) -> Option<Self> {
        if p.minimized || p.full_screen {
            return previous;
        }
        let mut frame = Self { position: p.position, size: p.content_size, scale: p.scale, maximized: p.maximized };
        if p.maximized {
            if let Some((position, size)) = p.restore {
                frame.position = position;
                frame.size = size;
            } else if let Some(normal) = previous {
                frame = Self { maximized: true, ..normal };
            }
        }
        Some(frame).filter(|f| f.valid()).or(previous)
    }

    fn placement(self) -> WindowPlacement {
        WindowPlacement { position: self.position, content_size: self.size, scale: self.scale, maximized: self.maximized, ..Default::default() }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Chat {
    id: String,
    selection: Option<Selection>,
    anchor: Option<(String, f32)>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Selection {
    fingerprint: u64,
    anchor: usize,
    focus: usize,
}

fn fingerprint(text: &str) -> u64 {
    let mut hash = DefaultHasher::new();
    text.hash(&mut hash);
    hash.finish()
}

impl Selection {
    fn capture(s: &Teams) -> Option<Self> {
        let c = s.composer(MAIN);
        let edit = &c.edit;
        if edit.text.is_empty() || matches!(c.context, Context::Edit(_)) || c.sending.is_some() {
            return None;
        }
        Some(Self { fingerprint: fingerprint(&edit.text), anchor: edit.anchor, focus: edit.focus })
    }

    fn apply(&self, s: &mut Teams) {
        let edit = &mut s.composer_mut(MAIN).edit;
        if self.fingerprint == fingerprint(&edit.text) && edit.text.is_char_boundary(self.anchor) && edit.text.is_char_boundary(self.focus) {
            edit.set_selection(self.anchor, self.focus);
        }
    }
}

pub(crate) struct Resume {
    last: Saved,
    frame: Option<Frame>,
    next: f64,
}

impl Resume {
    pub fn load(cache: &Cache, tenant: &str, user: &str) -> Self {
        let last = cache.load::<Saved>(FILE)
            .filter(|s| !user.is_empty() && !tenant.is_empty() && s.user == user && s.tenant == tenant)
            .unwrap_or_else(|| Saved { tenant: tenant.into(), user: user.into(), window: None, chat: None });
        Self { frame: last.window.filter(|f| f.valid()), last, next: 0.0 }
    }

    pub fn window(&self, mut app: App<Teams>) -> App<Teams> {
        if let Some(frame) = self.frame {
            app = app.window_placement(frame.placement());
        }
        // Wayland exposes the applied size, but no global coordinates.
        #[cfg(target_os = "linux")]
        if std::env::var_os("WAYLAND_DISPLAY").is_some() || std::env::var_os("WAYLAND_SOCKET").is_some() {
            return app.on_window_geometry(|s, g, _| {
                if g.has_output {
                    s.remember_placement(WindowPlacement {
                        content_size: g.physical_size, scale: g.scale_factor, maximized: g.maximized,
                        full_screen: g.full_screen, ..Default::default()
                    });
                }
                false
            });
        }
        app.on_placement(|s, p, _| {
            s.remember_placement(p);
            false
        })
    }

    pub fn chat(&self) -> Option<String> {
        self.last.chat.as_ref().map(|chat| chat.id.clone()).filter(|id| !id.is_empty())
    }

    pub fn attach(self, s: &mut Teams, restore: bool) {
        if restore && let Some(chat) = &self.last.chat && s.m.read().open_id(MAIN) == Some(&chat.id) {
            if let Some(selection) = &chat.selection {
                selection.apply(s);
            }
            if let Some((id, offset)) = &chat.anchor && !id.is_empty() && offset.is_finite() && offset.abs() < 100_000.0 {
                s.resume_message(id, *offset);
            }
        }
        s.ui.resume = Some(self);
    }
}

impl Teams {
    fn remember_placement(&mut self, placement: WindowPlacement) {
        if let Some(r) = &mut self.ui.resume {
            r.frame = Frame::capture(placement, r.frame);
        }
    }

    pub(crate) fn remember_window(&mut self, tx: &mut Tx, closing: bool) {
        let Some(r) = self.ui.resume.as_mut() else { return };
        if (!closing && tx.clock() < r.next) || self.svc.sign_out.relaunch.load(Ordering::SeqCst) {
            return;
        }
        r.next = tx.clock() + 2.0;
        if self.jumping(MAIN) {
            return;
        }
        let id = self.open_id(MAIN);
        if id.is_none() || self.ui.at_bottom[MAIN.ix()] {
            self.save_window(id, None);
            return;
        }
        tx.read_anchor(format!("{}/messages", MAIN.transcript_key()), move |s: &mut Teams, anchor, _| {
            if s.open_id(MAIN) == id && !s.svc.sign_out.relaunch.load(Ordering::SeqCst) {
                let row = anchor.and_then(|(key, y)| Some((key.strip_prefix("m-")?.to_owned(), y)));
                s.save_window(id, row);
            }
        });
    }

    fn save_window(&mut self, id: Option<String>, anchor: Option<(String, f32)>) {
        let chat = id.map(|id| {
            let anchor = anchor.or_else(|| {
                if self.ui.at_bottom[MAIN.ix()] { return None }
                self.ui.resume.as_ref()?.last.chat.as_ref().filter(|c| c.id == id)?.anchor.clone()
            });
            Chat { id, selection: Selection::capture(self), anchor }
        });
        let Some(r) = &mut self.ui.resume else { return };
        if r.last.window == r.frame && r.last.chat == chat {
            return;
        }
        r.last.window = r.frame;
        r.last.chat = chat;
        if let Some(writer) = self.svc.writer() {
            writer.save(self.svc.cache.clone(), FILE.to_owned(), Snapshot::Window(r.last.clone()));
        }
    }
}

#[cfg(test)]
#[path = "resume_tests.rs"]
mod tests;
