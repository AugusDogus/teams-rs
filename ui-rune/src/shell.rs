//! The window's shell, as the GPUI app's (`src/ui/app/shell.rs`,
//! `src/ui/app/resize.rs` and the sidebar's slide in `src/ui/app.rs`), in
//! rune-kit's `SplitView` (`view.rs`): which view the main pane shows, the
//! sidebar's pane (its width and whether it is folded away, a kit
//! `PaneState`), the sidebar's filter field, and the window's keys.
//!
//! The pane's width is dragged between the GPUI app's limits (below half
//! the narrowest it folds away, as the kit's panes do) and double-clicking
//! its edge returns it to the GPUI app's 280; whatever changed it, it is
//! kept as a setting is once it differs from the width kept and no drag is
//! on (`Teams::prefs_changed`: the live copy saves it, an observer
//! doesn't). The kit tells no drag's end (gap G11), so the poll watches.

use std::cell::Cell;

use rune::{Key, KeyEvent, TextEdit, Tx};
use rune_kit::shell::PaneState;
use teams_model::resize::SidePanel;
use teams_model::{AppView, SideRow};

use crate::prefs::Prefs;
use crate::state::{Pane, Teams};

/// The window's smallest size, the GPUI app's `window_min_size`.
pub const MIN_SIZE: (f32, f32) = (720.0, 480.0);

/// Leave room for the title bar actions and the composer's four buttons.
pub(crate) const MIN_MAIN: f32 = 320.0;

#[derive(Clone, Copy)]
struct Drawer {
    width: f32,
    open: bool,
}

/// The shell's own state.
pub struct Shell {
    /// What the main pane shows. Only the chat view is drawn yet; the
    /// others say so.
    pub view: AppView,
    /// The view the one shown was opened from, which its button goes
    /// back to.
    /// The sidebar's pane: its width when open (the GPUI app's, then as
    /// dragged here) and whether it is folded away. `SplitView`'s grip and
    /// toggle change it.
    pub pane: PaneState,
    // The temporary overlay never changes the docked pane's width or open state.
    drawer: Cell<Option<Drawer>>,
    /// The width last kept in prefs.json (or read from it): the pane's,
    /// once it differs and no drag is on, is kept in its place.
    pub saved_w: f32,
    /// A drag of the settings page's edge is on (`view::resize_handle`):
    /// the width is kept once it ends, as after a drag of the pane's grip.
    pub edge_drag: bool,
    /// Start at the top when the sidebar switches between unread and all chats.
    pub reset_sidebar_scroll: bool,
    /// The section the sidebar list's top row is in, once its own heading
    /// has scrolled out of sight: its name stays pinned over the list.
    pub pinned_section: Option<String>,
    /// Last visible range, for pictures whose identity arrives after layout.
    pub(crate) sidebar_rows: std::ops::Range<usize>,
    /// The sidebar's filter field ("Search"): typing lists only the chats
    /// and channels whose titles have the text.
    pub filter: TextEdit,
    /// The match the keyboard is on while filtering.
    pub filter_ix: usize,
    /// Motion reduced whatever the desktop says (`TEAMS_REDUCED_MOTION`).
    pub reduced_motion: bool,
}

impl Shell {
    pub fn new(prefs: &Prefs) -> Shell {
        let (lo, hi) = SidePanel::Sidebar.bounds();
        // The GPUI app's width is what a double-click on the edge returns
        // to; the saved one is where it starts.
        let pane = PaneState::new(crate::prefs::SIDEBAR_W).range(lo, hi).with_width(prefs.sidebar_w);
        Shell {
            view: AppView::Chat,
            saved_w: pane.width(),
            edge_drag: false,
            reset_sidebar_scroll: false,
            pinned_section: None,
            sidebar_rows: 0..0,
            pane,
            drawer: Cell::new(None),
            filter: TextEdit::new(""),
            filter_ix: 0,
            reduced_motion: false,
        }
    }

