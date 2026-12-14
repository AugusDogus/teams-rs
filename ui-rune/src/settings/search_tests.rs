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
    assert_eq!(shown("").len(), 5);
    assert_eq!(shown("shortcuts"), [SettingsPage::Keybindings]);
    assert_eq!(shown("theme"), [SettingsPage::Appearance]);
    assert_eq!(shown("meetings"), [SettingsPage::General, SettingsPage::Calls]);
    assert_eq!(shown("mcp"), [SettingsPage::Agents]);
    assert!(shown("nothing like it").is_empty());
}
