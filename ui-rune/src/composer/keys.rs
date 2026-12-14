//! The composer's keys, ahead of its editor, as the GPUI app's root
//! captures them for the box (`src/ui/app.rs`, `src/ui/composer.rs`):
//! while the mention picker is up for the `@name` at the caret, Up and Down
//! move its choice, Enter and Tab put it in and Escape closes it (once the
//! caret has left its query it closes, and the key is the box's); Escape
//! otherwise closes one thing (the window's chain, `escape.rs`, whose step
//! for the box is its edit, reply or attachments), the box keeping the
//! keyboard as the GPUI app's does; Up in an empty box edits our last
//! message; Backspace right after a chip edits the chip; Ctrl+B, Ctrl+I,
//! Ctrl+U and Ctrl+Shift+S wrap the selection in markdown markers;
//! Ctrl+Shift+9 (or Ctrl+Shift+.) makes its lines a quote; Alt+Up and
//! Alt+Down walk the sidebar as anywhere else; Tab indents as the GPUI
//! app's textarea does (its `IndentInline`), keeping the keyboard. Enter
//! sends through the field's submit, Shift+Enter breaks the line.

use rune::{Key, KeyEvent, Tx};
use teams_model::AppView;
use teams_model::composer::{ChipBackspace, Wrap, backspace_into_chip, last_editable, trimmed_mention};
use teams_core::util::renumber_image_tokens;

use super::Context;
use crate::state::{Pane, Teams};

/// No modifier held (Shift aside, which `shift` says).
fn plain(ev: &KeyEvent, shift: bool) -> bool {
    let m = ev.mods;
    m.shift == shift && !m.cmd && !m.ctrl && !m.alt && !m.logo
}

impl Teams {
    /// A key in `pane`'s focused box, before its editor: whether it was
    /// taken.
    pub fn composer_key(&mut self, pane: Pane, ev: &KeyEvent, tx: &mut Tx) -> bool {
        if crate::menus::field::sent_paste(ev, tx) {
            self.probe_paste(pane);
            return true;
        }
        if self.stash_key(pane, ev, tx) {
            return true;
        }
        if self.picker_current(pane) && self.picker_key(pane, ev) {
            tx.instant();
            return true;
        }
        if let Some(command) = self.shortcut_command(ev) {
            return self.run_shortcut(command, Some(pane), tx);
        }
        let taken = match &ev.key {
            // With nothing to close, the box keeps the keyboard.
            Key::Escape if plain(ev, false) => {
                if !self.hush_suggestion(pane) {
                    self.escape(tx);
                }
                true
            }
            Key::Up if plain(ev, false) => self.edit_last(pane),
            Key::Backspace if plain(ev, false) => self.backspace_chip(pane),
            Key::Tab if plain(ev, false) => self.accept_suggested_hint(pane) || self.indent_composer(pane),
            Key::Command('b') if !ev.mods.shift => self.wrap_selection(pane, Wrap::Bold),
            Key::Command('i') if !ev.mods.shift => self.wrap_selection(pane, Wrap::Italic),
            Key::Command('u') if !ev.mods.shift => self.wrap_selection(pane, Wrap::Underline),
            Key::Command('s') if ev.mods.shift => self.wrap_selection(pane, Wrap::Strike),
            // Red words (`==`), the official client's font colour.
            Key::Command('r' | 'R') if ev.mods.shift => self.wrap_selection(pane, Wrap::Red),
            // Ctrl+Shift+9 (Slack's and Google's) or Ctrl+Shift+. (the
            // `>` a quote's line starts with), whichever character the
            // layout gives the key with Shift held.
            Key::Command('9' | '(' | '.' | '>') if ev.mods.shift => self.toggle_quote(pane),
            // Ctrl+Shift+V: the clipboard's words alone (`paste_plain`).
            // rune leaves the key to us (its paste is Ctrl+V with no
            // Shift), and reads the clipboard off the event thread.
            Key::Command('v' | 'V') if ev.mods.shift => {
                tx.read_clipboard(move |s: &mut Teams, content: &rune::ClipboardContent, _: &mut Tx| {
                    s.paste_plain(pane, content);
                });
                true
            }
            _ => false,
        };
        if taken {
            tx.instant();
        }
        taken
    }

    /// The picker's keys; whether one was taken.
    fn picker_key(&mut self, pane: Pane, ev: &KeyEvent) -> bool {
        let selected = self.composer(pane).picker.as_ref().map_or(0, |p| p.selected);
        match ev.key {
            Key::Up if plain(ev, false) => self.move_picker(pane, -1),
            Key::Down if plain(ev, false) => self.move_picker(pane, 1),
            Key::Enter | Key::Tab if plain(ev, false) => self.pick(pane, selected),
            Key::Escape if plain(ev, false) => self.composer_mut(pane).picker = None,
            _ => return false,
        }
        true
    }

    /// Up in an empty box edits the last thing we said (not one on its
    /// way, nor a recording), unless an edit is under way already.
    fn edit_last(&mut self, pane: Pane) -> bool {
        let c = self.composer(pane);
        if self.ui.shell.view != AppView::Chat || !c.edit.text.trim().is_empty() || matches!(c.context, Context::Edit(_)) {
            return false;
        }
        let Some(id) = self.m.read().panes[pane.ix()].conv.as_ref().and_then(|conv| last_editable(conv.messages()).map(|i| conv.messages()[i].id.clone())) else {
            return false;
        };
        self.start_edit(pane, &id);
        true
    }