    /// The filter's text, as the rows are filtered by it.
    pub fn filter_text(&self) -> &str {
        self.filter.text.trim()
    }

    /// Record the current layout for keyboard commands as well as the view.
    pub(crate) fn layout_sidebar(&self, available: f32, compact: bool) -> bool {
        let narrow = compact || available - self.pane.width() < MIN_MAIN;
        self.drawer.set(narrow.then(|| Drawer {
            width: (available - 54.0).clamp(self.pane.min_width(), 350.0),
            open: self.drawer_open(),
        }));
        narrow
    }

    pub(crate) fn drawer_open(&self) -> bool {
        self.drawer.get().is_some_and(|d| d.open)
    }

    pub(crate) fn dismiss_drawer(&mut self) {
        if let Some(drawer) = self.drawer.get_mut() {
            drawer.open = false;
        }
    }

    pub fn sidebar_w(&self) -> f32 {
        self.drawer.get().map_or(self.pane.width(), |d| d.width)
    }

    /// The sidebar is folded away.
    pub fn collapsed(&self) -> bool {
        !self.drawer.get().map_or(self.pane.is_open(), |d| d.open)
    }
}

/// The conversations among `rows`, in the order the filter's highlight walks.
pub(crate) fn conversations(rows: &[SideRow]) -> impl DoubleEndedIterator<Item = &str> + Clone {
    rows.iter().filter_map(|r| match r {
        SideRow::Conv(c) | SideRow::Channel(c) => Some(c.id.as_str()),
        _ => None,
    })
}

impl Teams {
    /// A view's sidebar button selects that page.
    pub fn view_button(&mut self, view: AppView) {
        self.ui.shell.dismiss_drawer();
        self.leave_settings();
        if self.ui.shell.view != view {
            self.ui.shell.view = view;
            self.view_shown();
        }
    }

    /// Show `view` (the GPUI app's `show_activity`, `show_chat`,
    /// `show_calendar`: a shortcut, the palette).
    pub fn show_view(&mut self, view: AppView) {
        self.ui.shell.dismiss_drawer();
        self.leave_settings();
        self.ui.cal.notice = None;
        self.ui.shell.view = view;
        self.view_shown();
    }

    /// The view just shown: on the chat's, the open chat's box takes the
    /// keyboard (the GPUI app's `show_chat`, which selects the chat open
    /// again); on another, the transcript isn't drawn, so its box lets
    /// the keyboard go and its animations stop, nothing waking the window
    /// for frames nobody sees (its list's rows bring them back on return).
    fn view_shown(&mut self) {
        self.ui.autoscroll = None;
        let activity = self.ui.shell.view == AppView::Activity && self.ui.shell.filter_text().trim().is_empty();
        if self.m.read().sidebar.in_activity() != activity {
            self.refresh_sidebar();
        }
        if self.ui.shell.view == AppView::Chat {
            self.return_keyboard();
            return;
        }
        if self.ui.shell.view == AppView::Activity {
            self.activity_shown();
        }
        if self.ui.shell.view == AppView::Calendar {
            self.calendar_shown();
        }
        if self.ui.shell.view == AppView::Recordings {
            self.recordings_shown();
        }
        for pane in Pane::ALL {
            // Its mention list closes with it (the GPUI app's lives in the
            // box, which isn't drawn).
            let c = self.composer_mut(pane);
            c.edit.focused = false;
            c.picker = None;
            c.stash_selection = None;
            // A call's chat in the meeting window plays on there.
            if pane == Pane::Meeting && !self.call_drawn_here() {
                continue;
            }
            self.m.write().media.show_animations(crate::media::Region::Transcript(pane), Vec::new());
        }
    }

    /// Fold the sidebar away, or bring it back, on the pane's spring (the
    /// kit's disclosure, as its toggle does).
    pub fn set_sidebar_collapsed(&mut self, collapsed: bool, tx: &mut Tx) {
        if let Some(drawer) = self.ui.shell.drawer.get_mut() {
            drawer.open = !collapsed;
        } else {
            self.ui.shell.pane.set_open(!collapsed);
        }
        tx.animated();
    }

