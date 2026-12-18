use super::*;

#[test]
fn reports_use_identity_and_supersede_partial_sources() {
    let mut s = crate::scenes::fixtures();
    s.m.write().me = crate::testing::fixture_me();
    s.m.write().sidebar.names.insert("fx-clara".into(), "Clara Whitmore".into());
    let record = |id: &str, name: &str| Attendee { id: Some(id.into()), display_name: Some(name.into()) };
    let report = attendees(&s.m.read(), vec![
        record("fx-me", "Theo Hartley"), record("fx-clara", ""), record("fx-clara", "Clara Whitmore"),
        record("fx-guest", "Clara Whitmore"), record("fx-unknown", ""),
    ]);
    assert_eq!(report.len(), 2);
    assert_eq!(report[0].name, "Clara Whitmore");
    assert_eq!(report[1].id.as_deref(), Some("fx-guest"));
    let mut cache = People::default();
    let sample = || named(&s.m.read(), vec!["Sloane Avery".into()]);
    cache.remember("one", Evidence::Observed, sample());
    cache.remember("one", Evidence::Speakers, sample());
    assert_eq!(cache.groups["one"].source.label(), "Seen in call");
    cache.remember("one", Evidence::Report, report);
    cache.remember("one", Evidence::Observed, sample());
    assert_eq!(cache.groups["one"].source.label(), "Attendees");
    assert!(cache.get("another", "one").is_none());
}

#[test]
fn ambiguous_speaker_names_never_borrow_a_picture() {
    let mut s = crate::scenes::fixtures();
    for id in ["fx-one", "fx-two"] {
        s.m.write().sidebar.names.insert(id.into(), "Clara Whitmore".into());
    }
    let people = named(&s.m.read(), vec!["Clara Whitmore".into()]);
    assert!(people[0].id.is_none());
}
