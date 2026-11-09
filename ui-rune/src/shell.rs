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

use rune::{Key, KeyEvent, TextEdit, Tx};
use rune_kit::shell::PaneState;
use teams_model::resize::SidePanel;
use teams_model::{AppView, SideRow};

use crate::prefs::Prefs;
use crate::state::{Pane, Teams};

/// The window's smallest size, the GPUI app's `window_min_size`.
pub const MIN_SIZE: (f32, f32) = (720.0, 480.0);

/// The shell's own state.
pub struct Shell {
    /// What the main pane shows. Only the chat view is drawn yet; the
    /// others say so.
    pub view: AppView,
    /// The view the one shown was opened from, which its button goes
    /// back to.
    pub prev_view: AppView,
    /// The sidebar's pane: its width when open (the GPUI app's, then as
    /// dragged here) and whether it is folded away. `SplitView`'s grip and
    /// toggle change it.
    pub pane: PaneState,
    /// The width last kept in prefs.json (or read from it): the pane's,
    /// once it differs and no drag is on, is kept in its place.
    pub saved_w: f32,
    /// A drag of the settings page's edge is on (`view::resize_handle`):
    /// the width is kept once it ends, as after a drag of the pane's grip.
    pub edge_drag: bool,
    /// The sidebar's filter field ("Search"): typing lists only the chats
    /// and channels whose titles have the text.
    pub filter: TextEdit,
    /// The match the keyboard is on while filtering.
    pub filter_ix: usize,
    /// Motion reduced whatever the desktop says (`TEAMS_REDUCED_MOTION`).
    pub reduced_motion: bool,
    /// Whether a spinner breathed in the last view (`motion::spinner`).
    pub breathing: crate::motion::Breathing,
}

impl Shell {
    pub fn new(prefs: &Prefs) -> Shell {
        let (lo, hi) = SidePanel::Sidebar.bounds();
        // The GPUI app's width is what a double-click on the edge returns
        // to; the saved one is where it starts.
        let pane = PaneState::new(crate::prefs::SIDEBAR_W).range(lo, hi).with_width(prefs.sidebar_w);
        Shell {
            view: AppView::Chat,
            prev_view: AppView::Chat,
            saved_w: pane.width(),
            edge_drag: false,
            pane,
            filter: TextEdit::new(""),
            filter_ix: 0,
            reduced_motion: false,
            breathing: Default::default(),
        }
    }

    /// The filter's text, as the rows are filtered by it.
    pub fn filter_text(&self) -> &str {
        self.filter.text.trim()
    }

    /// The sidebar's width when open, which what is laid out against it
    /// reads (the settings page's list, the calendar's month).
    pub fn sidebar_w(&self) -> f32 {
        self.pane.width()
    }

    /// The sidebar is folded away.
    pub fn collapsed(&self) -> bool {
        !self.pane.is_open()
    }
}

impl Teams {
    /// A view's sidebar button (the GPUI app's `view_button`): shows
    /// `view`, or when it is shown already goes back to the view it was
    /// opened from. Opening a view other than the chat's notes where it
    /// was opened from.
    pub fn view_button(&mut self, view: AppView) {
        // A settings page over the view closes first, as in the GPUI app.
        self.leave_settings();
        let shell = &mut self.ui.shell;
        let target = if shell.view == view { shell.prev_view } else { view };
        if target != AppView::Chat && shell.view != target {
            shell.prev_view = shell.view;
        }
        shell.view = target;
        self.view_shown();
    }

    /// Show `view` (the GPUI app's `show_activity`, `show_chat`,
    /// `show_calendar`: a shortcut, the palette), noting the view it was
    /// opened from for its sidebar button.
    pub fn show_view(&mut self, view: AppView) {
        self.leave_settings();
        let shell = &mut self.ui.shell;
        if view != AppView::Chat && shell.view != view {
            shell.prev_view = shell.view;
        }
        shell.view = view;
        self.view_shown();
    }

    /// The view just shown: on the chat's, the open chat's box takes the
    /// keyboard (the GPUI app's `show_chat`, which selects the chat open
    /// again); on another, the transcript isn't drawn, so its box lets
    /// the keyboard go and its animations stop, nothing waking the window
    /// for frames nobody sees (its list's rows bring them back on return).
    fn view_shown(&mut self) {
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
        self.ui.shell.pane.set_open(!collapsed);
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
        self.ui.shell.view = AppView::Chat;
        self.select(Pane::Main, id, tx);
    }

    /// The filter's text changed: the list shows its matches, the keyboard
    /// on the first.
    pub fn filter_changed(&mut self) {
        self.ui.shell.filter_ix = 0;
        self.refresh_sidebar();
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
        let ids = model.sidebar.rows.iter().filter_map(|r| match r {
            SideRow::Conv(c) | SideRow::Channel(c) => Some(c.id.as_str()),
            _ => None,
        });
        ids.clone().nth(self.ui.shell.filter_ix).or_else(|| ids.last()).map(str::to_owned)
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
        if let Some(next) = adjacent_key(ev) {
            self.select_adjacent(next, tx);
            return true;
        }
        let filtering = !self.ui.shell.filter_text().is_empty();
        match ev.key {
            Key::Escape if !self.ui.shell.filter.text.is_empty() => self.clear_filter(),
            Key::Escape => tx.blur(),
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
        self.reveal_in(crate::scrollbar::Surface::Sidebar, None, key, tx);
    }
}

/// Alt+Up is `Some(false)`, Alt+Down `Some(true)`.
fn adjacent_key(ev: &KeyEvent) -> Option<bool> {
    if !ev.mods.alt || ev.mods.ctrl || ev.mods.cmd {
        return None;
    }
    match ev.key {
        Key::Up => Some(false),
        Key::Down => Some(true),
        _ => None,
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
    if !ev.mods.shift && !ev.mods.alt {
        let shortcut = ['e', 'k', 'n', '1', '2', '4', ','].into_iter().find(|&c| ev.is_command(c));
        if let Some(c) = shortcut {
            if c == 'e' && s.ui.shell.collapsed() {
                // A folded sidebar comes back on its spring, the filter
                // taking the keyboard.
                s.set_sidebar_collapsed(false, tx);
                s.ui.shell.filter.focused = true;
                return true;
            }
            match c {
                'e' => s.ui.shell.filter.focused = true,
                'k' => s.open_search(),
                'n' => s.open_new_chat(),
                '1' => s.show_view(AppView::Activity),
                '2' => s.show_view(AppView::Chat),
                '4' => s.show_view(AppView::Calendar),
                _ => s.open_settings(),
            }
            tx.instant();
            return true;
        }
    }
    if let Some(next) = adjacent_key(ev) {
        s.select_adjacent(next, tx);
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
