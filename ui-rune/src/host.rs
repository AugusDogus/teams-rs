//! The model the app's windows share: the main window and the meeting's
//! each have a state of their own (rune gives every window one, and calls
//! a window's handlers with its own), with the UI state that window draws
//! (`WinUi`) and a handle on the one [`Model`] both draw from, as the GPUI
//! app's one `AppRoot` serves both of its windows.
//!
//! The handle lends the model out to read ([`Shared::read`]) or to change
//! ([`Shared::write`], which takes the handle mutably). Inside one window
//! the borrow checker keeps the two apart, as for a field; the windows
//! take turns on the UI thread, so neither ever finds the other's borrow
//! open. Each handle counts its window's writes (but those to what only
//! its window draws, [`Shared::write_here`]); a window that changed the
//! model announces it, and the other draws again (`windows.rs`).

use std::cell::{Cell, Ref, RefCell, RefMut};
use std::rc::Rc;

use crate::state::Model;

/// One of the app's windows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Win {
    Main,
    /// The meeting's own window, which a call is drawn in when the
    /// settings say so (the GPUI app's `CallWindow`).
    Meeting,
}

impl Win {
    pub const COUNT: usize = 2;

    pub fn ix(self) -> usize {
        self as usize
    }

    /// The window beside this one.
    pub fn other(self) -> Win {
        match self {
            Win::Main => Win::Meeting,
            Win::Meeting => Win::Main,
        }
    }
}

/// A window's handle on the shared model.
pub struct Shared {
    inner: Rc<Inner>,
    win: Win,
}

struct Inner {
    model: RefCell<Model>,
    /// By [`Win`]: how many times its handle lent the model out to change.
    writes: [Cell<u64>; Win::COUNT],
    /// By [`Win`]: how many times it announced a change the other window
    /// draws.
    changes: [Cell<u64>; Win::COUNT],
}

impl Shared {
    /// The main window's handle on `model`.
    pub fn new(model: Model) -> Shared {
        Shared { inner: Rc::new(Inner { model: RefCell::new(model), writes: Default::default(), changes: Default::default() }), win: Win::Main }
    }

    /// The model, to read.
    pub fn read(&self) -> Ref<'_, Model> {
        self.inner.model.borrow()
    }

    /// The model, to change; counted as this window's write.
    pub fn write(&mut self) -> RefMut<'_, Model> {
        let writes = &self.inner.writes[self.win.ix()];
        writes.set(writes.get() + 1);
        self.inner.model.borrow_mut()
    }

    /// The model, to change what the other window doesn't draw (the call's
    /// surface while it is drawn here, a picture's frame clock): not
    /// counted, so that window isn't woken to draw itself again for it.
    pub fn write_here(&mut self) -> RefMut<'_, Model> {
        self.inner.model.borrow_mut()
    }

    /// A handle on the same model for window `win`.
    pub fn for_window(&self, win: Win) -> Shared {
        Shared { inner: self.inner.clone(), win }
    }

    /// The window this handle is.
    pub fn win(&self) -> Win {
        self.win
    }

    /// How many writes window `win` has made.
    pub fn writes_by(&self, win: Win) -> u64 {
        self.inner.writes[win.ix()].get()
    }

    /// This window changed what the other one draws.
    pub fn announce(&self) {
        let changes = &self.inner.changes[self.win.ix()];
        changes.set(changes.get() + 1);
    }

    /// How many changes window `win` has announced.
    pub fn changes_by(&self, win: Win) -> u64 {
        self.inner.changes[win.ix()].get()
    }

    /// Whether `other` is a handle on this same model.
    pub fn same_model(&self, other: &Shared) -> bool {
        Rc::ptr_eq(&self.inner, &other.inner)
    }
}
