//! Studio keeps the original draft and reads the latest message by ID.
//! Only a confirmed send can link those two. No text matching after send.
use std::collections::VecDeque;

use teams_core::draft_feed::{Outcome, Told};

use super::FeedbackFor;
use crate::services::Cache;
use crate::{Pane, Teams};

const FILE: &str = "suggested-sent.json";
const LIMIT: usize = 30;

#[derive(Default)]
pub(super) struct SentDrafts(VecDeque<([u8; 32], String)>);

impl SentDrafts {
    pub(super) fn load(cache: &Cache) -> Self {
        let mut sent = Self(cache.load(FILE).unwrap_or_default());
        sent.0.truncate(LIMIT);
        sent
    }

    pub(super) fn save(&self, cache: &mut Cache) {
        if let Err(error) = cache.save(FILE, &self.0) {
            log::warn!("could not save {FILE}: {error}");
        }
    }

    pub(super) fn remember(&mut self, key: [u8; 32], draft: String) {
        self.0.retain(|(k, _)| *k != key);
        self.0.push_front((key, draft));
        self.0.truncate(LIMIT);
    }

    pub(super) fn find(&self, key: [u8; 32]) -> Option<&str> {
        self.0.iter().find(|(k, _)| *k == key).map(|(_, draft)| draft.as_str())
    }
}

impl Teams {
    pub(in crate::composer) fn sent_draft_edited(&mut self, pane: Pane, conversation: &str, message: &str) {
        if !self.svc.live() {
            return;
        }
        let model = self.m.read();
        let inbox = &model.compose.suggested;
        let Some(id) = inbox.source.as_ref()
            .and_then(|source| source.sent_key(&model.me.id, conversation, message))
            .and_then(|key| inbox.sent.find(key))
            .map(str::to_owned) else { return };
        let still_open = model.open_id(pane) == Some(conversation);
        drop(model);

        // A repeat "done" with the exact message ID asks the feed to
        // compare again. It does not close the item a second time.
        let told = Told { sent_message: Some(message.to_owned()), feedback: None };
        self.report_suggestion(id.clone(), Outcome::Done, told.clone(), false, pane);
        if still_open {
            self.offer_draft_feedback(pane, id, FeedbackFor::Edited, told);
        }
    }
}
