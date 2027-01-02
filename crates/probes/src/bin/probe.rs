//! Live sanity check for the auth + API layer. Reads a refresh token and tenant
//! from files given as args (kept out of the repo) and exercises the read paths.
//!
//! Usage: probe <refresh_token_file> <tenant_file> <user_id>

use std::sync::Arc;

use anyhow::{Context, Result};
use teams_core::api::TeamsClient;
use teams_core::auth::{Session, TokenManager};

#[tokio::main]
async fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let rt_file = args.next().context("need <refresh_token_file>")?;
    let tenant_file = args.next().context("need <tenant_file>")?;
    let user_id = args.next().unwrap_or_default();

    let refresh_token = std::fs::read_to_string(&rt_file)?.trim().to_string();
    let tenant_id = std::fs::read_to_string(&tenant_file)?.trim().to_string();

    let session = Session {
        refresh_token,
        tenant_id,
        user_id,
        display_name: Some("probe".into()),
        email: None,
        org_name: None,
    };
    let tokens = Arc::new(TokenManager::new(session));
    let client = TeamsClient::new(tokens);

    let updates = client.list_updates(None).await?;
    println!(
        "chats={} teams={} channels={}",
        updates.chats.len(),
        updates.teams.len(),
        updates.channels.len()
    );

    let mut with_msgs = updates
        .chats
        .iter()
        .filter(|c| !c.hidden && c.last_message.is_some());
    if let Some(chat) = with_msgs.next() {
        let title = chat.title.clone().unwrap_or_else(|| "(1:1)".into());
        println!("\nfetching messages for: {} [{}]", title, chat.id);
        let msgs = client.get_messages(&chat.id, 20).await?;
        println!("got {} messages (oldest first):", msgs.len());
        for m in msgs.iter().rev().take(5).rev() {
            let who = m.imdisplayname.clone().unwrap_or_default();
            let body = strip_html(m.content.as_deref().unwrap_or(""));
            let body: String = body.chars().take(70).collect();
            println!("  [{}] {}: {}", m.kind.clone().unwrap_or_default(), who, body);
        }
    }

    Ok(())
}

fn strip_html(s: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for c in s.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.trim().replace(['\n', '\r'], " ")
}
