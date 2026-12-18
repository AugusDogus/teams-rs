use super::*;

#[test]
fn recurring_meetings_require_one_matching_occurrence() -> Result<()> {
    let mut reports: Vec<Report> = serde_json::from_str(r#"[
        {"id":"second","meetingStartDateTime":"2026-12-18T10:00:00Z","meetingEndDateTime":"2026-12-18T11:00:00Z"},
        {"id":"first/part","meetingStartDateTime":"2026-12-11T04:00:00-06:00","meetingEndDateTime":"2026-12-11T11:00:00Z"}
    ]"#)?;
    let at = chrono::DateTime::parse_from_rfc3339("2026-12-11T10:00:00Z")?.timestamp_millis();
    assert_eq!(occurrence(&reports, at)?.as_deref(), Some("first%2Fpart"));
    assert_eq!(occurrence(&reports, at + 3_600_000)?, None);
    reports[0].meeting_start_date_time = "2026-12-11T10:00:00Z".into();
    assert_eq!(occurrence(&reports, at)?, None);
    reports[0].meeting_start_date_time.clear();
    assert!(occurrence(&reports, at).is_err());
    Ok(())
}