    /// A drag of the sidebar's width from outside its pane (the settings
    /// page's edge) `dx` points from where it began, when the sidebar was
    /// `w0` wide: between the GPUI app's limits, never folding away.
    pub fn drag_sidebar(&mut self, w0: f32, dx: f32) {
        self.ui.shell.pane.set_width(SidePanel::Sidebar.dragged(w0, dx, None));
    }

    /// From the poll: the sidebar's width, once it differs from the one
    /// kept and no drag is on, is kept as a setting is (the GPUI app's
    /// `panel_resize_ended`), whatever changed it (a drag of its edge, a
    /// double-click on it, the settings page's edge). While a drag is on,
    /// the poll is asked for again soon, so its end is seen.
    pub fn sidebar_poll(&mut self, tx: &mut Tx) {
        if std::mem::take(&mut self.ui.shell.reset_sidebar_scroll) {
            self.ui.scrollbars.stop(crate::scrollbar::Surface::Sidebar);
            tx.scroll_to_y("sidebar", 0.0);
        }
        let pane = self.ui.shell.pane;
        // The settings page's edge is there only with the page: a drag of
        // it that the page's closing cut off (its release goes to nothing)
        // is over.
        if self.ui.settings.page.is_none() {
            self.ui.shell.edge_drag = false;
        }
        if pane.is_resizing() || self.ui.shell.edge_drag {
            tx.wake_after(std::time::Duration::from_millis(100));
            return;
        }
        if pane.width() == self.ui.shell.saved_w {
            return;
        }
        self.ui.shell.saved_w = pane.width();
        self.m.write().prefs.sidebar_w = pane.width();
        self.prefs_changed();
    }

    /// Open conversation `id` from the sidebar (a click, the filter's
    /// Enter, Alt+Up/Down): the chat view shows it.
    pub fn open_from_sidebar(&mut self, id: &str, tx: &mut Tx) {
        self.show_chat_titled(id, None, tx);
    }

    /// The filter's text changed: the list shows its matches, the keyboard
    /// on the first.
    pub fn filter_changed(&mut self) {
        self.refresh_sidebar();
        self.ui.shell.filter_ix = 0;
    }

    /// Empty the filter: the whole list again.
    pub fn clear_filter(&mut self) {
        self.ui.shell.filter.clear();
        self.filter_changed();
    }

    /// The chat the keyboard is on while filtering.
    pub fn filter_highlight(&self) -> Option<String> {
        let model = self.m.read();
        if self.ui.shell.filter_text().is_empty() {
            return None;
        }
        let mut ids = conversations(&model.sidebar.rows);
        ids.clone().nth(self.ui.shell.filter_ix).or_else(|| ids.next_back()).map(str::to_owned)
    }

    /// Enter in the filter: open the match the keyboard is on and clear
    /// the filter.
    pub fn open_filter_match(&mut self, tx: &mut Tx) {
        let Some(id) = self.filter_highlight() else { return };
        self.clear_filter();
        self.open_from_sidebar(&id, tx);
    }

