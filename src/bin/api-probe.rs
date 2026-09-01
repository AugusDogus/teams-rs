//! Dev utility: read-only probes through the real client, to confirm the
//! endpoints seen in captures answer for this session and how.
//! Usage: api-probe presence | folders | props | calendars | event <graph event id>

use std::sync::Arc;

use anyhow::{Context, Result};
use teams_client::api::TeamsClient;
use teams_client::auth::{Session, TokenManager};

#[tokio::main]
async fn main() -> Result<()> {
    let what = std::env::args().nth(1).unwrap_or_else(|| "presence".into());
    let session = Session::load()?.context("no saved session")?;
    let me = format!("8:orgid:{}", session.user_id);
    let client = TeamsClient::new(Arc::new(TokenManager::new(session)));
    match what.as_str() {
        "presence" => {
            for p in client.get_presence(&[me]).await? {
                let pr = p.presence.unwrap_or_default();
                println!(
                    "{}: availability={:?} activity={:?} note={:?} location={:?}",
                    p.mri,
                    pr.availability,
                    pr.activity,
                    pr.note.map(|n| n.message),
                    pr.work_location.map(|w| w.location)
                );
            }
        }
        "folders" => {
            let f = client.get_folders().await?;
            println!("version {}", f.folder_hierarchy_version);
            for folder in &f.conversation_folders {
                println!("  {} {:?} {:?} ({} items)", folder.id, folder.name, folder.folder_type, folder.conversation_folder_items.len());
            }
        }
        "props" => {
            let v = client.get_user_properties().await?;
            let keys: Vec<_> = v.as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default();
            println!("keys: {keys:?}");
            println!("recentReactions: {}", v.get("recentReactions").and_then(|r| r.as_str()).unwrap_or("-"));
        }
        "calendars" => {
            for c in client.graph_calendars().await? {
                println!("{} default={} owner={:?}\n   {}", c.name, c.is_default_calendar, c.owner.map(|o| o.address), c.id);
            }
        }
        "event" => {
            let id = std::env::args().nth(2).context("need <graph event id>")?;
            let e = client.graph_event(&id).await?;
            println!("{} organizer={:?} response={} online={} attendees={}", e.subject, e.organizer.map(|o| o.email_address.name), e.response_status.response, e.is_online_meeting, e.attendees.len());
            for a in &e.attendees {
                println!("  {:<10} {:<20} {}", a.kind, a.status.response, a.email_address.name);
            }
            println!("body: {} chars of {}", e.body.as_ref().map(|b| b.content.len()).unwrap_or(0), e.body.as_ref().map(|b| b.content_type.as_str()).unwrap_or("-"));
        }
        // Reversible writes against a chat you name (the notes chat is the
        // safe target): pin toggles, mute toggles, mark-unread.
        "pin" => {
            let conv = std::env::args().nth(2).unwrap_or_else(|| "48:notes".into());
            let f = client.get_folders().await?;
            let folder = f
                .conversation_folders
                .iter()
                .find(|x| x.name.as_deref() == Some("Pinned"))
                .or_else(|| f.conversation_folders.iter().find(|x| x.folder_type.as_deref() == Some("Favorites")))
                .context("no pin folder")?;
            let pinned = folder.conversation_folder_items.iter().any(|i| i.conversation_id == conv);
            let action = if pinned { "RemoveItem" } else { "AddItem" };
            let out = client
                .folder_actions(f.folder_hierarchy_version, vec![serde_json::json!({ "action": action, "folderId": folder.id, "itemId": conv })])
                .await?;
            let now = out
                .conversation_folders
                .iter()
                .find(|x| x.id == folder.id)
                .map(|x| x.conversation_folder_items.iter().any(|i| i.conversation_id == conv));
            println!("{action} on {conv}: pinned now = {now:?} (version {})", out.folder_hierarchy_version);
        }
        "mute" => {
            let conv = std::env::args().nth(2).unwrap_or_else(|| "48:notes".into());
            let on = std::env::args().nth(3).as_deref() == Some("true");
            client.set_muted(&conv, on).await?;
            let f = client.get_folders().await?;
            let muted = f
                .conversation_folders
                .iter()
                .find(|x| x.folder_type.as_deref() == Some("MutedChats"))
                .map(|x| x.conversation_folder_items.iter().any(|i| i.conversation_id == conv));
            println!("set_muted({conv}, {on}); MutedChats has it = {muted:?}");
        }
        "unread" => {
            let conv = std::env::args().nth(2).unwrap_or_else(|| "48:notes".into());
            client.mark_unread(&conv).await?;
            println!("marked {conv} unread");
        }
        "updates-raw" => {
            let text = client.list_updates_raw().await?;
            let v: serde_json::Value = serde_json::from_str(&text)?;
            let chats = v.get("chats").and_then(|c| c.as_array()).cloned().unwrap_or_default();
            println!("{} chats; keys of first: {:?}", chats.len(), chats.first().and_then(|c| c.as_object()).map(|o| o.keys().cloned().collect::<Vec<_>>()));
            for c in &chats {
                if let Some(o) = c.as_object() {
                    for k in ["alerts", "isMuted", "unpinnedTime", "historyHiddenTime", "consumptionHorizonBookmark", "threadProperties"] {
                        if let Some(val) = o.get(k) {
                            println!("  {} {k} = {}", o.get("id").and_then(|i| i.as_str()).unwrap_or("?"), val.to_string().chars().take(160).collect::<String>());
                        }
                    }
                }
            }
        }
        other => println!("unknown probe {other}"),
    }
    Ok(())
}
