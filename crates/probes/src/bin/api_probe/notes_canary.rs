use std::sync::Arc;
use std::time::Duration;

use anyhow::{ensure, Context, Result};
use teams_core::api::gate::{Canary, Mode, NOTES_CONV};
use teams_core::api::{models::Message, TeamsClient};
use teams_core::auth::{Session, TokenManager};
use teams_core::util::{compose_html_mentions, edit_properties, html_to_text, kept_properties};

/// Exercise only the authenticated APIs for the exact marker Rune sent to Notes.
pub async fn run(marker: &str) -> Result<()> {
    let timestamp = marker.strip_prefix("Rune live check ").context("expected the Rune live check marker")?;
    let since = chrono::NaiveDateTime::parse_from_str(timestamp, "%Y-%m-%d %H:%M:%S UTC")?.and_utc().timestamp_millis();
    let canary = Canary::parse(NOTES_CONV, since).context("invalid Notes canary policy")?;
    let _lock = teams_core::store::live_lock(Duration::ZERO)?;
    let session = Session::load()?.context("sign in to Rune first")?;
    let me = format!("8:orgid:{}", session.user_id);
    let client = TeamsClient::with_mode(Arc::new(TokenManager::ephemeral(session)), Mode::Canary(canary));
    let mut matches = client.get_messages(NOTES_CONV, 50).await?.into_iter().filter(|m| {
        m.from.as_deref().is_some_and(|from| from.ends_with(&me)) && words(m) == marker
            && m.id.parse::<i64>().is_ok_and(|id| id >= since)
    });
    let message = matches.next().context("could not find the exact Notes test message")?;
    ensure!(matches.next().is_none(), "the Notes test marker is ambiguous");
    let id = &message.id;

    let verified: Result<()> = async {
        let edited = format!("{marker} (edited)");
        let (html, mentions) = compose_html_mentions(&edited, &[]);
        let properties = edit_properties(&kept_properties(message.properties.as_ref()), None, &html, mentions);
        client.edit_message(NOTES_CONV, id, &html, properties, &[]).await?;
        verify(&client, id, |msg| msg.is_some_and(|msg| words(msg) == edited)).await.context("verifying the Notes edit")?;
        println!("Notes edit verified");

        let liked = |msg: &Message| msg.reactions(&me).iter().any(|(key, _, mine)| key == "like" && *mine);
        client.set_reaction(NOTES_CONV, id, "like", true).await?;
        verify(&client, id, |msg| msg.is_some_and(liked)).await.context("verifying the Notes reaction")?;
        client.delete_reaction(NOTES_CONV, id, "like").await?;
        verify(&client, id, |msg| msg.is_some_and(|msg| !liked(msg))).await.context("verifying removal of the Notes reaction")?;
        println!("Notes reaction and removal verified");
        Ok(())
    }.await;

    client.delete_message(NOTES_CONV, id).await.context("deleting the Notes test message")?;
    verify(&client, id, |msg| msg.is_none_or(|msg| !words(msg).starts_with(marker))).await.context("verifying removal of the Notes test message")?;
    println!("Notes test message deleted and verified");
    verified
}

fn words(message: &Message) -> String {
    html_to_text(message.content.as_deref().unwrap_or_default())
}

async fn verify(client: &TeamsClient, id: &str, matches: impl Fn(Option<&Message>) -> bool) -> Result<()> {
    for _ in 0..8 {
        let messages = client.get_messages(NOTES_CONV, 50).await?;
        if matches(messages.iter().find(|msg| msg.id == id)) {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    anyhow::bail!("the service did not return the expected Notes state")
}
