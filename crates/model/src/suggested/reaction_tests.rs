use super::Feed;
use serde_json::json;

#[test]
fn an_invalid_reaction_does_not_hide_valid_feed_items() {
    let item = json!({"id":"review", "conversation":"design", "message_id":"42", "reaction":"heart"});
    let mut bad = item.clone();
    bad["reaction"] = json!("custom;private");
    let body = json!({
        "version": 1, "drafts":[{"id":"draft","conversation":"design","text":"Thanks"}],
        "reactions":[item, bad, {"id":"missing-target","reaction":"like"}, null, item,
            {"id":"draft","conversation":"design","message_id":"43","reaction":"sad"}]
    });
    let feed = Feed::parse(&body.to_string()).unwrap();
    assert_eq!(feed.left_out, 5);
    assert_eq!(feed.reactions.len(), 1);
    assert_eq!(feed.drafts.len(), 1);
}

#[test]
fn all_six_keys_round_trip_and_threaded_suggestions_only_match_their_reply() {
    let keys = ["like", "heart", "laugh", "surprised", "sad", "angry"];
    let reactions = keys.map(|key| {
        json!({
            "id":key, "conversation":"design", "thread_id":"40", "message_id":"42",
            "reaction":key, "reason":"Thanks", "title":"Review", "updated":"2026-12-14T21:00:00.000Z"
        })
    });
    let feed = Feed::parse(&json!({"version":1, "reactions":reactions}).to_string()).unwrap();
    assert_eq!(feed.reactions.iter().map(|r| r.reaction.key()).collect::<Vec<_>>(), keys);
    let item = &feed.reactions[0];
    assert!(item.matches("design;messageid=40", "42"));
    assert!(!item.matches("design;messageid=40", "40"));
    assert!(!item.matches("design;messageid=41", "42"));
    assert!(!item.matches("other;messageid=40", "42"));
    assert!(!item.matches("design", "42"));
    assert!(Feed::parse(r#"{"version":1}"#).unwrap().reactions.is_empty());
}
