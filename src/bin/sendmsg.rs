//! Dev utility: send a message to a conversation using the saved session.
//! Usage: sendmsg <conversation_id> <text>

use std::sync::Arc;

use anyhow::{Context, Result};
use teams_client::api::TeamsClient;
use teams_client::auth::{Session, TokenManager};

#[tokio::main]
async fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let conv = args.next().context("need <conversation_id>")?;
    let text = args.next().context("need <text>")?;
    let session = Session::load()?.context("no saved session")?;
    let client = TeamsClient::new(Arc::new(TokenManager::new(session)));
    client
        .send_message(&conv, &format!("<p>{text}</p>"))
        .await?;
    println!("sent");
    Ok(())
}
