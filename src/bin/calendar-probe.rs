//! Dev utility: dump the raw calendar view JSON for the coming days, to see
//! which fields the service actually sends (attendees, responses, body…).
//! Usage: calendar-probe [days=3]

use std::sync::Arc;

use anyhow::{Context, Result};
use teams_client::api::TeamsClient;
use teams_client::auth::{Session, TokenManager};

#[tokio::main]
async fn main() -> Result<()> {
    let days: i64 = std::env::args().nth(1).and_then(|d| d.parse().ok()).unwrap_or(3);
    let session = Session::load()?.context("no saved session")?;
    let client = TeamsClient::new(Arc::new(TokenManager::new(session)));
    let now = chrono::Utc::now();
    let start = now.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let end = (now + chrono::Duration::days(days)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let text = client.list_calendar_raw(&start, &end).await?;
    let v: serde_json::Value = serde_json::from_str(&text)?;
    let events = v.get("value").and_then(|e| e.as_array()).cloned().unwrap_or_default();
    println!("{} events", events.len());
    // The first event with attendees, pretty-printed.
    let pick = events.iter().find(|e| e.get("attendees").is_some()).or(events.first());
    let Some(e) = pick else { return Ok(()) };
    if std::env::args().nth(2).as_deref() != Some("detail") {
        println!("{}", serde_json::to_string_pretty(e)?);
        return Ok(());
    }
    // Try the per-event detail endpoints the official client might use.
    let id = e.get("objectId").and_then(|v| v.as_str()).context("no objectId")?;
    let enc = urlencoding_lite(id);
    for path in [
        format!("me/calendars/default/events/{enc}"),
        format!("me/calendars/default/events/{enc}?shouldDecryptData=true"),
        format!("me/events/{enc}"),
        format!("me/events/{enc}?shouldDecryptData=true"),
        format!("me/calendars/default/events/{enc}/attendees"),
        format!("me/calendarView/{enc}"),
    ] {
        let (status, text) = client.mt_get_raw(&path).await?;
        let keys = serde_json::from_str::<serde_json::Value>(&text)
            .ok()
            .and_then(|v| v.as_object().map(|o| o.keys().cloned().collect::<Vec<_>>()));
        println!("{status} {path}\n   keys: {:?}\n   head: {}", keys, text.chars().take(160).collect::<String>());
    }
    Ok(())
}

fn urlencoding_lite(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}
