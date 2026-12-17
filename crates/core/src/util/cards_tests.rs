use super::*;
use serde_json::json;

#[test]
fn workflows_cards_keep_visible_text_facts_and_safe_actions() {
    let card = json!({"attachments":[{"content":{"type":"AdaptiveCard","body":[
        {"type":"Container","items":[{"type":"TextBlock","text":"New reply","weight":"Bolder"},
            {"type":"TextBlock","text":"<img> & reply"},
            {"type":"TextBlock","text":"secret","isVisible":false}]},
        {"type":"FactSet","facts":[{"title":"From","value":"Clara"}]}
    ],"actions":[{"type":"Action.OpenUrl","url":"https://larkspur.example/post","title":"View reply"},
        {"type":"Action.OpenUrl","url":"javascript:alert(1)","title":"Unsafe"}]}}]});
    let encoded = STANDARD.encode(card.to_string());
    let body = format!(r#"<URIObject type="SWIFT.1"><Swift b64="{encoded}"/></URIObject>"#);
    let html = message(&body);
    assert_eq!(
        html,
        r#"<strong>New reply</strong><br>&lt;img&gt; &amp; reply<br><strong>From</strong> Clara<br><a href="https://larkspur.example/post">View reply</a>"#
    );
    assert!(crate::util::Preview::line(&body, false).text.starts_with("New reply"));
    assert_eq!(message("<Swift b64=\"bad\"/>"), "Open this card in Microsoft Teams.");
}
