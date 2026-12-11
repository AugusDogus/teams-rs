//! Dev utility: read-only probes through the real client, to confirm the
//! endpoints seen in captures answer for this session and how.
//! Usage: api-probe raw <conv> [count] | presence | folders | props | calendars | event <graph event id> | emoji | section <conv> [name] | names <object id>...

use std::sync::Arc;

use anyhow::{Context, Result};
use teams_core::api::TeamsClient;
use teams_core::auth::{Session, TokenManager};

#[path = "api_probe/notes_canary.rs"]
mod notes_canary;

/// The chat a note goes to: the notes chat, or, for a test account alone
/// (`PROBE_ACCOUNT` names the account signed in), the one named.
fn test_chat(named: Option<String>, my_name: &str) -> Result<String> {
    match (named, std::env::var("PROBE_ACCOUNT").ok()) {
        (None, _) => Ok("48:notes".to_owned()),
        (Some(conv), Some(account)) if my_name.to_lowercase().contains(&account.to_lowercase()) => Ok(conv),
        (Some(_), _) => anyhow::bail!("another chat than the notes is for a test account alone: set PROBE_ACCOUNT to its name (signed in as {my_name:?}); nothing was done"),
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let _ = env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("teams_client=info")).try_init();
    // The sockets' TLS (as the app installs it at startup).
    let _ = rustls::crypto::ring::default_provider().install_default();
    let what = std::env::args().nth(1).unwrap_or_else(|| "presence".into());
    if what == "notes-canary" {
        let marker = std::env::args().nth(2).context("notes-canary <Rune live check marker>")?;
        return notes_canary::run(&marker).await;
    }
    let session = Session::load()?.context("no saved session")?;
    let me = format!("8:orgid:{}", session.user_id);
    let my_name = session.display_name.clone().unwrap_or_default();
    let client = TeamsClient::new(Arc::new(TokenManager::new(session)));
    match what.as_str() {
        // The newest messages of a chat as the service holds them: type and
        // raw content, for a look at markup other clients send.
        "msg" => {
            // One message of a chat, whole: content and every property.
            let conv = std::env::args().nth(2).context("msg <conv> <id>")?;
            let id = std::env::args().nth(3).context("msg <conv> <id>")?;
            let page = client.get_messages_page(&conv, 30).await?;
            for m in page.messages.iter().filter(|m| m.id == id) {
                println!("{m:#?}");
            }
        }
        "scopes" => {
            // The scopes a resource's access token carries (its `scp` claim),
            // for seeing what an audience lets us do before coding against it.
            let resource = std::env::args().nth(2).context("scopes <resource>")?;
            let token = client.tokens().token(&resource).await?;
            let payload = token.split('.').nth(1).context("not a JWT")?;
            let bytes = base64::Engine::decode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, payload).context("decoding the claims")?;
            let claims: serde_json::Value = serde_json::from_slice(&bytes)?;
            println!("aud: {}", claims["aud"]);
            println!("scp: {}", claims["scp"]);
        }
        "mail-draft" => {
            // Save a draft through the client as the MCP tool does (never
            // sent): `mail-draft new <to> <subject> <body> [file...]` or
            // `mail-draft reply|reply-all <message id> <body> [file...]`;
            // prints the draft's id and web link.
            use teams_core::api::mail::{parse_address, DraftBody, DraftFile, DraftKind, DraftRequest, Placement};
            let args: Vec<String> = std::env::args().skip(2).collect();
            let usage = "mail-draft new <to> <subject> <body> [file...] | mail-draft reply|reply-all <message id> <body> [file...]";
            let (kind, to, subject, rest) = match args.first().map(String::as_str) {
                Some("new") if args.len() >= 4 => (DraftKind::New, vec![parse_address(&args[1]).context("not an address")?], Some(args[2].clone()), &args[3..]),
                Some("reply") if args.len() >= 3 => (DraftKind::Reply { message_id: args[1].clone() }, vec![], None, &args[2..]),
                Some("reply-all") if args.len() >= 3 => (DraftKind::ReplyAll { message_id: args[1].clone() }, vec![], None, &args[2..]),
                _ => anyhow::bail!("{usage}"),
            };
            let mut files = Vec::new();
            // A file is attached; `cid=<id>:<path>` puts a PNG in the body
            // instead, where an HTML body (one starting with `<`) shows it.
            for arg in &rest[1..] {
                let (placement, path, content_type) = match arg.strip_prefix("cid=").and_then(|r| r.split_once(':')) {
                    Some((id, path)) => (Placement::Inline { content_id: id.to_string() }, path, "image/png"),
                    None => (Placement::Attached, arg.as_str(), "application/pdf"),
                };
                let name = std::path::Path::new(path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| path.to_string());
                files.push(DraftFile { name, content_type: content_type.into(), bytes: std::fs::read(path)?, placement });
            }
            let body = if rest[0].starts_with('<') { DraftBody::Html(rest[0].clone()) } else { DraftBody::Text(rest[0].clone()) };
            let draft = client.mail_create_draft(&DraftRequest { kind, to, cc: vec![], subject, body, files }).await?;
            println!("id: {}\nweb link: {}", draft.id, draft.web_link);
        }
        "mail-update-draft" => {
            // Edit a draft through the client as the MCP tool does (never
            // sent): `mail-update-draft <draft id> <body or -> [arg...]`,
            // `-` keeping the body; an arg is a file to attach, `cid=<id>:<path>`
            // a PNG for the body, `rm=<attachment id>` one to take off.
            use teams_core::api::mail::{DraftBody, DraftEdit, DraftFile, Placement};
            let args: Vec<String> = std::env::args().skip(2).collect();
            anyhow::ensure!(args.len() >= 2, "mail-update-draft <draft id> <body or -> [file | cid=<id>:<path> | rm=<attachment id>]...");
            let mut edit = DraftEdit::default();
            if args[1] != "-" {
                edit.body = Some(if args[1].starts_with('<') { DraftBody::Html(args[1].clone()) } else { DraftBody::Text(args[1].clone()) });
            }
            for arg in &args[2..] {
                if let Some(id) = arg.strip_prefix("rm=") {
                    edit.remove.push(id.to_string());
                    continue;
                }
                let (placement, path, content_type) = match arg.strip_prefix("cid=").and_then(|r| r.split_once(':')) {
                    Some((id, path)) => (Placement::Inline { content_id: id.to_string() }, path, "image/png"),
                    None => (Placement::Attached, arg.as_str(), "application/pdf"),
                };
                let name = std::path::Path::new(path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| path.to_string());
                edit.add.push(DraftFile { name, content_type: content_type.into(), bytes: std::fs::read(path)?, placement });
            }
            let current = client.mail_message(&args[0]).await?;
            let attachments = client.mail_attachments(&args[0]).await?;
            let update = edit.check(&current, &attachments).map_err(anyhow::Error::msg)?;
            let draft = client.mail_update_draft(&update).await?;
            println!("id: {}\nweb link: {}", draft.id, draft.web_link);
        }
        "mail-delete-draft" => {
            // Delete a draft this probe made (Graph moves it to Deleted
            // Items); refuses anything that is not a draft.
            let id = std::env::args().nth(2).context("mail-delete-draft <id>")?;
            let m = client.mail_message(&id).await?;
            anyhow::ensure!(m.is_draft, "{id} is not a draft; left alone");
            let token = client.tokens().token(teams_core::consts::RES_GRAPH).await?;
            let url = format!("https://graph.microsoft.com/v1.0/me/messages/{}", url::form_urlencoded::byte_serialize(id.as_bytes()).collect::<String>());
            let status = reqwest::Client::new().delete(&url).bearer_auth(token).send().await?.status();
            println!("delete: {status}");
        }
        "relay-loopback" => {
            // Our relayed address on the Teams media relay, checked both
            // ways without a call: a datagram sent through the relay to
            // our own public address must arrive from the relayed one, and
            // one sent straight to the relayed address must come back
            // through the relay from our public one. Prints addresses only.
            use teams_call::call::turn::{fetch, Received, Relay};
            if std::env::var_os("RELAY_DEBUG").is_some() {
                let _ = tracing_subscriber::fmt().with_max_level(tracing_subscriber::filter::LevelFilter::TRACE).with_writer(std::io::stderr).try_init();
            }
            let auth = client.authorize_calling().await?;
            let (credentials, lasts) = fetch(&reqwest::Client::new(), &auth.skype_token).await?;
            println!("credentials: lasting {}h", lasts.as_secs() / 3600);
            tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
                let socket = std::net::UdpSocket::bind("0.0.0.0:0")?;
                let (gateways, stun_servers) = teams_call::call::media::gathering_servers();
                let public = teams_call::call::media::stun_reflexive(&socket, &stun_servers).context("no server-reflexive address")?;
                println!("public address {public}");
                let mut relay = Relay::allocate(&socket, &credentials, &gateways)?;
                let relayed = relay.relayed();
                println!("relayed address {relayed}");
                let mut buf = [0u8; 1500];
                let (mut out_ok, mut in_ok) = (false, false);
                let started = std::time::Instant::now();
                socket.set_read_timeout(Some(std::time::Duration::from_millis(100)))?;
                while started.elapsed() < std::time::Duration::from_secs(6) && !(out_ok && in_ok) {
                    // Out: through the relay to ourselves (the permission
                    // for our own address is asked on the first send).
                    if !out_ok {
                        relay.send(&socket, public, b"zz-relay-out");
                    }
                    // In: straight to the relayed address, which forwards
                    // it to us once a permission for our address is there.
                    if !in_ok {
                        let _ = socket.send_to(b"zz-relay-in", relayed);
                    }
                    let Ok((n, from)) = socket.recv_from(&mut buf) else { continue };
                    match relay.recv(&socket, from, &buf[..n]) {
                        Received::Peer { from: peer, data } if data == b"zz-relay-in" => {
                            println!("in: forwarded by the relay from {peer}");
                            in_ok = true;
                        }
                        Received::NotOurs if &buf[..n] == b"zz-relay-out" && from == relayed => {
                            println!("out: arrived from the relayed address");
                            out_ok = true;
                        }
                        _ => {}
                    }
                }
                relay.release(&socket);
                anyhow::ensure!(out_ok && in_ok, "relay loopback incomplete: out {out_ok}, in {in_ok}");
                println!("relay loopback: passed");
                Ok(())
            })
            .await??;
        }
        "share-file" => {
            // A SharePoint or OneDrive file by its link, as read_file fetches
            // it, saved to <out> (its name and size printed; never its
            // download link, a credential while it lasts).
            let usage = "share-file <link> <out>";
            let url = std::env::args().nth(2).context(usage)?;
            let out = std::env::args().nth(3).context(usage)?;
            let (info, bytes) = client.share_file(&url, 25 << 20).await?;
            println!("{} ({} bytes)", info.name, info.size);
            if let Some(bytes) = bytes {
                std::fs::write(&out, bytes)?;
                println!("saved {out}");
            }
        }
        "mail-rules" => {
            // The inbox rules in run order, as the client reads them.
            println!("{}", serde_json::to_string_pretty(&client.mail_rules().await?)?);
        }
        "mail-create-folder" => {
            let name = std::env::args().nth(2).context("mail-create-folder <name> [parent]")?;
            let parent = std::env::args().nth(3);
            println!("{}", serde_json::to_string_pretty(&client.mail_create_folder(&name, parent.as_deref()).await?)?);
        }
        "mail-create-rule" => {
            // One rule from a JSON spec: {"name", "enabled"?, "from"?, "sender"?,
            // "subject"?, "body"?, "body_or_subject"?, "header"?, the same
            // keys under "except"?, "move_to"? | "delete"?, "mark_read"?, "stop"?}.
            use teams_core::api::mail::MailAddress;
            use teams_core::api::mail_rules::{NewRule, RuleActions, RuleDisposition, RulePredicates};
            let usage = "mail-create-rule <json spec>";
            let spec: serde_json::Value = serde_json::from_str(&std::env::args().nth(2).context(usage)?).context(usage)?;
            let words = |v: &serde_json::Value, k: &str| -> Vec<String> { v[k].as_array().map(|a| a.iter().filter_map(|w| w.as_str().map(String::from)).collect()).unwrap_or_default() };
            let predicates = |v: &serde_json::Value| RulePredicates {
                from_addresses: words(v, "from").into_iter().map(|address| MailAddress { name: String::new(), address }).collect(),
                sender_contains: words(v, "sender"),
                subject_contains: words(v, "subject"),
                body_contains: words(v, "body"),
                body_or_subject_contains: words(v, "body_or_subject"),
                header_contains: words(v, "header"),
            };
            let disposition = match (spec["move_to"].as_str(), spec["delete"] == true) {
                (Some(folder), false) => RuleDisposition::MoveTo(folder.into()),
                (None, true) => RuleDisposition::Delete,
                (None, false) => RuleDisposition::Stay,
                (Some(_), true) => anyhow::bail!("a rule either moves or deletes, not both"),
            };
            let rule = NewRule {
                name: spec["name"].as_str().context("the spec needs a name")?.into(),
                sequence: None,
                enabled: spec["enabled"] != false,
                conditions: predicates(&spec),
                exceptions: predicates(&spec["except"]),
                actions: RuleActions { disposition, mark_as_read: spec["mark_read"] == true, stop_processing_rules: spec["stop"] == true },
            };
            println!("{}", serde_json::to_string_pretty(&client.mail_create_rule(&rule).await?)?);
        }
        "graph-pages" => {
            // A Graph GET followed through every @odata.nextLink: each item of
            // each page's `value`, one JSON object per line.
            let mut path = std::env::args().nth(2).context("graph-pages <path-and-query>")?;
            loop {
                let page: serde_json::Value = serde_json::from_str(&client.graph_get_raw(&path).await?)?;
                for item in page["value"].as_array().into_iter().flatten() {
                    println!("{item}");
                }
                match page["@odata.nextLink"].as_str() {
                    Some(next) => path = next.trim_start_matches("https://graph.microsoft.com/v1.0/").to_string(),
                    None => break,
                }
            }
        }
        "mail-move" | "mail-mark-read" => {
            // Message ids, one per line on stdin: moved to a folder (an id, a
            // well-known name or a top-level folder's name), or marked read.
            use std::io::BufRead;
            let ids: Vec<String> = std::io::stdin().lock().lines().map_while(Result::ok).map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect();
            let failed = if what == "mail-move" {
                let folder = std::env::args().nth(2).context("mail-move <folder> < ids")?;
                let filed = client.mail_move(&ids, &client.mail_folder_id(&folder).await?).await;
                println!("moved {}", filed.done.len());
                filed.failed
            } else {
                let filed = client.mail_mark_read(&ids, true).await;
                println!("marked read {}", filed.done.len());
                filed.failed
            };
            for miss in &failed {
                println!("failed {}: {}", miss.id, miss.error);
            }
        }
        "mail-rule-roundtrip" => {
            // One disabled rule of our own, made, read back, changed and
            // deleted through the client's rule calls; every other rule is
            // compared before and after and must be untouched.
            use teams_core::api::mail::MailAddress;
            use teams_core::api::mail_rules::{NewRule, RuleActions, RuleDisposition, RuleEdit, RulePredicates};
            const NAME: &str = "zz-agent-test (safe to delete)";
            let snapshot = |rules: &[teams_core::api::mail_rules::MessageRule]| -> Vec<String> {
                rules.iter().filter(|r| r.display_name != NAME).map(|r| serde_json::to_string(r).unwrap_or_default()).collect()
            };
            let before = client.mail_rules().await?;
            anyhow::ensure!(before.iter().all(|r| r.display_name != NAME), "a rule named {NAME:?} already exists; left alone");
            let others = snapshot(&before);
            println!("{} rules before", before.len());
            let rule = NewRule {
                name: NAME.into(),
                sequence: None,
                enabled: false,
                conditions: RulePredicates {
                    from_addresses: vec![MailAddress { name: String::new(), address: "zz-agent-test@example.invalid".into() }],
                    subject_contains: vec!["zz-agent-test-never-matches".into()],
                    ..Default::default()
                },
                exceptions: RulePredicates { body_contains: vec!["zz-agent-test-exception".into()], ..Default::default() },
                actions: RuleActions { disposition: RuleDisposition::MoveTo("archive".into()), mark_as_read: true, stop_processing_rules: false },
            };
            let made = client.mail_create_rule(&rule).await?;
            println!("made {} at sequence {} enabled={} conditions={} exceptions={} actions={}", made.id, made.sequence, made.is_enabled, made.conditions, made.exceptions, made.actions);
            let result: Result<()> = async {
                anyhow::ensure!(!made.is_enabled, "the rule came back enabled");
                let read = client.mail_rule(&made.id).await?;
                anyhow::ensure!(read.display_name == NAME && !read.is_enabled, "read back wrong: {read:?}");
                anyhow::ensure!(read.actions.get("moveToFolder").is_some() && read.actions["markAsRead"] == serde_json::json!(true), "actions read back wrong: {}", read.actions);
                println!("read back: sequence {} after the {} others", read.sequence, before.len());
                let edit = RuleEdit {
                    conditions: Some(RulePredicates { subject_contains: vec!["zz-agent-test-changed".into()], ..Default::default() }),
                    exceptions: Some(RulePredicates::default()),
                    actions: Some(RuleActions { disposition: RuleDisposition::Stay, mark_as_read: true, stop_processing_rules: true }),
                    ..Default::default()
                };
                let changed = client.mail_update_rule(&made.id, &edit).await?;
                println!("updated: enabled={} conditions={} exceptions={} actions={}", changed.is_enabled, changed.conditions, changed.exceptions, changed.actions);
                let read = client.mail_rule(&made.id).await?;
                anyhow::ensure!(!read.is_enabled, "the update switched it on");
                anyhow::ensure!(read.conditions.get("fromAddresses").is_none() && read.conditions["subjectContains"] == serde_json::json!(["zz-agent-test-changed"]), "conditions not replaced: {}", read.conditions);
                anyhow::ensure!(read.actions.get("moveToFolder").is_none() && read.actions["stopProcessingRules"] == serde_json::json!(true), "actions not replaced: {}", read.actions);
                println!("exceptions after {{}}: {}", read.exceptions);
                Ok(())
            }
            .await;
            client.mail_delete_rule(&made.id).await?;
            let after = client.mail_rules().await?;
            anyhow::ensure!(after.iter().all(|r| r.id != made.id), "the test rule is still there");
            anyhow::ensure!(snapshot(&after) == others, "another rule changed");
            println!("deleted; {} rules after, the others unchanged", after.len());
            result?;
        }
        "mail-filing-roundtrip" => {
            // A draft of our own, marked unread and read (beside an id that
            // doesn't exist, which must fail alone), archived, deleted to
            // Deleted Items through the client's filing calls, then removed
            // for good. No other message is named.
            use teams_core::api::mail::{DraftBody, DraftKind, DraftRequest};
            const NAME: &str = "zz-agent-test (safe to delete)";
            struct Place {
                parent_folder_id: String,
                is_read: bool,
                is_draft: bool,
                subject: String,
            }
            let place = |id: String| {
                let client = &client;
                async move {
                    let text = client.graph_get_raw(&format!("me/messages/{}?$select=parentFolderId,isRead,isDraft,subject", url::form_urlencoded::byte_serialize(id.as_bytes()).collect::<String>())).await?;
                    let v: serde_json::Value = serde_json::from_str(&text)?;
                    let text_of = |k: &str| v[k].as_str().unwrap_or_default().to_string();
                    anyhow::Ok(Place { parent_folder_id: text_of("parentFolderId"), is_read: v["isRead"] == true, is_draft: v["isDraft"] == true, subject: text_of("subject") })
                }
            };
            let draft = client
                .mail_create_draft(&DraftRequest { kind: DraftKind::New, to: vec![], cc: vec![], subject: Some(NAME.into()), body: DraftBody::Text("A test of the filing tools.".into()), files: vec![] })
                .await?;
            println!("made draft {}", draft.id);
            let mut id = draft.id.clone();
            let result: Result<()> = async {
                let missing = "AAMk-zz-agent-test-no-such-message".to_string();
                let marked = client.mail_mark_read(&[id.clone(), missing.clone()], false).await;
                anyhow::ensure!(marked.done == vec![id.clone()] && marked.failed.len() == 1 && marked.failed[0].id == missing, "unread batch wrong: {marked:?}");
                println!("the missing id failed alone: {}", marked.failed[0].error.chars().take(80).collect::<String>());
                anyhow::ensure!(!place(id.clone()).await?.is_read, "not marked unread");
                let marked = client.mail_mark_read(std::slice::from_ref(&id), true).await;
                anyhow::ensure!(marked.failed.is_empty() && place(id.clone()).await?.is_read, "not marked read: {marked:?}");
                println!("marked unread, then read");
                for folder in ["archive", "deleteditems"] {
                    let folder_id = client.mail_folder_id(folder).await?;
                    let moved = client.mail_move(std::slice::from_ref(&id), &folder_id).await;
                    anyhow::ensure!(moved.failed.is_empty() && moved.done.len() == 1, "move to {folder} failed: {moved:?}");
                    id = moved.done[0].new_id.clone();
                    let at = place(id.clone()).await?;
                    anyhow::ensure!(at.parent_folder_id == folder_id, "not in {folder} after the move");
                    println!("moved to {folder} (new id {})", if id == moved.done[0].id { "the same" } else { "given" });
                }
                Ok(())
            }
            .await;
            let at = place(id.clone()).await?;
            anyhow::ensure!(at.is_draft && at.subject == NAME, "{id} is not the test draft; left alone");
            let token = client.tokens().token(teams_core::consts::RES_GRAPH).await?;
            let url = format!("https://graph.microsoft.com/v1.0/me/messages/{}", url::form_urlencoded::byte_serialize(id.as_bytes()).collect::<String>());
            let status = reqwest::Client::new().delete(&url).bearer_auth(token).send().await?.status();
            println!("test draft removed: {status}");
            result?;
        }
        "graph" => {
            // A raw Graph GET, printed as it comes.
            let path = std::env::args().nth(2).context("graph <path-and-query>")?;
            println!("{}", client.graph_get_raw(&path).await?);
        }
        "raw" => {
            let conv = std::env::args().nth(2).context("raw <conv> [count]")?;
            let count: u32 = std::env::args().nth(3).and_then(|n| n.parse().ok()).unwrap_or(20);
            let page = client.get_messages_page(&conv, count).await?;
            for m in page.messages.iter().rev() {
                println!("--- {} {:?} from {:?}\n{}", m.id, m.messagetype, m.from, m.content.as_deref().unwrap_or(""));
                if let Some(e) = m.properties.as_ref().and_then(|p| p.get("emotions")) {
                    println!("emotions: {e}");
                }
                if let Some(a) = m.properties.as_ref().and_then(|p| p.get("activity")) {
                    println!("activity: {a}");
                }
            }
        }
        // A meeting's notes page: found, resolved, read and printed as text.
        // The roster of a meeting chat's running call, as its participants
        // report their streams: who has a camera or a share on. Attaches a
        // roster peek (not listed in the roster, so invisible to the call).
        // Our media offer for a meeting, shaped as the join sends it, for a
        // look beside the official client's (nothing is joined); `offer
        // person` gathers its addresses as a call between two people does
        // (the relayed one waited for).
        "offer" => {
            // With the media relay's credentials, as the warm session
            // holds them in the app, so the offer has its relayed address.
            let auth = client.authorize_calling().await?;
            match teams_call::call::turn::fetch(&reqwest::Client::new(), &auth.skype_token).await {
                Ok((credentials, lasts)) => teams_call::call::turn::remember(credentials, lasts),
                Err(e) => eprintln!("no relay credentials: {e:#}"),
            }
            let peer = match std::env::args().nth(2).as_deref() {
                Some("person") => teams_call::call::media::Peer::Person,
                _ => teams_call::call::media::Peer::Server,
            };
            let opts = teams_call::call::media::MediaOptions { peer, mic: teams_call::call::media::MicSource::Silence, ..Default::default() };
            let shaped = tokio::task::spawn_blocking(move || {
                let call = teams_call::call::media::RustMedia::new(opts)?;
                let raw = call.create_offer()?;
                anyhow::Ok(teams_call::call::sdp::to_meeting_offer(&raw))
            })
            .await??;
            println!("{shaped}");
        }
        "peek" => {
            let conv = std::env::args().nth(2).context("peek <meeting thread> [organizer oid]")?;
            let organizer_id = std::env::args().nth(3);
            let page = client.get_messages_page(&conv, 40).await?;
            let between = |s: &str, open: &str, close: &str| -> Option<String> {
                let a = s.find(open)? + open.len();
                let b = s[a..].find(close)? + a;
                Some(s[a..b].replace("&amp;", "&"))
            };
            let mut events: Vec<&teams_core::api::models::Message> =
                page.messages.iter().filter(|m| m.messagetype.as_deref() == Some("Event/Call")).collect();
            events.sort_by(|a, b| a.id.cmp(&b.id));
            let mut live: Vec<(String, String)> = Vec::new();
            for m in events {
                let c = m.content.clone().unwrap_or_default();
                let Some(call_id) = between(&c, "<callId>", "</callId>") else { continue };
                if c.contains("<ended/>") || c.contains("callEnded") {
                    live.retain(|(id, _)| *id != call_id);
                } else if let Some(url) = between(&c, "<conversationUrl>", "</conversationUrl>") {
                    live.push((call_id, url));
                }
            }
            let (call_id, url) = live.into_iter().next().context("no running call in that thread")?;
            println!("call {call_id}\n{url}");
            let me_name = my_name.clone();
            let my_id = me.clone();
            let warm = teams_call::call::CallingSession::new();
            let peek = teams_call::call::start_roster_peek(
                &tokio::runtime::Handle::current(),
                client.tokens().clone(),
                warm,
                my_id,
                me_name,
                teams_call::call::PeekTarget { conversation_url: url, thread_id: conv, organizer_id },
            );
            let mut roster = peek.roster_watch();
            for _ in 0..6 {
                tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                let people = roster.borrow_and_update().clone();
                if people.is_empty() {
                    continue;
                }
                for p in &people {
                    println!(
                        "{:<28} active={} camera={:?} share={:?} audio={:?} muted={}",
                        p.name, p.active, p.video_source, p.share_source, p.audio_source, p.muted
                    );
                }
                break;
            }
            drop(peek);
        }
        "notes" => {
            let thread = std::env::args().nth(2).context("notes <meeting thread id>")?;
            let chats = client.list_updates_raw().await?;
            let v: serde_json::Value = serde_json::from_str(&chats)?;
            let chat = v
                .get("chats")
                .and_then(|c| c.as_array())
                .and_then(|c| c.iter().find(|c| c.get("id").and_then(|i| i.as_str()) == Some(thread.as_str())))
                .context("meeting chat not in the list")?;
            let info = chat.get("meetingInformation").context("chat without meetingInformation")?;
            let ical = info.get("iCalUid").and_then(|s| s.as_str()).context("no iCalUid")?;
            let organizer = info.get("organizerId").and_then(|s| s.as_str()).context("no organizerId")?;
            println!("iCalUid {ical}\norganizer {organizer}");
            let link = client.find_meeting_notes_link(&thread, ical, organizer).await?.context("the meeting has no notes")?;
            println!("notes link {link}");
            let file = client.loop_file(&link).await?;
            println!("file {} on {} drive {} item {}", file.name, file.host, file.drive_id, file.item_id);
            let snapshot = client.loop_snapshot(&file).await?;
            println!("snapshot {} bytes, epoch {:?}", snapshot.bytes.len(), snapshot.epoch);
            let mut text = teams_core::notes::text_from_snapshot(&snapshot.bytes)?;
            println!("store {} at sequence {}", text.store, text.sequence);
            match client.loop_ops(&file, text.sequence).await {
                Ok(ops) => {
                    println!("{} ops after the snapshot", ops.len());
                    for op in &ops {
                        teams_core::notes::apply_message(&mut text, op);
                    }
                }
                Err(e) => println!("ops not read: {e:#}"),
            }
            // `notes <thread> live`: then join the session and watch the op
            // stream for half a minute, printing what arrives.
            if std::env::args().nth(3).as_deref() == Some("live") {
                let session = client.loop_join_session(&file, snapshot.epoch.as_deref()).await?;
                println!("session: socket {} document {} tenant {}", session.socket_host, session.document_id, session.tenant_id);
                let (tx, mut rx) = futures::channel::mpsc::unbounded();
                let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
                let (_out_tx, out_rx) = tokio::sync::mpsc::unbounded_channel();
                tokio::spawn(teams_core::notes::socket::run(session, tx, out_rx, stop_rx));
                let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(30);
                loop {
                    use futures::StreamExt as _;
                    tokio::select! {
                        ev = rx.next() => match ev {
                            Some(teams_core::notes::socket::NotesEvent::Ops(msgs)) => {
                                for m in &msgs { teams_core::notes::apply_message(&mut text, m); }
                                println!("{} op(s), sequence now {}", msgs.len(), text.sequence);
                            }
                            Some(ev) => println!("{ev:?}"),
                            None => break,
                        },
                        _ = tokio::time::sleep_until(deadline) => break,
                    }
                }
                drop(stop_tx);
            }
            for p in text.doc.paragraphs() {
                let indent = p.list_level.map(|l| "  ".repeat(l as usize + 1) + "• ").unwrap_or_default();
                let style = match p.style {
                    teams_core::notes::Style::Heading(n) => format!("[H{n}] "),
                    teams_core::notes::Style::Body => String::new(),
                };
                println!("{indent}{style}{}", p.text);
            }
        }
        // Presence of me, or of the given object ids: `presence [id…]`.
        "presence" => {
            let ids: Vec<String> = std::env::args().skip(2).map(|id| format!("8:orgid:{id}")).collect();
            let ids = if ids.is_empty() { vec![me] } else { ids };
            for p in client.get_presence(&ids).await? {
                let pr = p.presence.unwrap_or_default();
                println!(
                    "{}: availability={:?} activity={:?} lastActive={:?} note={:?} location={:?}",
                    p.mri,
                    pr.availability,
                    pr.activity,
                    pr.last_active_time,
                    pr.note.map(|n| n.message),
                    pr.work_location.map(|w| w.location)
                );
            }
        }
        // Every team's channels with the read state the service keeps for
        // them: what the sidebar's dots on channels and teams come from.
        "channels" => {
            let text = client.list_updates_raw().await?;
            let updates: teams_core::api::models::UpdatesResponse = serde_json::from_str(&text)?;
            for t in &updates.teams {
                println!("{}", t.display_name.as_deref().unwrap_or("Team"));
                for c in t.channels.iter().chain(t.available_channels.iter()) {
                    println!("   {:<44} read={} muted={} last={:?}", c.display_name.as_deref().unwrap_or("?"), c.is_message_read, c.is_muted, c.last_message.as_ref().and_then(|m| m.compose_time.clone()));
                }
            }
            let mine = updates.channels.iter().filter(|c| c.is_member).count();
            println!("{} private/shared channels of mine, {} unread", mine, updates.channels.iter().filter(|c| c.is_member && !c.is_message_read).count());
        }
        "folders" => {
            let f = client.get_folders().await?;
            println!("version {}", f.folder_hierarchy_version);
            for folder in &f.conversation_folders {
                println!("  {} {:?} {:?} ({} items)", folder.id, folder.name, folder.folder_type, folder.conversation_folder_items.len());
            }
        }
        "chat" => {
            // One chat's object from /updates, whole.
            let conv = std::env::args().nth(2).context("chat <conv>")?;
            let text = client.list_updates_raw().await?;
            let v: serde_json::Value = serde_json::from_str(&text)?;
            for key in ["chats", "channels"] {
                for c in v.get(key).and_then(|x| x.as_array()).cloned().unwrap_or_default() {
                    if c.get("id").and_then(|x| x.as_str()) == Some(conv.as_str()) {
                        println!("{}", serde_json::to_string_pretty(&c)?);
                    }
                }
            }
        }
        "mark-read" => {
            // Our own read horizon on a chat, as opening it in the app sets it.
            let conv = std::env::args().nth(2).context("mark-read <conv> <message id>")?;
            let id: i64 = std::env::args().nth(3).context("mark-read <conv> <message id>")?.parse()?;
            match client.set_consumption_horizon(&conv, id).await {
                Ok(()) => println!("horizon set to {id}"),
                Err(e) => println!("horizon not set: {e:#}"),
            }
        }
        "stun" => {
            // Our address as the internet sees it, from the media socket's
            // STUN binding (the Teams relay gateway, else a public server).
            let socket = std::net::UdpSocket::bind("0.0.0.0:0")?;
            let (_, stun_servers) = teams_call::call::media::gathering_servers();
            println!("servers {stun_servers:?}");
            println!("local {} -> reflexive {:?}", socket.local_addr()?, teams_call::call::media::stun_reflexive(&socket, &stun_servers));
        }
        "unread-state" => {
            // What the service calls unread right now: chats and channels
            // from /updates, and the newest activity feed rows.
            let text = client.list_updates_raw().await?;
            let v: serde_json::Value = serde_json::from_str(&text)?;
            for key in ["chats", "channels"] {
                for c in v.get(key).and_then(|x| x.as_array()).cloned().unwrap_or_default() {
                    let read = c.get("isRead").and_then(|x| x.as_bool());
                    if read == Some(false) {
                        let last = c.get("lastMessage").cloned().unwrap_or_default();
                        println!(
                            "{key} unread: {:?} id={} type={:?} last={:?} from={:?} muted={:?} horizon={:?}",
                            c.get("title").or(c.get("displayName")).and_then(|x| x.as_str()).unwrap_or("-"),
                            c.get("id").and_then(|x| x.as_str()).unwrap_or("-"),
                            c.get("chatType").and_then(|x| x.as_str()),
                            last.get("composeTime").and_then(|x| x.as_str()),
                            last.get("imDisplayName").and_then(|x| x.as_str()),
                            c.get("isMuted").or(c.get("alerts")),
                            c.get("consumptionHorizon").and_then(|x| x.as_str()),
                        );
                    }
                }
                let n = v.get(key).and_then(|x| x.as_array()).map(|a| a.len()).unwrap_or(0);
                println!("{key}: {n} total");
            }
            let msgs = client.get_messages("48:notifications", 8).await?;
            for m in msgs {
                let a = m.properties.as_ref().and_then(|p| p.get("activity")).cloned().unwrap_or_default();
                println!(
                    "activity {} {:?} {:?} in {:?} by {:?} deleted={} isread={:?}",
                    m.id,
                    a.get("activityType").and_then(|x| x.as_str()),
                    a.get("activityTimestamp").and_then(|x| x.as_str()),
                    a.get("sourceThreadTopic").and_then(|x| x.as_str()),
                    a.get("sourceUserImDisplayName").and_then(|x| x.as_str()),
                    m.properties.as_ref().and_then(|p| p.get("deletetime")).is_some(),
                    m.properties.as_ref().and_then(|p| p.get("isread"))
                );
            }
        }
        // Read-only OWA checks for the RSVP path: a Graph event id as OWA's
        // item id, and the mailbox's time zone.
        "owa-id" => {
            let id = std::env::args().nth(2).context("owa-id <graph event id>")?;
            match client.owa_time_zone().await {
                Ok(tz) => println!("time zone: {tz}"),
                Err(e) => println!("time zone: {e:#}"),
            }
            println!("item id: {}", client.owa_item_id(&id).await?);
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
        "events" => {
            // One day's events from the Teams calendar, raw, with what
            // joining needs: subject, organizer, the join link, the ids.
            let day = std::env::args().nth(2).context("events <YYYY-MM-DD>")?;
            let d = chrono::NaiveDate::parse_from_str(&day, "%Y-%m-%d")?;
            let to_utc = |d: chrono::NaiveDate| d.and_hms_opt(0, 0, 0).unwrap().and_local_timezone(chrono::Local).single().unwrap().with_timezone(&chrono::Utc).to_rfc3339();
            let text = client.list_calendar_raw(&to_utc(d), &to_utc(d + chrono::Duration::days(1))).await?;
            let v: serde_json::Value = serde_json::from_str(&text)?;
            for e in v.get("value").and_then(|x| x.as_array()).cloned().unwrap_or_default() {
                let subject = e.get("subject").and_then(|x| x.as_str()).unwrap_or("-");
                if std::env::args().nth(3).is_some_and(|want| !subject.to_lowercase().contains(&want.to_lowercase())) {
                    continue;
                }
                println!("== {subject}");
                let mut keys: Vec<&String> = e.as_object().map(|o| o.keys().collect()).unwrap_or_default();
                keys.sort();
                for k in keys {
                    let val = e[k].to_string();
                    if val == "null" || val == "\"\"" || val == "[]" || val == "{}" { continue; }
                    println!("  {k}: {}", if val.len() > 400 { format!("{}…", &val[..400]) } else { val });
                }
            }
        }
        "long-events" => {
            // How each calendar source encodes all-day and multi-day
            // events, raw: this week's events of a day or more.
            let start = std::env::args().nth(2).unwrap_or_else(|| "2026-09-07".into());
            let s = chrono::NaiveDate::parse_from_str(&start, "%Y-%m-%d")?;
            let to_utc = |d: chrono::NaiveDate| d.and_hms_opt(0, 0, 0).unwrap().and_local_timezone(chrono::Local).single().unwrap().with_timezone(&chrono::Utc).to_rfc3339();
            let (from, to) = (to_utc(s), to_utc(s + chrono::Duration::days(6)));
            println!("range {from} .. {to}");
            let text = client.list_calendar_raw(&from, &to).await?;
            let v: serde_json::Value = serde_json::from_str(&text)?;
            println!("== teams calendar");
            for e in v.get("value").and_then(|x| x.as_array()).cloned().unwrap_or_default() {
                let g = |k: &str| e.get(k).map(|x| x.to_string()).unwrap_or_default();
                let (st, en) = (g("startTime"), g("endTime"));
                let long = chrono::DateTime::parse_from_rfc3339(st.trim_matches('"')).ok().zip(chrono::DateTime::parse_from_rfc3339(en.trim_matches('"')).ok()).map(|(a, b)| (b - a) >= chrono::Duration::hours(22)).unwrap_or(false);
                if long {
                    println!("  {:<40} start={st} end={en} tz={} utcOffset={} allDay={} type={}", g("subject"), g("eventTimeZone"), g("utcOffset"), g("isAllDayEvent"), g("eventType"));
                }
            }
            for c in client.graph_calendars().await? {
                let evs = client.graph_calendar_view(&c.id, &from, &to).await?;
                let long: Vec<_> = evs.iter().filter(|e| e.is_all_day || e.start.as_ref().zip(e.end.as_ref()).map(|(a, b)| a.date_time[..10] != b.date_time[..10]).unwrap_or(false)).collect();
                if long.is_empty() { continue; }
                println!("== graph calendar {}", c.name);
                for e in long {
                    println!("  {:<40} allDay={} start={:?} end={:?}", e.subject, e.is_all_day, e.start.as_ref().map(|d| format!("{} {}", d.date_time, d.time_zone)), e.end.as_ref().map(|d| format!("{} {}", d.date_time, d.time_zone)));
                }
            }
        }
        "channel-files" => {
            // Whether Graph will list a channel's folder for us (read-only).
            let team = std::env::args().nth(2).context("need <team id>")?;
            let channel = std::env::args().nth(3).context("need <channel id>")?;
            let folder = client.graph_get_raw(&format!("teams/{team}/channels/{}/filesFolder", urlencoding_probe(&channel))).await?;
            println!("filesFolder: {}", &folder[..folder.len().min(600)]);
            let v: serde_json::Value = serde_json::from_str(&folder)?;
            if let (Some(drive), Some(id)) = (v.pointer("/parentReference/driveId").and_then(|x| x.as_str()), v.get("id").and_then(|x| x.as_str())) {
                let children = client.graph_get_raw(&format!("drives/{drive}/items/{id}/children?$select=id,name,size,folder,file,lastModifiedDateTime,webUrl&$top=200")).await?;
                let c: serde_json::Value = serde_json::from_str(&children)?;
                for item in c.get("value").and_then(|x| x.as_array()).into_iter().flatten() {
                    let s = |k: &str| item.get(k).and_then(|x| x.as_str()).unwrap_or("");
                    println!("  {} {} {} {} {}", if item.get("folder").is_some() { "dir " } else { "file" }, s("name"), item.get("size").and_then(|x| x.as_u64()).unwrap_or(0), s("id"), s("webUrl"));
                }
            }
        }
        "followed" => {
            // Followed threads across every channel, with whether they hold
            // replies we haven't read (read-only).
            let updates = client.list_updates(None).await?;
            let mut channels: Vec<(String, String, String)> = Vec::new();
            for t in &updates.teams {
                for c in t.channels.iter().chain(t.available_channels.iter()) {
                    channels.push((c.id.clone(), t.id.clone(), c.display_name.clone().unwrap_or_default()));
                }
            }
            println!("{} channels", channels.len());
            for (channel, team, name) in channels {
                let page = match client.followed_thread_page(&channel, &team).await {
                    Ok(p) => p,
                    Err(e) => {
                        println!("  {name}: {e:#}");
                        continue;
                    }
                };
                for post in page.posts {
                    let Some(rc) = post.rc_metadata_response.as_ref().and_then(|r| r.rc_metadata.as_ref()) else { continue };
                    if rc.follow_state == "none" {
                        continue;
                    }
                    let latest = post.replies.as_ref().map(|r| r.messages.iter().filter_map(|m| m.id.parse::<i64>().ok()).max().unwrap_or(0)).unwrap_or(0);
                    let unread = latest > rc.l2ch.unwrap_or(0);
                    println!("  {name}: root {} {} replies latest={latest} read_until={:?} unread={unread} state={}", post.id, post.replies.as_ref().map(|r| r.messages.len()).unwrap_or(0), rc.l2ch, rc.follow_state);
                }
            }
        }
        "members" => {
            // Membership changes with the conversation spelled out: only
            // for a test group. members <conv> add|remove <object id> [share]
            // | topic <conv> <name>
            let conv = std::env::args().nth(2).context("need <conv>")?;
            let what = std::env::args().nth(3).context("need add|remove|topic")?;
            let arg = std::env::args().nth(4).unwrap_or_default();
            match what.as_str() {
                "add" => {
                    let share: i64 = std::env::args().nth(5).and_then(|s| s.parse().ok()).unwrap_or(0);
                    client.add_members(&conv, std::slice::from_ref(&arg), share).await?;
                    println!("added {arg} to {conv} (shareHistoryTime {share})");
                }
                "remove" => {
                    client.remove_member(&conv, &arg).await?;
                    println!("removed {arg} from {conv}");
                }
                "topic" => {
                    client.set_topic(&conv, &arg).await?;
                    println!("topic of {conv} is now {arg:?}");
                }
                other => anyhow::bail!("unknown members action {other}"),
            }
        }
        // The people picker's search: `people <query>` (read-only).
        "people" => {
            let q = std::env::args().nth(2).context("people <query>")?;
            for p in client.search_people(&q).await? {
                println!("{} | {} | {:?}", p.object_id, p.display_name, p.email);
            }
        }
        // The account behind an address: `account <email>` (read-only).
        "account" => {
            let e = std::env::args().nth(2).context("account <email>")?;
            println!("{:?}", client.accounts_by_email(std::slice::from_ref(&e)).await?);
        }
        // The picker's user search, raw: `users <query>` (read-only).
        "users" => {
            let q = std::env::args().nth(2).context("users <query>")?;
            for p in client.search_users(&q).await? {
                println!("{} | {} | {:?}", p.object_id, p.display_name, p.email);
            }
        }
        // A conversation's members from the chat service, as the web
        // client's mention picker reads them: `thread-members <conv>` (read-only).
        "thread-members" => {
            let conv = std::env::args().nth(2).context("thread-members <conv>")?;
            let pages = client.thread_members_raw(&conv, 50).await?;
            println!("{} page(s)", pages.len());
            let v: serde_json::Value = serde_json::from_str(&pages[0])?;
            println!("keys: {:?}", v.as_object().map(|o| o.keys().cloned().collect::<Vec<_>>()));
            let members = v.get("members").and_then(|m| m.as_array()).cloned().unwrap_or_default();
            println!("{} members on page 1; first: {}", members.len(), members.first().map(|m| m.to_string()).unwrap_or_default().chars().take(500).collect::<String>());
        }
        "people-card" => {
            // The profile card's data for a person, from the People Cards
            // service (read-only).
            let id = std::env::args().nth(2).context("need <object id>")?;
            let name = std::env::args().nth(3).unwrap_or_default();
            let email = std::env::args().nth(4);
            let mri = format!("8:orgid:{id}");
            let profile = client.fetch_profile_details(std::slice::from_ref(&mri)).await?.remove(&mri);
            println!("profile lookup: {profile:?}");
            let card = client.people_card(&id, &profile.unwrap_or_else(|| teams_core::api::models::Profile { name: name.clone(), email: email.clone(), ..Default::default() })).await?;
            println!("{card:#?}");
            match client.org_chart(teams_core::api::PersonRef { id: &id, name: &name, email: email.as_deref() }).await {
                Ok(org) => println!("org: chain={:?} directs={} works_with={}", org.chain.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), org.directs.len(), org.works_with.len()),
                Err(e) => println!("org chart: {e:#}"),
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
        "names" => {
            let mris: Vec<String> = std::env::args().skip(2).map(|id| format!("8:orgid:{id}")).collect();
            for (mri, name) in client.fetch_profiles(&mris).await? {
                println!("{mri} = {name}");
            }
        }
        "federated" => {
            let mris: Vec<String> = std::env::args().skip(2).map(|id| format!("8:orgid:{id}")).collect();
            let (status, text) = client
                .mt_post_raw("beta/users/fetchFederated?edEnabled=false&includeDisabledAccounts=true", &serde_json::json!(mris))
                .await?;
            println!("{status}\n{text}");
        }
        // The accounts other organisations have for these addresses, raw:
        // `federated-email <address>...` (read-only).
        "federated-email" => {
            let emails: Vec<String> = std::env::args().skip(2).collect();
            let (status, text) = client.mt_post_raw("beta/users/fetchFederatedByEmails?includeDisabledAccounts=true", &serde_json::json!(emails)).await?;
            println!("{status}\n{text}");
        }
        // Not reversible: there is no captured delete-section call.
        "new-section" => {
            let conv = std::env::args().nth(2).context("need <conv>")?;
            let name = std::env::args().nth(3).context("need <name>")?;
            let f = client.get_folders().await?;
            let out = client.create_folder(f.folder_hierarchy_version, &name, &conv).await?;
            for folder in &out.conversation_folders {
                println!("{} {:?} ({} items)", folder.id, folder.name, folder.conversation_folder_items.len());
            }
        }
        // Sends into the chat you name (the notes chat is the safe target).
        "send-image" => {
            let conv = std::env::args().nth(2).unwrap_or_else(|| "48:notes".into());
            let path = std::env::args().nth(3).context("need <image file>")?;
            let bytes = std::fs::read(&path)?;
            let id = client.upload_image(&conv, "image.png", bytes).await?;
            println!("uploaded {id}");
            let html = format!(
                "<p><img alt=\"image\" src=\"https://us-api.asm.skype.com/v1/objects/{id}/views/imgo\" itemtype=\"http://schema.skype.com/AMSImage\" width=\"60\" height=\"40\" itemscope=\"png\" itemid=\"{id}\"></p>"
            );
            client.send_message_with_ams(&conv, &html, std::slice::from_ref(&id)).await?;
            println!("sent to {conv}");
            let back = client.fetch_object_image(&id).await?;
            println!("fetched back: {:?} bytes", back.map(|b| b.len()));
        }
        "emoji" => {
            let catalog = client.emoji_catalog().await?;
            for c in &catalog.categories {
                println!("{:<20} {} emoji", c.title, c.emoticons.len());
            }
            let custom = client.custom_emoji().await?;
            for e in custom.categories.iter().flat_map(|c| c.emoticons.iter()) {
                let art = match e.document_id.as_deref() {
                    Some(id) => client.fetch_custom_emoji_image(id).await?.map(|b| b.len()),
                    None => None,
                };
                println!("custom {:<16} deleted={} art={:?} bytes", e.description, e.is_deleted, art);
            }
        }
        // Reversible writes against a chat you name (the notes chat is the
        // safe target): filing under a section, mute toggles, mark-unread.
        "section" => {
            let conv = std::env::args().nth(2).unwrap_or_else(|| "48:notes".into());
            let target = std::env::args().nth(3);
            let f = client.get_folders().await?;
            let sections: Vec<_> = f
                .conversation_folders
                .iter()
                .filter(|x| matches!(x.folder_type.as_deref(), Some("UserCreated" | "Favorites")))
                .collect();
            let current = sections.iter().find(|x| x.conversation_folder_items.iter().any(|i| i.conversation_id == conv));
            let to = match &target {
                Some(name) => Some(sections.iter().find(|x| x.name.as_deref() == Some(name)).context("no such section")?),
                None => None,
            };
            if current.map(|c| c.id.as_str()) == to.map(|t| t.id.as_str()) {
                println!("{conv} is already filed as asked ({target:?})");
                return Ok(());
            }
            let mut actions = Vec::new();
            if let Some(from) = current {
                actions.push(serde_json::json!({ "action": "RemoveItem", "folderId": from.id, "itemId": conv }));
            }
            if let Some(to) = to {
                actions.push(serde_json::json!({ "action": "AddItem", "folderId": to.id, "itemId": conv }));
            }
            println!("{conv}: {:?} -> {:?} ({} actions)", current.and_then(|c| c.name.clone()), target, actions.len());
            let out = client.folder_actions(f.folder_hierarchy_version, actions).await?;
            let now: Vec<_> = out
                .conversation_folders
                .iter()
                .filter(|x| x.conversation_folder_items.iter().any(|i| i.conversation_id == conv))
                .filter_map(|x| x.name.clone())
                .collect();
            println!("now in {now:?} (version {})", out.folder_hierarchy_version);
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
        // Read a chat from "another device": move our read horizon to its
        // last message, as the phone does when the chat is opened there; or
        // with `back`, to the message before it, which leaves the chat unread.
        "read" => {
            let conv = std::env::args().nth(2).unwrap_or_else(|| "48:notes".into());
            let back = std::env::args().nth(3).as_deref() == Some("back");
            let msgs = client.get_messages(&conv, 5).await?;
            let mut ids: Vec<i64> = msgs.iter().filter_map(|m| m.id.parse::<i64>().ok()).collect();
            ids.sort_unstable();
            let target = if back { ids.iter().rev().nth(1) } else { ids.last() }.context("not enough messages in the chat")?;
            client.set_consumption_horizon(&conv, *target).await?;
            println!("read {conv} up to {target} (newest {:?})", ids.last());
        }
        "mention-edit-roundtrip" => {
            // A message mentioning us, edited keeping the mention and then
            // without it, each as the app sends an edit: what the service
            // holds after each (is the span there, does the `mentions`
            // property name us, is the message's importance still its
            // own). Writes to the notes chat only, and deletes its message.
            use teams_core::util::{compose_html_mentions, edit_properties, kept_properties, parse_mentions, Mention};
            let conv = "48:notes";
            let people = [Mention::person("Probe", me.clone())];
            let (html, mentions) = compose_html_mentions("probe mention edit @Probe", &people);
            client.send_message_with(conv, &html, serde_json::json!({ "mentions": mentions.context("no mention composed")?, "importance": "high" }), &[]).await?;
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            let msgs = client.get_messages(conv, 5).await?;
            let id = msgs.iter().filter(|m| m.content.as_deref().unwrap_or("").contains("probe mention edit")).map(|m| m.id.clone()).max_by_key(|id| id.parse::<i64>().unwrap_or(0)).context("the probe's message is not in the chat")?;
            let show = |label: &'static str, msgs: &[teams_core::api::models::Message]| {
                for m in msgs.iter().filter(|m| m.id == id) {
                    let content = m.content.as_deref().unwrap_or("");
                    let named = parse_mentions(m.properties.as_ref());
                    let mut keys: Vec<String> = m.properties.as_ref().and_then(|p| p.as_object()).map(|o| o.keys().cloned().collect()).unwrap_or_default();
                    keys.sort();
                    println!(
                        "{label}: span={} mentions={} naming us={} importance={:?} mentions raw={:?}\n  content={content}\n  properties={keys:?}",
                        content.contains("schema.skype.com/Mention"),
                        named.len(),
                        named.iter().all(|n| n.mri == me) && !named.is_empty(),
                        m.properties.as_ref().and_then(|p| p.get("importance")),
                        m.properties.as_ref().and_then(|p| p.get("mentions")).map(|v| v.to_string().replace(&me, "<me>")),
                    );
                }
            };
            show("sent", &msgs);
            // `keep`: the message stays, for the app's own edit to be
            // tried on it (`delete-own 48:notes "probe mention"` after).
            if std::env::args().nth(2).as_deref() == Some("keep") {
                return Ok(());
            }
            let kept = |msgs: &[teams_core::api::models::Message]| msgs.iter().find(|m| m.id == id).map(|m| kept_properties(m.properties.as_ref())).unwrap_or_default();
            let (html, mentions) = compose_html_mentions("probe mention edit, edited @Probe", &people);
            client.edit_message(conv, &id, &html, edit_properties(&kept(&msgs), None, &html, mentions), &[]).await?;
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            let msgs = client.get_messages(conv, 5).await?;
            show("edited keeping it", &msgs);
            let (html, mentions) = compose_html_mentions("probe mention edit, edited again with no one", &[]);
            client.edit_message(conv, &id, &html, edit_properties(&kept(&msgs), None, &html, mentions), &[]).await?;
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            show("edited without it", &client.get_messages(conv, 5).await?);
            client.delete_message(conv, &id).await?;
            println!("deleted {id}");
        }
        "list-start" => {
            // Whether the service keeps the number a list starts at: a
            // list from 3 by `start`, and an item numbered 7 by `value`,
            // read back as the service holds them. Writes to the notes
            // chat only, and deletes its message unless told `keep` (to be
            // looked at in the official client, which is what says whether
            // the number is drawn).
            let conv = "48:notes";
            client.send_message(conv, "<p>probe list start: the list under this should read 3, 4, then 7</p><ol start=\"3\"><li>three</li><li>four</li></ol><ol><li value=\"7\">seven</li></ol>").await?;
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            let msgs = client.get_messages(conv, 5).await?;
            let sent = msgs.iter().filter(|m| m.content.as_deref().unwrap_or("").contains("probe list start")).max_by_key(|m| m.id.parse::<i64>().unwrap_or(0)).context("the probe's message is not in the chat")?;
            let content = sent.content.as_deref().unwrap_or("");
            println!("held: start kept={} value kept={}\n  content={content}", content.contains("start=\"3\""), content.contains("value=\"7\""));
            if std::env::args().nth(2).as_deref() == Some("keep") {
                println!("kept {}", sent.id);
                return Ok(());
            }
            client.delete_message(conv, &sent.id).await?;
            println!("deleted {}", sent.id);
        }
        "delete-test" => {
            // What a soft-deleted message looks like afterwards, in the
            // conversation's messages and in /updates. Writes to the notes
            // chat only.
            let conv = "48:notes";
            client.send_message(conv, "<p>probe delete test</p>").await?;
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            let msgs = client.get_messages(conv, 3).await?;
            let newest = msgs.iter().max_by_key(|m| m.id.parse::<i64>().unwrap_or(0)).context("no messages")?;
            println!("before delete: id={} type={:?} content={:?}", newest.id, newest.messagetype, newest.content);
            let id = newest.id.clone();
            client.delete_message(conv, &id).await?;
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            let msgs = client.get_messages(conv, 3).await?;
            for m in msgs.iter().filter(|m| m.id == id) {
                println!("after delete: id={} type={:?} content={:?} properties={}", m.id, m.messagetype, m.content, m.properties.as_ref().map(|p| p.to_string()).unwrap_or_default());
            }
            if !msgs.iter().any(|m| m.id == id) {
                println!("after delete: message {id} gone from the page; newest now {:?}", msgs.iter().map(|m| m.id.as_str()).max());
            }
            let text = client.list_updates_raw().await?;
            let v: serde_json::Value = serde_json::from_str(&text)?;
            for c in v.get("chats").and_then(|c| c.as_array()).into_iter().flatten() {
                if c.get("id").and_then(|i| i.as_str()) == Some(conv) {
                    println!("updates chat: lastMessage={}", c.get("lastMessage").map(|l| l.to_string()).unwrap_or("absent".into()));
                }
            }
        }
        "event-create" => {
            // A private hour on our own calendar tomorrow at 3 PM local, to
            // try the calendar's editing on; remove it with event-delete.
            let start = (chrono::Local::now() + chrono::Duration::days(1)).date_naive().and_hms_opt(15, 0, 0).unwrap();
            let ev = teams_core::api::client::NewEvent {
                subject: "teams-client test (delete me)".into(),
                start,
                end: start + chrono::Duration::hours(1),
                time_zone: "America/Chicago".into(),
                all_day: false,
                required: Vec::new(),
                optional: Vec::new(),
                location: String::new(),
                body_html: String::new(),
                online: false,
                show_as: "free".into(),
                reminder: None,
                categories: Vec::new(),
                private: true,
                recurrence: None,
                response_requested: false,
                hide_attendees: false,
                allow_new_time_proposals: false,
                calendar_id: None,
            };
            let id = client.create_event(&ev).await?;
            println!("created {id}");
        }
        "cal-raw" => {
            // A day's events as the Teams calendar API sends them, one per line.
            let day = std::env::args().nth(2).context("cal-raw <yyyy-mm-dd>")?;
            let d = chrono::NaiveDate::parse_from_str(&day, "%Y-%m-%d")?;
            let to_utc = |d: chrono::NaiveDate| d.and_hms_opt(0, 0, 0).unwrap().and_local_timezone(chrono::Local).single().unwrap().with_timezone(&chrono::Utc).to_rfc3339();
            let text = client.list_calendar_raw(&to_utc(d), &to_utc(d + chrono::Duration::days(1))).await?;
            let v: serde_json::Value = serde_json::from_str(&text)?;
            for e in v.get("value").and_then(|a| a.as_array()).into_iter().flatten() {
                let pick: serde_json::Map<String, serde_json::Value> = e
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter(|(k, _)| ["subject", "myResponseType", "organizerName", "isOrganizer", "showAs", "isResponseRequested", "eventType"].contains(&k.as_str()))
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect();
                println!("{}", serde_json::Value::Object(pick));
            }
        }
        "meeting-create" => {
            // A Teams meeting on a test account's own calendar, starting
            // now, with nobody invited: something for the call harness to
            // join as a meeting is joined. Its id and join link; remove it
            // with event-delete.
            anyhow::ensure!(std::env::var("PROBE_ACCOUNT").is_ok_and(|account| my_name.to_lowercase().contains(&account.to_lowercase())), "meeting-create is for a test account alone: set PROBE_ACCOUNT to its name (signed in as {my_name:?}); nothing was done");
            let start = chrono::Local::now().naive_local();
            let ev = teams_core::api::client::NewEvent {
                subject: "call harness meeting (delete me)".into(),
                start,
                end: start + chrono::Duration::hours(1),
                time_zone: "America/Chicago".into(),
                all_day: false,
                required: Vec::new(),
                optional: Vec::new(),
                location: String::new(),
                body_html: String::new(),
                online: true,
                show_as: "free".into(),
                reminder: None,
                categories: Vec::new(),
                private: true,
                recurrence: None,
                response_requested: false,
                hide_attendees: false,
                allow_new_time_proposals: false,
                calendar_id: None,
            };
            let id = client.create_event(&ev).await?;
            println!("created {id}");
            for _ in 0..10 {
                let got = client.graph_event(&id).await?;
                if let Some(link) = got.online_meeting.as_ref().and_then(|meeting| meeting.join_url.clone()) {
                    println!("join {link}");
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            }
        }
        "event-show" => {
            let id = std::env::args().nth(2).context("event-show <id>")?;
            let got = client.graph_event(&id).await?;
            println!("{:?} start={:?} end={:?}", got.subject, got.start.as_ref().map(|s| s.date_time.clone()), got.end.as_ref().map(|s| s.date_time.clone()));
        }
        "cal-find" => {
            // Events on a day across every Graph calendar whose subject
            // contains a word: cal-find <YYYY-MM-DD> <word>
            let day = std::env::args().nth(2).context("cal-find <YYYY-MM-DD> <word>")?;
            let word = std::env::args().nth(3).unwrap_or_default().to_lowercase();
            let d = chrono::NaiveDate::parse_from_str(&day, "%Y-%m-%d")?;
            let to_utc = |d: chrono::NaiveDate| d.and_hms_opt(0, 0, 0).unwrap().and_local_timezone(chrono::Local).single().unwrap().with_timezone(&chrono::Utc).to_rfc3339();
            let (from, to) = (to_utc(d), to_utc(d + chrono::Duration::days(1)));
            for c in client.graph_calendars().await? {
                for e in client.graph_calendar_view(&c.id, &from, &to).await? {
                    if !e.subject.to_lowercase().contains(&word) { continue; }
                    let at = |t: &Option<teams_core::api::models::GraphDateTime>| t.as_ref().map(|d| format!("{} {}", d.date_time, d.time_zone)).unwrap_or_default();
                    println!("{} | {} | start={} end={} | {}", c.name, e.subject, at(&e.start), at(&e.end), e.id);
                }
            }
        }
        "event-move" => {
            // event-move <id> <YYYY-MM-DDTHH:MM> <YYYY-MM-DDTHH:MM> (local)
            let id = std::env::args().nth(2).context("event-move <id> <start> <end>")?;
            let at = |n: usize| -> Result<chrono::NaiveDateTime> {
                let s = std::env::args().nth(n).context("event-move <id> <start> <end>")?;
                Ok(chrono::NaiveDateTime::parse_from_str(&s, "%Y-%m-%dT%H:%M")?)
            };
            client.move_event_quietly(&id, at(3)?, at(4)?).await?;
            println!("moved");
        }
        "feed" => {
            // The activity feed's channel rows: what each names as its
            // thread, message and reply chain. feed [count]
            let count: u32 = std::env::args().nth(2).and_then(|n| n.parse().ok()).unwrap_or(40);
            let page = client.get_messages("48:notifications", count).await?;
            for m in &page {
                let Some(a) = m.properties.as_ref().and_then(|p| p.get("activity")) else { continue };
                let a: serde_json::Value = match a {
                    serde_json::Value::String(s) => serde_json::from_str::<serde_json::Value>(s).unwrap_or_default(),
                    v => v.clone(),
                };
                let g = |k: &str| a.get(k).map(|v| v.to_string()).unwrap_or_else(|| "-".into());
                if !g("sourceThreadId").contains("tacv2") && !g("sourceThreadId").contains("skype") { continue; }
                println!("{} | {} {} | thread={} msg={} chain={} | {}", m.id, g("activityType"), g("activitySubtype"), g("sourceThreadId"), g("sourceMessageId"), g("sourceReplyChainId"), g("messagePreview").chars().take(50).collect::<String>());
            }
        }
        "event-delete" => {
            let id = std::env::args().nth(2).context("event-delete <id>")?;
            client.delete_event(None, &id).await?;
            println!("deleted");
        }
        "reminders" => {
            let now = chrono::Utc::now();
            for r in client.reminder_view(now, now + chrono::Duration::hours(24)).await? {
                println!("{} | fires {} | starts {} | {}", r.subject, r.fire.with_timezone(&chrono::Local).format("%-I:%M %p"), r.start.with_timezone(&chrono::Local).format("%a %-I:%M %p"), r.location);
            }
        }
        "event-soon" => {
            // A private event of ours starting in three minutes, reminding
            // one minute before: for watching a reminder fire.
            let start = chrono::Local::now().naive_local() + chrono::Duration::minutes(3);
            let ev = teams_core::api::client::NewEvent {
                subject: "teams-client reminder test (delete me)".into(),
                start,
                end: start + chrono::Duration::minutes(15),
                time_zone: "America/Chicago".into(),
                all_day: false,
                required: Vec::new(),
                optional: Vec::new(),
                location: "Nowhere".into(),
                body_html: String::new(),
                online: false,
                show_as: "free".into(),
                reminder: Some(1),
                categories: Vec::new(),
                private: true,
                recurrence: None,
                response_requested: false,
                hide_attendees: false,
                allow_new_time_proposals: false,
                calendar_id: None,
            };
            let id = client.create_event(&ev).await?;
            println!("created {id}");
        }
        "event-roundtrip" => {
            // A short meeting of our own, days out and at night, made and
            // taken away again: proves the create works without leaving a
            // trace or inviting anyone.
            let start = (chrono::Local::now() + chrono::Duration::days(3)).date_naive().and_hms_opt(3, 0, 0).unwrap();
            let ev = teams_core::api::client::NewEvent {
                subject: "teams-client test (delete me)".into(),
                start,
                end: start + chrono::Duration::minutes(15),
                time_zone: "UTC".into(),
                all_day: false,
                required: Vec::new(),
                optional: Vec::new(),
                location: String::new(),
                body_html: String::new(),
                online: true,
                show_as: "busy".into(),
                reminder: Some(15),
                categories: Vec::new(),
                private: false,
                recurrence: None,
                response_requested: true,
                hide_attendees: false,
                allow_new_time_proposals: true,
                calendar_id: None,
            };
            let id = client.create_event(&ev).await?;
            println!("created {id}");
            let got = client.graph_event(&id).await?;
            println!("read back: {:?} online={} start={:?}", got.subject, got.is_online_meeting, got.start.as_ref().map(|s| s.date_time.clone()));
            client.delete_event(None, &id).await?;
            println!("deleted");
        }
        "uncolor-test" => {
            // A message with a forced colour, as the phone's Teams sends
            // pasted dark-app text, in the notes chat: for `uncolor` to be
            // tried on (`delete-own 48:notes "uncolor probe"` after).
            let conv = "48:notes";
            client.send_message_with(conv, "<p><span style=\"color:#f9f8fb\">uncolor probe</span> and plain words</p>", serde_json::json!({ "importance": "high" }), &[]).await?;
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            let msgs = client.get_messages(conv, 5).await?;
            let id = msgs.iter().filter(|m| m.content.as_deref().unwrap_or("").contains("uncolor probe")).map(|m| m.id.clone()).max_by_key(|id| id.parse::<i64>().unwrap_or(0)).context("the probe's message is not in the chat")?;
            // (With a reaction on it, to see an edit keep one.)
            client.set_reaction(conv, &id, "like", true).await?;
            println!("{id}");
        }
        "uncolor" => {
            // One message of ours with the colours its markup forces taken
            // out (`util::without_forced_colors`), sent back as an edit that
            // keeps everything else it had. Without `apply`, only what
            // would change is shown. Words are not printed: their shape is.
            use teams_core::util::{forced_colors, html_to_text, without_forced_colors};
            let conv = std::env::args().nth(2).context("uncolor <conv> <id> [apply]")?;
            let id = std::env::args().nth(3).context("uncolor <conv> <id> [apply]")?;
            let apply = std::env::args().nth(4).as_deref() == Some("apply");
            let shape = |html: &str| {
                let mut out = String::new();
                let mut rest = html;
                while let Some(open) = rest.find('<') {
                    let Some(close) = rest[open..].find('>').map(|i| open + i) else { break };
                    if open > 0 {
                        out.push_str(&format!("[{}]", rest[..open].chars().count()));
                    }
                    out.push_str(&rest[open..=close]);
                    rest = &rest[close + 1..];
                }
                out
            };
            let find = |msgs: Vec<teams_core::api::models::Message>| msgs.into_iter().find(|m| m.id == id);
            let msg = find(client.get_messages(&conv, 200).await?).context("that message is not among the chat's newest 200")?;
            anyhow::ensure!(msg.from.as_deref().is_some_and(|f| f.ends_with(&me)), "that message is not ours");
            let content = msg.content.clone().unwrap_or_default();
            let cleaned = without_forced_colors(&content);
            let held = msg.properties.as_ref().and_then(|p| p.as_object());
            let mut keys: Vec<&String> = held.map(|o| o.keys().collect()).unwrap_or_default();
            keys.sort();
            println!("type {:?}, colours {:?}, pictures {}, properties {keys:?}", msg.messagetype, forced_colors(&content), content.matches("<img").count());
            println!("before: {}\nafter:  {}", shape(&content), shape(&cleaned));
            anyhow::ensure!(html_to_text(&content) == html_to_text(&cleaned), "the words would change: nothing sent");
            if cleaned == content {
                println!("nothing to take out");
                return Ok(());
            }
            if !apply {
                return Ok(());
            }
            client.remove_forced_colors(&conv, &id).await?;
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            let now = find(client.get_messages(&conv, 200).await?).context("the message is not there after the edit")?;
            let now_content = now.content.clone().unwrap_or_default();
            let mut now_keys: Vec<String> = now.properties.as_ref().and_then(|p| p.as_object()).map(|o| o.keys().cloned().collect()).unwrap_or_default();
            now_keys.sort();
            let reactions = |p: Option<&serde_json::Value>| p.and_then(|p| p.get("emotions")).and_then(|e| e.as_array()).map_or(0, |kinds| kinds.iter().filter_map(|k| k.get("users").and_then(|u| u.as_array())).map(Vec::len).sum::<usize>());
            println!(
                "edited. colours now {:?}, words the same: {}, reactions {} then, {} now, properties {now_keys:?}",
                forced_colors(&now_content),
                html_to_text(&now_content) == html_to_text(&content),
                reactions(msg.properties.as_ref()),
                reactions(now.properties.as_ref())
            );
        }
        "note-text" | "note-html" => {
            // A message to the notes chat, for a look at how a client
            // draws it (the official one says how it draws what we send):
            // `note-text`, a file of the box's text (as typed: `> ` lines,
            // lists, marks) made the send's markup; `note-html`, a file of
            // markup as it is. A test account (`PROBE_ACCOUNT` names it,
            // as for call-probe) may name another chat of its own, among
            // the test accounts. Prints the id; `note-delete <id> [chat]`
            // takes it out again.
            let path = std::env::args().nth(2).context("note-text|note-html <file> [chat, for a test account]")?;
            let conv = test_chat(std::env::args().nth(3), &my_name)?;
            let file = std::fs::read_to_string(&path).with_context(|| format!("reading {path}"))?;
            let html = if what == "note-text" { teams_core::util::compose_html(file.trim()) } else { file.trim().to_owned() };
            let before: std::collections::HashSet<String> = client.get_messages(&conv, 5).await.unwrap_or_default().into_iter().map(|m| m.id).collect();
            // (A fourth word: a file of the properties to send with it.)
            let properties = match std::env::args().nth(4) {
                Some(path) => serde_json::from_str(&std::fs::read_to_string(&path).with_context(|| format!("reading {path}"))?).context("the properties are not JSON")?,
                None => serde_json::json!({}),
            };
            // (`NOTE_PICTURE` names a picture to upload for the chat: its
            // object's id takes the place of every `{id}` in the markup,
            // to see how a client draws a picture where the markup has it.)
            let (html, pictures) = match std::env::var("NOTE_PICTURE") {
                Ok(picture) => {
                    let bytes = std::fs::read(&picture).with_context(|| format!("reading {picture}"))?;
                    let id = client.upload_image(&conv, "image.png", bytes).await?;
                    (html.replace("{id}", &id), vec![id])
                }
                Err(_) => (html, Vec::new()),
            };
            client.send_message_with(&conv, &html, properties, &pictures).await?;
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            let sent = client.get_messages(&conv, 5).await?.into_iter().filter(|m| !before.contains(&m.id)).max_by_key(|m| m.id.parse::<i64>().unwrap_or(0)).context("the message was not found after posting")?;
            println!("posted {} ({} bytes of markup)\nproperties held: {}", sent.id, html.len(), sent.properties.as_ref().map(|p| p.to_string()).unwrap_or_default());
        }
        "note-delete" => {
            let id = std::env::args().nth(2).context("note-delete <message id> [chat, for a test account]")?;
            let conv = test_chat(std::env::args().nth(3), &my_name)?;
            client.delete_message(&conv, &id).await?;
            println!("deleted {id}");
        }
        "delete-own" => {
            // Delete our newest message in a chat whose content contains a
            // substring (a test message sent to the wrong place).
            let conv = std::env::args().nth(2).context("need <conv>")?;
            let needle = std::env::args().nth(3).context("need <needle>")?;
            let msgs = client.get_messages(&conv, 20).await?;
            let mine = msgs
                .iter()
                .filter(|m| m.from.as_deref().is_some_and(|f| f.ends_with(&me)))
                .filter(|m| m.content.as_deref().unwrap_or("").contains(&needle))
                .max_by_key(|m| m.id.parse::<i64>().unwrap_or(0))
                .context("no such message of ours")?;
            println!("deleting {} {:?}: {}", mine.id, mine.messagetype, mine.content.as_deref().unwrap_or(""));
            client.delete_message(&conv, &mine.id).await?;
            println!("deleted");
        }
        "html" => {
            // Raw content of the newest messages in a chat that mention a substring.
            let conv = std::env::args().nth(2).unwrap_or_else(|| "48:notes".into());
            let needle = std::env::args().nth(3).unwrap_or_default();
            let msgs = client.get_messages(&conv, 50).await?;
            for m in msgs.iter().filter(|m| m.content.as_deref().unwrap_or("").contains(&needle)) {
                println!("--- {} {:?}\n{}", m.id, m.messagetype, m.content.as_deref().unwrap_or(""));
                if let Some(p) = &m.properties { println!("props keys: {:?}", p.as_object().map(|o| o.keys().cloned().collect::<Vec<_>>())); }
            }
        }
        "file-thumb" => {
            // The files of the newest message in a chat mentioning a substring:
            // each one's drive item and OneDrive thumbnail (saved to /tmp).
            let conv = std::env::args().nth(2).unwrap_or_else(|| "48:notes".into());
            let needle = std::env::args().nth(3).unwrap_or_default();
            let msgs = client.get_messages(&conv, 50).await?;
            let msg = msgs
                .iter()
                .find(|m| m.properties.as_ref().and_then(|p| p.get("files")).and_then(|f| f.as_str()).is_some_and(|f| f.contains(&needle)))
                .context("no message with such a file")?;
            for (n, card) in teams_core::util::parse_file_cards(msg.properties.as_ref()).iter().enumerate() {
                println!("file {}: {} ({}) {}", n, card.name, card.ext, card.url);
                let (drive, item, info) = client.share_link_item(&card.url).await?;
                println!("   drive {drive} item {item} size {} download url {}…", info.size, &info.download_url[..info.download_url.len().min(70)]);
                match client.share_item_thumbnail(&card.url).await? {
                    Some(bytes) => {
                        let path = format!("/tmp/probe-thumb-{n}.jpg");
                        std::fs::write(&path, &bytes)?;
                        println!("   thumbnail: {} bytes -> {path}", bytes.len());
                    }
                    None => println!("   no thumbnail"),
                }
            }
        }
        "post-timing" => {
            // How long the requests around a channel post take, none of
            // them a write: `post-timing <channel id> <team id> [url…]`,
            // the posts view (what a refresh waits for) three times, then
            // each URL's preview lookup (what a send with a link waits for).
            let channel = std::env::args().nth(2).context("channel id")?;
            let team = std::env::args().nth(3).context("team id")?;
            for _ in 0..3 {
                let at = std::time::Instant::now();
                let page = client.get_channel_posts(&channel, &team).await?;
                println!("posts view: {} posts in {:.0?}", page.posts.len(), at.elapsed());
            }
            for (n, url) in std::env::args().skip(4).enumerate() {
                let at = std::time::Instant::now();
                let found = client.url_info(&url).await;
                println!("preview lookup {n}: {} in {:.0?}", match &found { Ok((title, ..)) if title.is_empty() => "no title".to_string(), Ok(_) => "a title".to_string(), Err(e) => format!("failed ({e:#})").chars().take(120).collect() }, at.elapsed());
            }
        }
        "posts" => {
            // Which posts queries a channel accepts: `posts <channel id> <team id>`.
            let channel = std::env::args().nth(2).context("channel id")?;
            let team = std::env::args().nth(3).context("team id")?;
            for query in ["modality=conversational", "threadedPostsOnly=true", "threadedPostsOnly=true&includeRcMetadata=true", ""] {
                let (status, text) = client.channel_posts_raw(&channel, &team, query).await?;
                let v = serde_json::from_str::<serde_json::Value>(&text).ok();
                let posts = v.as_ref().and_then(|v| v.get("posts").and_then(|p| p.as_array()).cloned()).unwrap_or_default();
                let with_replies = posts.iter().filter(|p| p.get("replies").and_then(|r| r.get("messages").or(r.get("replyChain")).and_then(|m| m.as_array())).is_some_and(|a| !a.is_empty())).count();
                let first_keys = posts.first().and_then(|p| p.as_object()).map(|o| o.keys().cloned().collect::<Vec<_>>());
                let reply_keys = posts.iter().find_map(|p| p.get("replies").and_then(|r| r.as_object()).map(|o| o.keys().cloned().collect::<Vec<_>>()));
                println!("{query:50} -> {status} posts={} with_replies={with_replies} {}", posts.len(), if status >= 300 { text.chars().take(200).collect::<String>() } else { String::new() });
                if status < 300 { println!("   post keys {first_keys:?}\n   replies keys {reply_keys:?}"); }
            }
        }
        "drive-probe" => {
            // My OneDrive, then a small upload into the chat files folder, an
            // organisation view link on it, and its deletion.
            let (drive, site) = client.my_drive().await?;
            println!("drive {drive}\nsite {site}");
            let up = client.upload_chat_file("teams-client probe.txt", b"probe from the native client; safe to delete".to_vec(), None).await?;
            println!("uploaded {up:?}");
            let (link, share_id) = client.create_org_link(&up.id).await?;
            println!("link {link}\nshare id {share_id}");
            client.delete_drive_item(&up.id).await?;
            println!("deleted");
        }
        "share-item" => {
            // Resolve a recording card's Play link to its OneDrive item and
            // fetch its transcript (saved to /tmp); read-only.
            let link = std::env::args().nth(2).context("share link")?;
            let (drive, item, info) = client.share_link_item(&link).await?;
            println!("drive {drive}\nitem {item}\nname {} size {} download url len {}", info.name, info.size, info.download_url.len());
            let host = link.strip_prefix("https://").and_then(|u| u.split('/').next()).unwrap_or("").to_string();
            let tracks = client.drive_item_transcripts(&host, &drive, &item).await?;
            for t in &tracks { println!("transcript: {} {} {:?}", t.id, t.display_name, t.language); }
            if let Some(t) = tracks.first() {
                let vtt = client.transcript_vtt(&host, &drive, &item, &t.id).await?;
                std::fs::write("/tmp/probe-transcript.vtt", &vtt)?;
                println!("vtt: {} bytes, first cue: {:?}", vtt.len(), vtt.lines().nth(2));
            }
            let path = std::path::Path::new("/tmp/probe-video.bin");
            let n = client.download_to_file(&info.download_url, path).await?;
            println!("downloaded {n} bytes to {}", path.display());
            let head = reqwest::Client::new().head(&info.download_url).send().await?;
            println!("download HEAD: {} content-length {:?} type {:?}", head.status(), head.headers().get("content-length").map(|v| v.to_str().unwrap_or("")), head.headers().get("content-type").map(|v| v.to_str().unwrap_or("")));
        }
        "forward-note" => {
            // What the service makes of a forward sent with a message of
            // its own: a message of the probe's, forwarded within the notes
            // chat with a note, read back as the service holds it. Writes
            // to the notes chat only, and deletes both unless told `keep`.
            let conv = "48:notes";
            client.send_message(conv, "<p>probe forward note: the message forwarded</p>").await?;
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            let msgs = client.get_messages(conv, 5).await?;
            let source = msgs.iter().filter(|m| m.content.as_deref().unwrap_or("").contains("probe forward note: the message forwarded")).max_by_key(|m| m.id.parse::<i64>().unwrap_or(0)).context("the probe's message is not in the chat")?.id.clone();
            client.forward_messages(conv, std::slice::from_ref(&source), &[conv.to_string()], "<p>probe forward note: <b>the note</b></p>", &serde_json::json!("[]")).await?;
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            let msgs = client.get_messages(conv, 5).await?;
            let forward = msgs.iter().filter(|m| m.forward_context().is_some()).max_by_key(|m| m.id.parse::<i64>().unwrap_or(0)).context("the forward is not in the chat")?;
            println!("held: {}", forward.content.as_deref().unwrap_or(""));
            if std::env::args().nth(2).as_deref() == Some("keep") {
                println!("kept {source} and {}", forward.id);
                return Ok(());
            }
            client.delete_message(conv, &forward.id).await?;
            client.delete_message(conv, &source).await?;
            println!("deleted {source} and {}", forward.id);
        }
        "forwarded" => {
            // The raw originalMessageContext of forwarded messages in a chat.
            let conv = std::env::args().nth(2).unwrap_or_else(|| "48:notes".into());
            let msgs = client.get_messages(&conv, 50).await?;
            for m in msgs.iter().filter(|m| m.properties.as_ref().is_some_and(|p| p.get("originalMessageContext").is_some())) {
                println!("{} {}", m.id, m.properties.as_ref().and_then(|p| p.get("originalMessageContext")).map(|c| c.to_string()).unwrap_or_default());
            }
        }
        "updates-raw" => {
            let text = client.list_updates_raw().await?;
            std::fs::write("/tmp/updates-raw.json", &text)?;
            println!("raw payload written to /tmp/updates-raw.json");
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
        "team" => {
            // Raw shape of one team in /updates (channels, private channels…).
            let name = std::env::args().nth(2).unwrap_or_else(|| "Ask Larkspur".into());
            let text = client.list_updates_raw().await?;
            let v: serde_json::Value = serde_json::from_str(&text)?;
            println!("top-level keys: {:?}", v.as_object().map(|o| o.keys().cloned().collect::<Vec<_>>()));
            let teams = v.get("teams").and_then(|t| t.as_array()).cloned().unwrap_or_default();
            for t in &teams {
                if t.get("displayName").and_then(|n| n.as_str()) != Some(name.as_str()) {
                    continue;
                }
                let o = t.as_object().unwrap();
                println!("team keys: {:?}", o.keys().cloned().collect::<Vec<_>>());
                for key in ["channels", "availableChannels", "privateChannels", "sharedChannels"] {
                    if let Some(arr) = o.get(key).and_then(|c| c.as_array()) {
                        println!("{key}: {}", arr.len());
                        for c in arr {
                            let co = c.as_object().unwrap();
                            println!("  {} | {:?} | type={:?} private={:?} deleted={:?} membership={:?}",
                                co.get("id").and_then(|x| x.as_str()).unwrap_or("?"),
                                co.get("displayName").and_then(|x| x.as_str()),
                                co.get("channelType").or(co.get("type")),
                                co.get("isPrivate").or(co.get("isPrivateChannel")),
                                co.get("isDeleted"),
                                co.get("membershipType").or(co.get("isMember")).or(co.get("isFavorite")));
                        }
                    }
                }
            }
            // Channels listed at the top level: every channel we're a member
            // of, private ones included, keyed to their team by parentTeamId.
            let team_id = teams
                .iter()
                .find(|t| t.get("displayName").and_then(|n| n.as_str()) == Some(name.as_str()))
                .and_then(|t| t.get("id").and_then(|i| i.as_str()))
                .map(|s| s.to_string());
            if let Some(ch) = v.get("channels").and_then(|c| c.as_array()) {
                println!("top-level channels: {} (this team's below)", ch.len());
                for c in ch {
                    let o = c.as_object().unwrap();
                    if o.get("parentTeamId").and_then(|p| p.as_str()) != team_id.as_deref() {
                        continue;
                    }
                    println!(
                        "  {} | {:?} | channelType={:?} isMember={:?} isShared={:?} isDeleted={:?} threadType={:?}",
                        o.get("id").and_then(|x| x.as_str()).unwrap_or("?"),
                        o.get("displayName").and_then(|x| x.as_str()),
                        o.get("channelType"),
                        o.get("isMember"),
                        o.get("isShared"),
                        o.get("isDeleted"),
                        o.get("threadType")
                    );
                    if o.get("channelType").and_then(|x| x.as_i64()).unwrap_or(0) != 0 {
                        let id = o.get("id").and_then(|x| x.as_str()).unwrap_or("");
                        match client.get_messages_page(id, 5).await {
                            Ok(page) => println!("    chatsvc messages: {} (backward={})", page.messages.len(), page.backward_link.is_some()),
                            Err(e) => println!("    chatsvc messages failed: {e:#}"),
                        }
                    }
                }
            }
        }
        other => println!("unknown probe {other}"),
    }
    Ok(())
}

fn urlencoding_probe(s: &str) -> String {
    s.replace(':', "%3A").replace('@', "%40")
}
