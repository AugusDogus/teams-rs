use super::*;

#[test]
fn a_second_jump_splits_the_gap_and_only_contiguous_history_can_be_cached() {
    let mut gaps = Gaps { missing: vec![Gap { after: 1, before: 6, loading: false }] };
    let rows = build_message_list("fx-me", (1..=7).map(|id| teams_core::api::models::Message {
        id: id.to_string(),
        kind: Some("Message".into()),
        messagetype: Some("Text".into()),
        content: Some("Notes".into()),
        ..Default::default()
    }).collect());
    gaps.cover_range(3, 4);
    assert!(gaps.after("1").is_some());
    assert!(gaps.after("4").is_some());
    assert!(gaps.recent(&rows) == &rows[5..]);
    gaps.cover_range(4, 6);
    assert!(gaps.after("4").is_none());
    assert!(gaps.recent(&rows) == &rows[2..]);
    gaps.cover_range(1, 3);
    assert!(gaps.is_empty());
    assert!(gaps.recent(&rows) == rows);
}
