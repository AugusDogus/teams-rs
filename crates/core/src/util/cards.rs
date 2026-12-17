//! Teams wraps Workflows notifications in a SWIFT.1 URIObject. Render the
//! readable subset through the ordinary message renderer. Never execute
//! card commands or fetch remote images from a bot payload.
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::Value;

use super::escape;

pub fn message(content: &str) -> String {
    decode(content).unwrap_or_else(|| "Open this card in Microsoft Teams.".into())
}

fn decode(content: &str) -> Option<String> {
    let encoded = content.split_once("<Swift b64=\"")?.1.split_once('"')?.0;
    if encoded.len() > 1_048_576 {
        return None;
    }
    let root: Value = serde_json::from_slice(&STANDARD.decode(encoded).ok()?).ok()?;
    let mut lines = Vec::new();
    for attachment in root["attachments"].as_array()? {
        let card = &attachment["content"];
        if card["type"] == "AdaptiveCard" {
            render(card, &mut lines);
        }
    }
    (!lines.is_empty()).then(|| lines.join("<br>"))
}

fn words(value: &Value) -> Option<String> {
    Some(escape(value.as_str()?.trim())).filter(|s| !s.is_empty())
}

fn render(node: &Value, lines: &mut Vec<String>) {
    if node["isVisible"] == false {
        return;
    }
    match node["type"].as_str() {
        Some("TextBlock" | "TextRun") => {
            if let Some(text) = words(&node["text"]) {
                let bold = node["weight"]
                    .as_str()
                    .is_some_and(|w| w.eq_ignore_ascii_case("bolder"));
                lines.push(if bold { format!("<strong>{text}</strong>") } else { text });
            }
        }
        Some("FactSet") => {
            for fact in node["facts"].as_array().into_iter().flatten() {
                if let (Some(title), Some(value)) = (words(&fact["title"]), words(&fact["value"])) {
                    lines.push(format!("<strong>{title}</strong> {value}"));
                }
            }
        }
        Some("Action.OpenUrl") => {
            let url = node["url"].as_str().and_then(|u| url::Url::parse(u).ok());
            if let (Some(title), Some(url)) = (
                words(&node["title"]),
                url.filter(|url| {
                    url.scheme() == "https" && url.has_host() && url.username().is_empty() && url.password().is_none()
                }),
            ) {
                let href = escape(url.as_str()).replace('"', "%22");
                lines.push(format!("<a href=\"{href}\">{title}</a>"));
            }
        }
        _ => {}
    }
    for key in ["body", "items", "columns", "inlines", "actions"] {
        for child in node[key].as_array().into_iter().flatten() {
            render(child, lines);
        }
    }
}

#[cfg(test)]
#[path = "cards_tests.rs"]
mod tests;
