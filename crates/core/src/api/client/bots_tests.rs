use super::*;

#[test]
fn installed_apps_match_bot_ids_and_respect_each_bots_reply_policy() {
    let apps = serde_json::from_value(serde_json::json!([
        {"id":"fx-calendar","name":"Calendar"},
        {"id":"fx-app","name":"Larkspur Studio","largeImageUrl":"https://us-prod.asyncgw.teams.microsoft.com/v1/objects/fx-icon/views/imgo",
         "bots":[{"id":"fx-news","isNotificationOnly":true},{"id":"fx-help"},{"id":"fx-shared"}]},
        {"id":"fx-other","name":"Larkspur Notes","bots":[{"id":"fx-shared","isNotificationOnly":true}]}
    ])).unwrap();
    let bots = profiles(apps);
    assert_eq!(bots.len(), 2);
    assert_eq!(bots["28:fx-news"].name, "Larkspur Studio");
    assert_eq!(bots["28:fx-news"].icon, Some(BotIcon::Object("fx-icon".into())));
    assert!(bots["28:fx-news"].notification_only);
    assert!(!bots["28:fx-help"].notification_only);
    assert!(BotIcon::parse("https://larkspur.example/icon.png").is_none());
    assert!(BotIcon::parse("https://larkspur.example/v1/objects/fx-icon/views/imgo").is_none());
    assert!(BotIcon::parse("https://us-api.asm.skype.com/v1/objects/%2fsecret/views/imgo").is_none());
    let url = "https://statics.teams.cdn.office.net/evergreen-assets/apps/fx-icon.png";
    assert_eq!(BotIcon::parse(url), Some(BotIcon::Cdn(url.into())));
}
