//! Reading a feed: its newest page whole, then only what changed since, as
//! an open chat's page is read.

use teams_core::api::TeamsClient;
use teams_core::api::client::transient_chat_read;
use teams_core::api::models::{Message, MessagesPage};

/// How many of a feed's rows are asked for, as the official client asks.
pub const FEED_PAGE: u32 = 200;
/// How often a feed is read whole, in seconds on the poll clock.
const WHOLE_EVERY: f64 = 30.0 * 60.0;

/// Where a feed's next read starts.
#[derive(Default)]
pub struct Cursor {
    /// The last page's `syncState`.
    sync: Option<String>,
    /// When the feed is next read whole, on the poll clock; `None` for the
    /// next read.
    whole_due: Option<f64>,
}

impl Cursor {
    /// The cursor to read from, or none to read the feed whole.
    pub fn next(&self, now: f64) -> Option<String> {
        self.whole_due.filter(|due| now < *due).and(self.sync.clone())
    }

    /// `page` landed and is about to be applied.
    pub fn landed(&mut self, page: &FeedPage, now: f64) {
        match page {
            FeedPage::Whole(page) => {
                self.sync = page.sync_state.clone();
                self.whole_due = Some(now + WHOLE_EVERY);
            }
            FeedPage::Changed(changes) => {
                if changes.sync_state.is_some() {
                    self.sync = changes.sync_state.clone();
                }
                if page.full_of_changes() {
                    self.read_whole();
                }
            }
        }
    }

    /// The rows may not be the service's (a read mark it didn't take): the
    /// next read is whole, whatever is on its way.
    pub fn read_whole(&mut self) {
        self.whole_due = None;
    }
}

/// A feed as the service gave it.
pub enum FeedPage {
    /// Its newest page.
    Whole(MessagesPage),
    /// What changed since its cursor.
    Changed(MessagesPage),
}

impl FeedPage {
    /// What changed on feed `conv` since `cursor`; all of it without one, or
    /// with one the service won't take.
    pub async fn read(client: &TeamsClient, conv: &str, cursor: Option<String>) -> anyhow::Result<FeedPage> {
        if let Some(cursor) = cursor {
            match client.get_messages_delta(&cursor).await {
                Err(e) if !transient_chat_read(&e) => log::info!("{conv}: its cursor was refused, reading it whole: {e:#}"),
                page => return page.map(FeedPage::Changed),
            }
        }
        client.get_messages_page(conv, FEED_PAGE).await.map(FeedPage::Whole)
    }

    /// `messages` as a whole feed, for fixtures.
    pub fn whole(messages: Vec<Message>) -> FeedPage {
        FeedPage::Whole(MessagesPage { messages, sync_state: None, backward_link: None })
    }

    /// Whether it is as many changes as a page holds, which may not be all
    /// of them.
    pub fn full_of_changes(&self) -> bool {
        matches!(self, FeedPage::Changed(page) if page.messages.len() >= FEED_PAGE as usize)
    }

    /// Whether nothing changed since the cursor.
    pub fn unchanged(&self) -> bool {
        matches!(self, FeedPage::Changed(page) if page.messages.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(sync: &str, messages: usize) -> MessagesPage {
        MessagesPage { messages: vec![Message::default(); messages], sync_state: Some(sync.to_owned()), backward_link: None }
    }

    #[test]
    fn a_feed_is_read_whole_first_and_again_once_due() {
        let mut cursor = Cursor::default();
        assert_eq!(cursor.next(0.0), None);
        cursor.landed(&FeedPage::Whole(page("1", 200)), 0.0);
        assert_eq!(cursor.next(1.0).as_deref(), Some("1"));
        cursor.landed(&FeedPage::Changed(page("2", 3)), 1.0);
        assert_eq!(cursor.next(2.0).as_deref(), Some("2"));
        assert_eq!(cursor.next(WHOLE_EVERY), None, "due");
        // A change that was on its way then doesn't put the whole read off.
        cursor.landed(&FeedPage::Changed(page("3", 0)), WHOLE_EVERY);
        assert_eq!(cursor.next(WHOLE_EVERY), None);
        cursor.landed(&FeedPage::Whole(page("4", 200)), WHOLE_EVERY);
        assert_eq!(cursor.next(WHOLE_EVERY + 1.0).as_deref(), Some("4"));
    }

    #[test]
    fn rows_that_may_be_wrong_or_short_are_read_whole_next() {
        let mut cursor = Cursor::default();
        cursor.landed(&FeedPage::Whole(page("1", 200)), 0.0);
        cursor.read_whole();
        cursor.landed(&FeedPage::Changed(page("2", 1)), 1.0);
        assert_eq!(cursor.next(1.0), None, "a read mark the service didn't take");
        cursor.landed(&FeedPage::Whole(page("3", 200)), 2.0);
        cursor.landed(&FeedPage::Changed(page("4", 200)), 3.0);
        assert_eq!(cursor.next(3.0), None, "as many changes as a page holds");
    }
}
