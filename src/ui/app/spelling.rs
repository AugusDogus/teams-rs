//! Spelling in the composer: a misspelled word is underlined as the box
//! paints (the styler, `rich_composer.rs`), and a right-click on one puts
//! what it may have been meant to be, and "Add to dictionary", at the top
//! of the box's menu, as Chromium's spellchecker does in Discord and the
//! official client. The words and the checking are `teams_core::spell`.

use super::*;

/// The misspelled word a right-click was on, and what the menu offers
/// for it.
pub(in crate::ui) struct SpellFix {
    range: std::ops::Range<usize>,
    word: String,
    suggestions: Vec<String>,
}

/// What the box's menu shows for the last right-click in it.
#[derive(Default)]
pub(in crate::ui) struct ComposerMenu {
    /// The misspelled word under the click, if it was on one.
    fix: Option<SpellFix>,
    has_selection: bool,
}

impl AppRoot {
    /// A right-click in the current pane's box, after the box has put the
    /// caret where it was: the misspelled word there, if any, is
    /// remembered for the menu, which opens when the button comes up.
    /// (The menu is built while the box is being updated, when its text
    /// cannot be read; here it can.)
    pub(in crate::ui) fn note_composer_right_click(&mut self, cx: &mut Context<Self>) {
        let (text, cursor, has_selection) = {
            let state = chat!(self).input.read(cx);
            (state.value().to_string(), state.cursor(), !state.selected_range().is_empty())
        };
        let fix = chat!(self).rich.styler.misspelled_at(&text, cursor).and_then(|range| {
            let word = text.get(range.clone())?.to_string();
            let suggestions = crate::spell::speller()?.suggest(&word);
            Some(SpellFix { range, word, suggestions })
        });
        chat!(self).composer_menu = ComposerMenu { fix, has_selection };
    }

    /// What `pane`'s box's menu shows: the words offered for the
    /// misspelled word under the click (none when nothing fits; `None`
    /// when the click was not on one), and whether text is selected.
    pub(in crate::ui) fn composer_menu_rows(&self, pane: Pane) -> (Option<Vec<String>>, bool) {
        let menu = &self.chat_at(pane).composer_menu;
        (menu.fix.as_ref().map(|fix| fix.suggestions.clone()), menu.has_selection)
    }

    /// The menu's `ix`th suggestion goes in over the misspelled word, the
    /// caret after it. Nothing happens when the text has changed under
    /// the menu.
    pub(in crate::ui) fn apply_spell_fix(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(fix) = chat!(self).composer_menu.fix.take() else { return };
        let Some(replacement) = fix.suggestions.get(ix).cloned() else { return };
        let text = chat!(self).input.read(cx).value().to_string();
        if text.get(fix.range.clone()) != Some(fix.word.as_str()) {
            return;
        }
        chat!(self).input.update(cx, |state, cx| {
            state.set_selected_range(fix.range.clone(), cx);
            state.replace(replacement.clone(), window, cx);
            let end = fix.range.start + replacement.len();
            state.set_selected_range(end..end, cx);
        });
        cx.notify();
    }

    /// The misspelled word the menu was opened on is right from now on.
    pub(in crate::ui) fn learn_spell_fix(&mut self, cx: &mut Context<Self>) {
        let Some(fix) = chat!(self).composer_menu.fix.take() else { return };
        let Some(speller) = crate::spell::speller() else { return };
        if let Err(e) = speller.learn(&fix.word) {
            log::warn!("spelling: \"{}\" is taken as right for this run, but could not be saved to the dictionary file ({e}); it will be marked again after a restart", fix.word);
        }
        self.refresh_composer(cx);
        cx.notify();
    }

    pub(in crate::ui) fn toggle_spellcheck_pref(&mut self, cx: &mut Context<Self>) {
        self.prefs.spellcheck = !self.prefs.spellcheck;
        self.prefs.save();
        self.refresh_composer_stylers(cx);
        cx.notify();
    }
}
