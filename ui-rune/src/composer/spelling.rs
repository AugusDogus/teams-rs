use std::ops::Range;

use rune::{Color, Span};
use teams_core::spell;
use teams_core::util::{MarkupStyle, image_tokens, markup_spans, mention_spans};

use super::Composer;
use crate::state::{Pane, Teams};

fn ranges(composer: &Composer) -> Vec<Range<usize>> {
    let Some(speller) = spell::speller() else { return Vec::new() };
    let text = &composer.edit.text;
    let skip: Vec<_> = markup_spans(text)
        .into_iter()
        .filter(|(_, mark)| mark.has(MarkupStyle::LINK) || mark.has(MarkupStyle::CODE))
        .map(|(range, _)| range)
        .chain(mention_spans(text, &composer.mentions).into_iter().map(|(range, _)| range))
        .chain(image_tokens(text).into_iter().map(|(range, _)| range))
        .collect();
    speller.misspelled(text, &skip)
}

pub fn marks(composer: &Composer, ink: Color) -> Vec<Span> {
    let caret = composer.edit.focus;
    ranges(composer)
        .into_iter()
        .filter(|range| !composer.edit.focused || caret < range.start || caret > range.end)
        .map(|range| Span::new(range.start, range.end).underline(ink))
        .collect()
}

#[derive(Clone)]
pub struct Word {
    pub text: String,
    pub range: Range<usize>,
    pub choices: Vec<String>,
}

pub fn word_at(composer: &Composer, at: usize) -> Option<Word> {
    let range = ranges(composer).into_iter().find(|range| range.start <= at && at <= range.end)?;
    let text = composer.edit.text.get(range.clone())?.to_owned();
    let choices = spell::speller()?.suggest(&text);
    Some(Word { text, range, choices })
}

impl Teams {
    pub fn replace_misspelling(&mut self, pane: Pane, word: &Word, replacement: &str) {
        self.close_field_menu();
        let composer = self.composer_mut(pane);
        if composer.edit.text.get(word.range.clone()) != Some(word.text.as_str()) {
            return;
        }
        composer.edit.set_selection(word.range.start, word.range.end);
        composer.edit.insert(replacement);
        self.focus_composer(pane);
        self.composer_changed(pane);
    }

    pub fn learn_spelling(&mut self, pane: Pane, word: &str) {
        self.close_field_menu();
        if let Some(speller) = spell::speller() {
            if let Err(error) = speller.learn(word) {
                self.notify(format!(
                    "Could not save the spelling of {word} ({error}). It will be recognized until the app closes."
                ));
            }
        }
        self.focus_composer(pane);
    }
}
