//! Dev utility: exercise the reaction endpoint against your own notes chat.
//! Usage: reaction-probe [show|on|off] — reacts to the newest notes message.

use std::sync::Arc;

use anyhow::{Context, Result};
use teams_core::api::TeamsClient;
use teams_core::auth::{Session, TokenManager};

#[tokio::main]
async fn main() -> Result<()> {
    let action = std::env::args().nth(1).unwrap_or_else(|| "show".into());
    let key = std::env::args().nth(2).unwrap_or_else(|| "like".into());
    let conv = std::env::args().nth(3).unwrap_or_else(|| "48:notes".into());
    let session = Session::load()?.context("no saved session")?;
    let client = TeamsClient::new(Arc::new(TokenManager::new(session)));
    let page = client.get_messages_page(&conv, 10).await?;
    let msg = page
        .messages
        .iter()
        .rev()
        .find(|m| m.id.parse::<i64>().is_ok() && m.messagetype.as_deref().unwrap_or("").starts_with("RichText") || m.messagetype.as_deref() == Some("Text"))
        .context("no message in the notes chat")?;
    println!("conv {conv} msg {}", msg.id);
    for m in page.messages.iter().rev().take(2) {
        println!("=== {} full properties: {}", m.id, m.properties.as_ref().map(|p| p.to_string()).unwrap_or_default());
    }
    for m in page.messages.iter().rev().take(5) {
        println!(
            "--- {} {:?}\n    emotions: {}\n    parsed: {:?}",
            m.id,
            m.content.as_deref().map(|c| c.chars().take(60).collect::<String>()),
            m.properties.as_ref().and_then(|p| p.get("emotions")).map(|e| e.to_string()).unwrap_or_default(),
            m.reactions("PROBE_MRI"),
        );
    }
    println!("before: {:?}", msg.properties.as_ref().and_then(|p| p.get("emotions")));
    match action.as_str() {
        "on" => client.set_reaction(&conv, &msg.id, &key, true).await?,
        "del" => client.delete_reaction(&conv, &msg.id, &key).await?,
        "del2" => {
            let target = page.messages.iter().rev().nth(1).context("no second message")?;
            client.delete_reaction(&conv, &target.id, &key).await?
        }
        "off" => client.set_reaction(&conv, &msg.id, &key, false).await?,
        "edit" => {
            let html = std::env::args().nth(4).unwrap_or_else(|| "<p>edited by reaction-probe</p>".into());
            let properties = teams_core::util::edit_properties(&teams_core::util::kept_properties(msg.properties.as_ref()), None, &html, None);
            client.edit_message(&conv, &msg.id, &html, properties, &[]).await?
        }
        _ => return Ok(()),
    }
    let page = client.get_messages_page(&conv, 10).await?;
    let after = page.messages.iter().find(|m| m.id == msg.id).context("message vanished")?;
    println!("after:  {:?}", after.properties.as_ref().and_then(|p| p.get("emotions")));
    println!("content: {:?}", after.content);
    println!("props: {:?}", after.properties.as_ref().map(|p| p.as_object().map(|o| o.keys().cloned().collect::<Vec<_>>())));
    Ok(())
}
