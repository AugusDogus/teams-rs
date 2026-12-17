use super::{SettingsPage, visible_pages};

#[test]
fn search_indexes_feed_labels_but_never_the_address_or_token() {
    let mut s = crate::testing::fixtures();
    s.ui.settings.draft_feed_url = rune::TextEdit::new("https://larkspur.example/drafts");
    s.ui.settings.draft_feed_token = rune::TextEdit::new("sample-secret");
    let hits = |query| super::search::hits(&s, query);
    assert!(hits("larkspur.example").is_empty());
    assert!(hits("sample-secret").is_empty());
    assert!(hits("feed token").iter().any(|hit| hit.key == "draft-feed-token"));
}

#[test]
fn the_search_leaves_the_pages_its_words_name() {
    let shown = |q: &str| visible_pages(q).map(|(p, _)| p).collect::<Vec<_>>();
    assert_eq!(shown("").len(), 7);
    assert_eq!(shown("upload"), [SettingsPage::Apps]);
    assert_eq!(shown("updates"), [SettingsPage::About]);
    assert_eq!(shown("shortcuts"), [SettingsPage::Keybindings]);
    assert_eq!(shown("theme"), [SettingsPage::Appearance]);
    assert_eq!(shown("meetings"), [SettingsPage::General, SettingsPage::Calls]);
    assert_eq!(shown("mcp"), [SettingsPage::Agents]);
    assert!(shown("nothing like it").is_empty());
}

#[test]
fn repeated_save_failures_show_one_warning_until_a_successful_save() {
    use crate::testing::{fixtures, runtime, settle};
    let mut rt = runtime(fixtures());
    rt.update(|s, tx| {
        s.open_settings();
        for _ in 0..2 {
            let error = crate::prefs::WriteError::Io(std::io::Error::other("disk full"));
            s.prefs_saved(Err(error), Some(tx));
        }
    });
    settle(&mut rt);
    assert_eq!(rt.state.ui.settings.toasts.len(), 1);
    assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some("Setting wasn't saved")));
    rt.update(|s, tx| s.prefs_saved(Ok(()), Some(tx)));
    settle(&mut rt);
    assert!(rt.state.ui.settings.toasts.is_empty());
}
