//! Tie a draft to the message being delivered, including retries.

use teams_core::draft_feed::{Outcome, Source, Told};

use super::Suggested;
use crate::composer::{Context, Unsent};
use crate::{Pane, Teams};

#[derive(Clone)]
pub struct Submission {
    id: String,
    pub(in crate::composer) new_chat: Option<Box<teams_model::suggested::NewChat>>,
    source: Option<Source>,
}

impl Submission {
    /// Local visibility only. The feed is told only after Teams accepts the message.
    pub(in crate::composer) fn start(&self, inbox: &mut Suggested) {
        if self.source == inbox.source {
            inbox.applying.insert(self.id.clone());
        }
    }

    pub(in crate::composer) fn finish(&self, inbox: &mut Suggested) {
        if self.source == inbox.source {
            inbox.applying.remove(&self.id);
        }
    }
}

impl Suggested {
    pub(in crate::composer) fn submission(&self, conversation: &str, unsent: &Unsent) -> Option<Submission> {
        let id = match self.in_box.get(conversation) {
            Some(id) => id.clone(),
            None => self.recovered_id(conversation, unsent)?,
        };
        let current = self.find(&id);
        if current.is_some_and(|draft| draft.new_chat.is_some() && !draft.is_for(conversation)) {
            return None;
        }
        let chat = current.and_then(|draft| draft.new_chat.as_ref());
        Some(Submission { id, source: self.source.clone(), new_chat: chat.cloned().map(Box::new) })
    }

    // Clearing the box detaches an inserted draft. After a feed revision
    // the new wording won't match the old words used to detect undo.
    // Only recover an exact, unique match with a record of insertion.
    fn recovered_id(&self, conversation: &str, unsent: &Unsent) -> Option<String> {
        let words = unsent.text.trim();
        if self.placed.is_empty() || words.is_empty() || !unsent.staged.is_empty() {
            return None;
        }
        let reply = match &unsent.context {
            Context::New => None,
            Context::Reply(reply) => Some(reply.id.as_str()),
            Context::Edit(_) => return None,
        };
        let mut matches = self.waiting(conversation).filter(|draft| {
            draft.reply_to.as_deref() == reply && draft.attachments.is_empty() && draft.text.trim() == words
        });
        let draft = matches.next()?;
        (matches.next().is_none() && self.placed.contains_key(&draft.id)).then(|| draft.id.clone())
    }
}

impl Teams {
    pub(in crate::composer) fn suggested_sent(&mut self, pane: Pane, conversation: &str, draft: Submission, sent_to: &str, message: Option<String>) {
        let Submission { id, source, new_chat } = draft;
        let new_chat = new_chat.is_some();
        let mut model = self.m.write();
        let still_open = model.open_id(pane) == Some(conversation);
        let key = source.as_ref().filter(|_| self.svc.live())
            .and_then(|source| source.sent_key(&model.me.id, sent_to, message.as_deref()?));
        let inbox = &mut model.compose.suggested;
        if inbox.source != source || inbox.settled.contains(&id) {
            return;
        }
        if let Some(key) = key {
            inbox.sent.remember(key, id.clone(), new_chat);
            inbox.sent.save(&mut self.svc.cache);
        }
        // A different draft may already own the box when a retry lands.
        if inbox.in_box.get(conversation) == Some(&id) {
            inbox.in_box.remove(conversation);
            inbox.changes.remove(conversation);
        }
        if inbox.displaced.get(conversation) == Some(&id) {
            inbox.displaced.remove(conversation);
            inbox.changes.remove(conversation);
        }
        if inbox.staged_files.get(conversation).is_some_and(|(held, _)| held == &id) {
            inbox.staged_files.remove(conversation);
        }
        drop(model);
        self.close_suggestion(pane, id, Outcome::Done, Told { sent_message: message, conversation: new_chat.then(|| sent_to.to_owned()), feedback: None }, still_open);
    }
}
