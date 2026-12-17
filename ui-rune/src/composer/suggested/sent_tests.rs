use super::sent::SentDrafts;
use crate::services::Cache;
use teams_core::draft_feed::Source;

#[test]
fn only_the_last_thirty_distinct_deliveries_survive_a_restart() {
    let mut sent = SentDrafts::default();
    for n in 0..31 {
        sent.remember([n; 32], format!("draft-{n}"), false);
    }
    sent.remember([30; 32], "latest".into(), true);
    let mut cache = Cache::Fixtures(Default::default());
    sent.save(&mut cache);
    let restored = SentDrafts::load(&cache);
    assert_eq!(restored.find([0; 32]), None);
    assert_eq!(restored.find([1; 32]), Some(("draft-1", false)));
    assert_eq!(restored.find([30; 32]), Some(("latest", true)));
}

#[test]
fn message_ids_only_match_in_the_original_account_chat_and_feed() {
    let mut feed = Source { url: "https://larkspur.example/drafts".into(), token: "first".into() };
    let key = feed.sent_key("theo", "design", "123").unwrap();
    assert_ne!(feed.sent_key("clara", "design", "123"), Some(key));
    assert_ne!(feed.sent_key("theo", "review", "123"), Some(key));
    assert_ne!(feed.sent_key("theo", "design", "124"), Some(key));
    assert_eq!(feed.sent_key("", "design", "123"), None);
    assert_eq!(feed.sent_key("theo", "", "123"), None);
    for message in ["", "pending-1", "123456789012345678901"] {
        assert_eq!(feed.sent_key("theo", "design", message), None);
    }
    feed.token = "second".into();
    assert_ne!(feed.sent_key("theo", "design", "123"), Some(key));
    feed.token = "first".into();
    feed.url.push_str("/other");
    assert_ne!(feed.sent_key("theo", "design", "123"), Some(key));
}
