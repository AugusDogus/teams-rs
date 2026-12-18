use super::*;

#[test]
fn raw_links_only_handle_the_form_rune_does_not_dispatch() {
    let link = "msteams:/l/chat/19:demo@thread.v2/0";
    assert_eq!(single_slash_link(link.into()).as_deref(), Some(link));
    let app = "msteams:/l/app/00000000-0000-4000-8000-000000000123?tenantId=10000000-0000-4000-8000-000000000456";
    assert_eq!(single_slash_link(app.into()).as_deref(), Some(app));
    for other in ["msteams://teams.microsoft.com/l/chat/19:demo@thread.v2/0",
        "https://teams.microsoft.com/meet/123456", "msteams:/invalid", "https://example.org"] {
        assert!(single_slash_link(other.into()).is_none());
    }
}

#[test]
fn reopening_during_a_meeting_cancels_quit_after_the_call() {
    let mut state = crate::testing::notes();
    state.m.write().windows.main_closed = true;
    state.reopen_main();
    assert!(!state.m.read().windows.main_closed);
}

#[test]
fn a_channels_level_is_its_own_else_its_teams() {
    let mut prefs = Prefs::default();
    assert_eq!(channel_level(&prefs, "19:fx-chan@thread.tacv2", Some("fx-team")), None);
    prefs.notify_levels.insert(Prefs::team_key("fx-team"), NotifyLevel::Mentions);
    assert_eq!(channel_level(&prefs, "19:fx-chan@thread.tacv2", Some("fx-team")), Some(Level::Mentions));
    prefs.notify_levels.insert("19:fx-chan@thread.tacv2".into(), NotifyLevel::All);
    assert_eq!(channel_level(&prefs, "19:fx-chan@thread.tacv2", Some("fx-team")), Some(Level::All));
    assert_eq!(channel_level(&prefs, "19:other@thread.tacv2", None), None);
}