    /// A key in the focused filter field, before its editor: Escape clears
    /// the filter, then leaves the field; Up and Down walk the matches;
    /// Alt+Up and Alt+Down walk the chats as anywhere else.
    pub fn filter_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        if crate::menus::field::sent_paste(ev, tx) {
            return true;
        }
        if let Some(command) = self.shortcut_command(ev) {
            return self.run_shortcut(command, None, tx);
        }
        let filtering = !self.ui.shell.filter_text().is_empty();
        match ev.key {
            Key::Escape if !self.ui.shell.filter.text.is_empty() => self.clear_filter(),
            Key::Escape => {
                self.ui.shell.dismiss_drawer();
                tx.blur();
            }
            Key::Up if filtering => self.ui.shell.filter_ix = self.ui.shell.filter_ix.saturating_sub(1),
            Key::Down if filtering => {
                let n = self.m.read().sidebar.rows.iter().filter(|r| matches!(r, SideRow::Conv(_) | SideRow::Channel(_))).count();
                self.ui.shell.filter_ix = (self.ui.shell.filter_ix + 1).min(n.saturating_sub(1));
            }
            _ => return false,
        }
        // Nothing keyboard-driven animates, as in the GPUI app.
        tx.instant();
        true
    }

    /// Alt+Up / Alt+Down: the conversation above or below the open one in
    /// the sidebar (the first when none is open).
    pub fn select_adjacent(&mut self, next: bool, tx: &mut Tx) {
        let ids: Vec<String> = self
            .m.read()
            .sidebar
            .rows
            .iter()
            .filter_map(|r| match r {
                SideRow::Conv(c) | SideRow::Channel(c) => Some(c.id.clone()),
                _ => None,
            })
            .collect();
        let Some(last) = ids.len().checked_sub(1) else { return };
        let current = self.open_id(Pane::Main).and_then(|open| ids.iter().position(|id| *id == open));
        let target = match (current, next) {
            (Some(i), true) => (i + 1).min(last),
            (Some(i), false) => i.saturating_sub(1),
            (None, _) => 0,
        };
        let id = ids[target].clone();
        let key = match crate::sidebar_rows::is_channel_row(&self.m.read().sidebar.rows, &id) {
            true => format!("ch-{id}"),
            false => format!("c-{id}"),
        };
        self.open_from_sidebar(&id, tx);
        if std::mem::take(&mut self.ui.shell.reset_sidebar_scroll) {
            self.ui.scrollbars.stop(crate::scrollbar::Surface::Sidebar);
            tx.scroll_key_to(format!("sidebar/sidebar-rows/{key}"), 0.0);
        } else {
            self.reveal_in(crate::scrollbar::Surface::Sidebar, Some("sidebar".into()), key, tx);
        }
    }
}

/// The window's keys (`AppSpec::on_key`), as the GPUI app's root takes
/// them, the official client's shortcuts (Ctrl on Linux, Cmd on macOS):
/// Ctrl+E focuses the sidebar's filter, Ctrl+K opens the search palette,
/// Ctrl+N a new chat, Ctrl+1 Activity, Ctrl+2 the chat, Ctrl+4 the
/// calendar, Ctrl+, settings; Ctrl+Shift+B folds or unfolds the sidebar
/// (the kit's `is_sidebar_toggle`); Alt+Up/Down walk the sidebar's
/// conversations, Escape closes one thing (`escape.rs`).
pub fn on_key(s: &mut Teams, ev: &KeyEvent, tx: &mut Tx) -> bool {
    // Rune sends standalone modifiers directly to the app, bypassing key preview.
    if matches!(ev.key, Key::Modifier { .. }) {
        return tx.focused() == Some("shortcut-capture") && s.edit_shortcut_key(ev, tx);
    }
    // A call's own, ahead of the rest (`call/controls.rs`).
    if s.call_key(ev, tx) {
        return true;
    }
    // Page Up, Page Down, Home and End over a gliding list stop its glide
    // (rune's own paging would be undone by the glide's step).
    if s.page_gliding(ev, tx) {
        return true;
    }
    // The settings page takes none of them, as the GPUI app's.
    if s.settings_open() {
        return s.settings_key(ev);
    }
    if rune_kit::shell::is_sidebar_toggle(ev) {
        let folded = s.ui.shell.collapsed();
        s.set_sidebar_collapsed(!folded, tx);
        return true;
    }
    if let Some(command) = s.shortcut_command(ev) {
        return s.run_shortcut(command, None, tx);
    }
    if s.calendar_key(ev, tx) {
        return true;
    }
    if ev.key == Key::Escape {
        return s.escape(tx);
    }
    // Space plays and pauses the video pressed last (no field had it).
    if matches!(&ev.key, Key::Text(t) if t == " ") && !ev.mods.ctrl && !ev.mods.cmd && !ev.mods.alt {
        return s.video_key();
    }
    false
}