    /// Backspace with the caret right after a chip: a mention of several
    /// words is trimmed to its first (still picked), one of a word taken
    /// out; a picture's token goes with its picture (an edit's own, or a
    /// staged one), the later tokens counting one lower.
    fn backspace_chip(&mut self, pane: Pane) -> bool {
        let c = self.composer(pane);
        let (a, b) = c.edit.range();
        if a != b {
            return false;
        }
        let Some(edit) = backspace_into_chip(&c.edit.text, b, &c.mentions) else { return false };
        let text = c.edit.text.clone();
        match edit {
            ChipBackspace::Replace(range, replacement) => {
                let c = self.composer_mut(pane);
                trimmed_mention(&text, &range, &replacement, &mut c.mentions);
                c.edit.set_selection(range.start, range.end);
                c.edit.insert(&replacement);
            }
            ChipBackspace::RemoveImage(range, n) => {
                let c = self.composer_mut(pane);
                let kept = c.kept_images();
                if (1..=kept).contains(&n) {
                    // One of the edited message's own pictures: out it goes.
                    if let Context::Edit(e) = &mut c.context {
                        e.images.remove(n - 1);
                    }
                    let now = renumber_image_tokens(&text, n);
                    let at = text.bytes().zip(now.bytes()).take_while(|(x, y)| x == y).count().min(range.start).min(now.len());
                    c.set_text(&now);
                    c.edit.set_caret(at);
                } else if n > kept && n - kept - 1 < c.staged.images.len() {
                    self.remove_staged_image(pane, n - kept - 1);
                    return true;
                } else {
                    c.edit.set_selection(range.start, range.end);
                    c.edit.insert("");
                }
            }
        }
        self.composer_changed(pane);
        true
    }

    /// Tab in the box, as gpui-component's `IndentInline` (two spaces, its
    /// default tab): at the caret with nothing selected; else at the start
    /// of each line the selection touches, the selection growing to take
    /// them in. Never focus traversal: the box keeps the keyboard.
    fn indent_composer(&mut self, pane: Pane) -> bool {
        const INDENT: &str = "  ";
        let c = self.composer_mut(pane);
        let (a, b) = c.edit.range();
        if a == b {
            c.edit.insert(INDENT);
        } else {
            let (text, (start, end)) = indent_lines(&c.edit.text, a, b, INDENT);
            c.set_text(&text);
            c.edit.set_selection(start, end);
        }
        self.composer_changed(pane);
        true
    }

    /// Make the lines the selection touches (the caret's line with nothing
    /// selected) a quote, or ordinary again where they all are one, as one
    /// undo step: the `> ` lines the send makes a `<blockquote>` of, which
    /// the box draws as the quote they will be. The lines stay selected; a
    /// lone caret goes to its line's end.
    pub fn toggle_quote(&mut self, pane: Pane) -> bool {
        let c = self.composer_mut(pane);
        let (a, b) = c.edit.range();
        let (text, (start, end)) = teams_core::util::toggle_quote(&c.edit.text, a, b);
        if text != c.edit.text {
            c.replace_text(&text);
            c.edit.set_selection(if a == b { end } else { start }, end);
            self.composer_changed(pane);
        }
        true
    }

    /// Whether [`Self::toggle_quote`] would take the quote off the lines
    /// the selection touches, for its menu row's name.
    pub fn selection_is_quoted(&self, pane: Pane) -> bool {
        let edit = &self.composer(pane).edit;
        let (a, b) = edit.range();
        teams_core::util::toggle_quote(&edit.text, a, b).0.len() < edit.text.len()
    }

    /// Wrap the selection in `wrap`'s markers, the same text selected
    /// inside them; with nothing selected a pair goes in, the caret between.
    fn wrap_selection(&mut self, pane: Pane, wrap: Wrap) -> bool {
        let c = self.composer_mut(pane);
        let (a, b) = c.edit.range();
        let (_, inner) = wrap.apply(&c.edit.text, a..b);
        let delim = wrap.delimiter();
        let selected = c.edit.selected().to_owned();
        c.edit.insert(&format!("{delim}{selected}{delim}"));
        c.edit.set_selection(inner.start, inner.end);
        self.composer_changed(pane);
        true
    }
}

/// `text` with `indent` at the start of each line that `a..b` touches,
/// and the selection that takes in those lines, from the first one's
/// start (gpui-component's `indent` with a selection).
fn indent_lines(text: &str, a: usize, b: usize, indent: &str) -> (String, (usize, usize)) {
    let start = text[..a].rfind('\n').map_or(0, |i| i + 1);
    let mut out = String::with_capacity(text.len() + indent.len());
    out.push_str(&text[..start]);
    let mut added = 0;
    for (n, line) in text[start..b].split('\n').enumerate() {
        if n > 0 {
            out.push('\n');
        }
        out.push_str(indent);
        out.push_str(line);
        added += indent.len();
    }
    out.push_str(&text[b..]);
    (out, (start, b + added))
}

#[cfg(test)]
mod tests {
    use super::indent_lines;

    #[test]
    fn a_selection_indents_every_line_it_touches_from_the_first_ones_start() {
        let (text, sel) = indent_lines("one\ntwo\nthree", 5, 10, "  ");
        assert_eq!(text, "one\n  two\n  three");
        assert_eq!(sel, (4, 14));
        let (text, sel) = indent_lines("solo", 1, 3, "  ");
        assert_eq!((text.as_str(), sel), ("  solo", (0, 5)));
    }
}
