//! The MCP server's side in this copy, offline over the synthetic
//! fixtures: an agent asking to be let in waits on the card at the top of
//! the window (over the settings page too), Allow and Deny answering the
//! first of those waiting; the questions about the window's state are
//! answered from its sidebar as the GPUI app answers them; where an
//! observer may serve; and a test copy's server, on a port and store of
//! its own, signing an agent in through its own OAuth flow (the card's
//! Allow pressed) and answering list_chats over HTTP from the window.

use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine as _;
use rune::{Key, Mods, Runtime};
use sha2::Digest as _;
use teams_core::api::TeamsClient;
use teams_core::auth::{Session, TokenManager};
use teams_mcp::{AppQuery, ApprovalRequest, Place};
use teams_rune::testing::{self, DESIGN_REVIEW, NOTES, element, find_label, press, settle, tap};
use teams_rune::Teams;
use tokio::sync::oneshot;

/// The text drawn inside the element keyed `key`, in order.
fn texts_in(rt: &Runtime<Teams>, key: &str) -> Vec<String> {
    let path = element(rt, key).path;
    rt.elements().into_iter().filter(|e| e.path.starts_with(&format!("{path}/"))).filter_map(|e| e.text).collect()
}

fn asking(name: &str) -> (ApprovalRequest, oneshot::Receiver<bool>) {
    let (reply, answer) = oneshot::channel();
    (ApprovalRequest { client_name: name.to_owned(), reply }, answer)
}

#[test]
fn approval_needs_a_fresh_delay_after_focus_returns() {
    let mut rt = testing::runtime(testing::notes());
    let (request, mut answer) = asking("Larkspur assistant");
    rt.update(move |s, _| {
        s.on_mcp_approval(request);
    });
    testing::at_rest(&mut rt, 0.6);
    rt.update(|s, _| s.on_focus(true));
    tap(&mut rt, "mcp-allow");
    assert!(answer.try_recv().is_err());
    testing::at_rest(&mut rt, 0.6);
    rt.update(|s, _| {
        s.on_focus(false);
        s.on_focus(true);
    });
    tap(&mut rt, "mcp-allow");
    assert!(answer.try_recv().is_err());
    testing::at_rest(&mut rt, 0.6);
    tap(&mut rt, "mcp-allow");
    assert_eq!(answer.try_recv(), Ok(true));
}

#[test]
fn the_card_asks_of_the_first_agent_waiting_and_its_buttons_answer() {
    let mut rt = testing::runtime(testing::notes());
    assert!(rt.find("mcp-approval").is_none());
    let (first, mut first_answer) = asking("Fixture Agent");
    let (second, mut second_answer) = asking("Second Fixture Agent");
    rt.update(move |s, _| {
        s.on_focus(true);
        s.on_mcp_approval(first);
        s.on_mcp_approval(second);
    });
    rt.frame(1.0 / 60.0);
    let words = texts_in(&rt, "mcp-approval");
    assert_eq!(words[0], "An agent wants in · 1 more waiting");
    assert_eq!(element(&rt, "unverified-copy").text.as_deref(), Some("Fixture Agent"));
    assert!(words.iter().any(|w| w == "Agent name · Unverified"));
    tap(&mut rt, "mcp-allow");
    assert!(first_answer.try_recv().is_err());
    testing::at_rest(&mut rt, 0.5);
    for capability in ["files and recordings", "write drafts", "move or delete mail", "manage inbox rules", "cannot send messages"] {
        assert!(words.iter().any(|w| w.contains(capability)), "{words:?}");
    }

    tap(&mut rt, "mcp-allow");
    rt.frame(1.0 / 60.0);
    assert_eq!(first_answer.try_recv(), Ok(true));
    assert_eq!(texts_in(&rt, "mcp-approval")[0], "An agent wants in");
    assert_eq!(element(&rt, "unverified-copy").text.as_deref(), Some("Second Fixture Agent"));
    tap(&mut rt, "mcp-allow");
    assert!(second_answer.try_recv().is_err(), "a double click must not approve the next request");

    // Over the settings page, as over the window.
    rt.update(|s, _| s.open_settings());
    settle(&mut rt);
    tap(&mut rt, "mcp-deny");
    settle(&mut rt);
    assert_eq!(second_answer.try_recv(), Ok(false));
    assert!(rt.find("mcp-approval").is_none(), "nobody waits");
    assert!(rt.state.settings_open(), "answering it leaves the page as it was");
}

#[test]
fn keyboard_review_starts_on_deny_and_resets_between_agents() {
    let mut rt = testing::runtime(testing::notes());
    let (first, mut one) = asking("First agent");
    let (second, mut two) = asking("Second agent");
    rt.update(move |s, _| {
        s.on_focus(true);
        s.on_mcp_approval(first);
        s.on_mcp_approval(second);
    });
    settle(&mut rt);
    rt.update(|_, tx| tx.focus("mcp-review", true));
    settle(&mut rt);
    assert!(element(&rt, "mcp-review").focused);
    testing::at_rest(&mut rt, 0.6);
    press(&mut rt, Key::Enter, Mods::default());
    settle(&mut rt);
    assert!(element(&rt, "deny").focused);
    assert!(one.try_recv().is_err());
    press(&mut rt, Key::Tab, Mods::default());
    settle(&mut rt);
    assert!(element(&rt, "approve").focused);
    press(&mut rt, Key::Text(" ".into()), Mods::default());
    settle(&mut rt);
    assert_eq!(one.try_recv(), Ok(true));
    assert!(!element(&rt, "mcp-allow").focusable && two.try_recv().is_err());
    tap(&mut rt, "mcp-review");
    settle(&mut rt);
    press(&mut rt, Key::Escape, Mods::default());
    settle(&mut rt);
    assert_eq!(two.try_recv(), Ok(false));
}

#[test]
fn tab_and_typing_cannot_answer_without_explicit_review() {
    let mut rt = testing::runtime(testing::notes());
    rt.update(|s, _| s.on_focus(true));
    let (request, mut answer) = asking("Fixture Agent");
    rt.update(move |s, _| {
        s.on_mcp_approval(request);
    });
    settle(&mut rt);
    for key in ["mcp-allow", "mcp-deny"] {
        let button = element(&rt, key);
        assert!(!button.focusable && !button.focused, "{key} out of the keyboard's reach");
    }
    assert!(find_label(&rt, "button", "Allow").is_some_and(|b| b.key.as_deref() == Some("mcp-allow")), "Allow says what it does");

    testing::at_rest(&mut rt, 0.5);
    // Return and Space where the keyboard is: no answer.
    for key in [Key::Enter, Key::Text(" ".into())] {
        press(&mut rt, key, Mods::default());
        settle(&mut rt);
    }
    assert!(answer.try_recv().is_err(), "the keyboard answered nothing");
    // Tab round the whole window, and back: never on Allow.
    let shift = Mods { shift: true, ..Mods::default() };
    for mods in [Mods::default(), shift] {
        for _ in 0..80 {
            press(&mut rt, Key::Tab, mods);
            assert!(!element(&rt, "mcp-allow").focused && !element(&rt, "mcp-deny").focused, "Tab reached the card's buttons");
        }
    }
    assert!(rt.find("mcp-approval").is_some() && answer.try_recv().is_err(), "still asking");

    tap(&mut rt, "mcp-allow");
    settle(&mut rt);
    assert_eq!(answer.try_recv(), Ok(true), "the pointer's press answers");
}

#[test]
fn the_window_answers_from_its_sidebar_as_the_gpui_app_does() {
    let mut s = testing::notes();
    // Muted here, for good: the agent is told it is muted.
    s.m.write().prefs.mutes.insert(DESIGN_REVIEW.to_owned(), None);
    let (reply, mut chats) = oneshot::channel();
    s.answer_mcp(AppQuery::ListChats { account: None, reply });
    let chats = chats.try_recv().expect("answered at once");
    let order: Vec<&str> = chats.iter().map(|c| c.id.as_str()).collect();
    let model = s.m.read();
    let sidebar: Vec<&str> = model.sidebar.folders.iter().flat_map(|f| &f.chats).chain(&model.sidebar.recent).map(|c| c.id.as_str()).collect();
    assert_eq!(order, sidebar, "the sections' chats, then Recent");
    let review = chats.iter().find(|c| c.id == DESIGN_REVIEW).expect("listed");
    assert!(review.muted && review.kind == "chat");
    assert!(chats.iter().any(|c| c.kind == "meeting"));

    let (reply, mut teams) = oneshot::channel();
    s.answer_mcp(AppQuery::ListTeams { account: None, reply });
    let teams = teams.try_recv().expect("answered at once");
    assert_eq!(teams.len(), s.m.read().sidebar.teams.len());
    assert!(teams.iter().flat_map(|t| &t.channels).all(|c| c.kind == "channel"));
    let (reply, mut group) = oneshot::channel();
    s.answer_mcp(AppQuery::ChannelGroup { account: None, channel_id: NOTES.to_owned(), reply });
    assert_eq!(group.try_recv(), Ok(None), "the notes chat is no channel");
}

fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> {
    let pairs: Vec<(String, String)> = pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    move |name| pairs.iter().find(|(k, _)| k == name).map(|(_, v)| OsString::from(v))
}

#[test]
fn an_observer_serves_only_as_a_test_copy() {
    let users = Path::new("/home/fx/.local/share/teams-client/mcp-auth.json");
    assert!(teams_rune::mcp::place(false, env(&[]), users).is_err(), "the default: an observer doesn't serve");
    assert!(teams_rune::mcp::place(false, env(&[("TEAMS_MCP_PORT", "47325")]), users).is_err(), "a port alone isn't enough");
    assert!(teams_rune::mcp::place(false, env(&[("TEAMS_MCP_STORE", "/tmp/fx.json")]), users).is_err(), "nor a store alone");
    let own = teams_rune::mcp::place(false, env(&[("TEAMS_MCP_PORT", "47325"), ("TEAMS_MCP_STORE", "/tmp/fx.json")]), users);
    assert_eq!(own, Ok(Place { port: 47325, store: "/tmp/fx.json".into() }));
}

/// An HTTP/1.1 answer.
struct Reply {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

impl Reply {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    fn json(&self) -> serde_json::Value {
        serde_json::from_str(&self.body).unwrap_or_else(|e| panic!("not JSON ({e}): {}", self.body))
    }
}

/// One request to the server on `port`. A streamed (chunked) body is read
/// until `done` says it holds what was waited for, or it ends.
fn request(port: u16, head: &str, headers: &[(&str, &str)], body: &str, done: impl Fn(&str) -> bool) -> Reply {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("the server owns its port before returning");
    stream.set_read_timeout(Some(Duration::from_secs(20))).expect("a timeout");
    let mut out = format!("{head} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\nContent-Length: {}\r\n", body.len());
    for (k, v) in headers {
        out.push_str(&format!("{k}: {v}\r\n"));
    }
    out.push_str("\r\n");
    out.push_str(body);
    stream.write_all(out.as_bytes()).expect("sent");
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).expect("a status line");
    let status = line.split_whitespace().nth(1).and_then(|s| s.parse().ok()).expect("a status");
    let mut headers = Vec::new();
    loop {
        line.clear();
        reader.read_line(&mut line).expect("a header");
        let l = line.trim_end();
        if l.is_empty() {
            break;
        }
        if let Some((k, v)) = l.split_once(':') {
            headers.push((k.trim().to_owned(), v.trim().to_owned()));
        }
    }
    let find = |name: &str| headers.iter().find(|(k, _): &&(String, String)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone());
    let mut body = Vec::new();
    if find("transfer-encoding").is_some_and(|v| v.eq_ignore_ascii_case("chunked")) {
        loop {
            line.clear();
            if reader.read_line(&mut line).expect("a chunk's size") == 0 {
                break;
            }
            let size = usize::from_str_radix(line.trim(), 16).expect("a chunk's size in hex");
            if size == 0 {
                break;
            }
            let mut chunk = vec![0; size + 2];
            reader.read_exact(&mut chunk).expect("a chunk");
            body.extend_from_slice(&chunk[..size]);
            if done(&String::from_utf8_lossy(&body)) {
                break;
            }
        }
    } else if let Some(length) = find("content-length").and_then(|v| v.parse::<usize>().ok()) {
        body.resize(length, 0);
        reader.read_exact(&mut body).expect("the body");
    } else {
        reader.read_to_end(&mut body).expect("the body");
    }
    Reply { status, headers, body: String::from_utf8_lossy(&body).into_owned() }
}

/// The JSON-RPC message with `id` among a server-sent event stream's (or
/// a JSON body's) data.
fn rpc_answer(body: &str, id: u64) -> Option<serde_json::Value> {
    let answers = |v: serde_json::Value| (v.get("id").and_then(|i| i.as_u64()) == Some(id)).then_some(v);
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(body) {
        return answers(v);
    }
    body.lines().filter_map(|l| l.strip_prefix("data:")).filter_map(|d| serde_json::from_str(d.trim()).ok()).find_map(answers)
}

/// An agent's whole sign-in and one tool call, as a client does it:
/// register, authorize (held until the card is answered), redeem the code
/// with its PKCE verifier, then initialize and call list_chats with the
/// token. Returns the tool's text.
fn agent(port: u16) -> String {
    let redirect = "http://127.0.0.1:1/callback";
    let registration = serde_json::json!({ "client_name": "Fixture Agent", "redirect_uris": [redirect] }).to_string();
    let reply = request(port, "POST /register", &[("Content-Type", "application/json")], &registration, |_| false);
    assert_eq!(reply.status, 201, "{}", reply.body);
    let client_id = reply.json()["client_id"].as_str().expect("a client id").to_owned();

    let verifier = "fixture-verifier-that-is-long-enough-for-pkce-0123456789";
    let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(sha2::Sha256::digest(verifier.as_bytes()));
    let query = format!("response_type=code&client_id={client_id}&redirect_uri={redirect}&code_challenge={challenge}&code_challenge_method=S256&state=fx");
    let reply = request(port, &format!("GET /authorize?{query}"), &[], "", |_| false);
    assert_eq!(reply.status, 302);
    // Back to the redirect, its query of URL-safe values.
    let location = reply.header("location").expect("redirected back");
    let (back, query) = location.split_once('?').expect("a query");
    assert_eq!(back, redirect);
    let pairs: Vec<(String, String)> = query.split('&').filter_map(|p| p.split_once('=')).map(|(k, v)| (k.to_owned(), v.to_owned())).collect();
    assert!(pairs.contains(&("state".into(), "fx".into())), "{pairs:?}");
    let code = pairs.iter().find(|(k, _)| k == "code").map(|(_, v)| v.clone()).unwrap_or_else(|| panic!("no code: {pairs:?}"));

    let form = format!("grant_type=authorization_code&code={code}&code_verifier={verifier}&client_id={client_id}&redirect_uri={redirect}");
    let reply = request(port, "POST /token", &[("Content-Type", "application/x-www-form-urlencoded")], &form, |_| false);
    assert_eq!(reply.status, 200, "{}", reply.body);
    let token = reply.json()["access_token"].as_str().expect("a token").to_owned();
    let bearer = format!("Bearer {token}");

    let refused = request(port, "POST /mcp", &[("Content-Type", "application/json"), ("Accept", "application/json, text/event-stream")], "{}", |_| false);
    assert_eq!(refused.status, 401, "no token, no tools");

    let mcp = [("Content-Type", "application/json"), ("Accept", "application/json, text/event-stream"), ("Authorization", bearer.as_str())];
    let init = serde_json::json!({
        "jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "fixture-agent", "version": "0" } },
    });
    let reply = request(port, "POST /mcp", &mcp, &init.to_string(), |b| rpc_answer(b, 1).is_some());
    assert_eq!(reply.status, 200, "{}", reply.body);
    assert!(rpc_answer(&reply.body, 1).is_some_and(|v| v.get("result").is_some()), "{}", reply.body);
    let session = reply.header("mcp-session-id").map(str::to_owned);
    let mut headers = mcp.to_vec();
    if let Some(session) = &session {
        headers.push(("Mcp-Session-Id", session.as_str()));
    }
    let initialized = serde_json::json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
    let reply = request(port, "POST /mcp", &headers, &initialized.to_string(), |_| false);
    assert!(reply.status == 202 || reply.status == 200, "{} {}", reply.status, reply.body);

    let call = serde_json::json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "list_chats", "arguments": { "limit": 100 } } });
    let reply = request(port, "POST /mcp", &headers, &call.to_string(), |b| rpc_answer(b, 2).is_some());
    let answer = rpc_answer(&reply.body, 2).unwrap_or_else(|| panic!("no answer: {} {}", reply.status, reply.body));
    answer["result"]["content"][0]["text"].as_str().unwrap_or_else(|| panic!("no text: {answer}")).to_owned()
}

#[test]
fn a_test_copys_server_signs_an_agent_in_through_the_card_and_answers_list_chats_over_http() {
    let dir = std::env::temp_dir().join(format!("teams-rune-mcp-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a scratch directory");
    let store = dir.join("mcp-auth.json");

    let tokio = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().expect("a runtime");
    // A client that is never asked anything here: list_chats is the
    // window's to answer.
    let session = Session { refresh_token: "fixture".into(), tenant_id: "fixture".into(), user_id: "fx-me".into(), display_name: None, email: None, org_name: None };
    let client = Arc::new(TeamsClient::new_observer(Arc::new(TokenManager::ephemeral(session))));
    let (queries, mut asked) = tokio::sync::mpsc::unbounded_channel::<AppQuery>();
    let (approvals, mut waiting) = tokio::sync::mpsc::unbounded_channel::<ApprovalRequest>();
    let serve = |port| teams_mcp::serve_at(Place { port, store: store.clone() }, tokio.handle(), client.clone(), queries.clone(), approvals.clone(), None);
    let server = serve(0).expect("listen on an ephemeral loopback port");
    let port = server.port;
    assert!(matches!(serve(port), Err(e) if e.kind() == std::io::ErrorKind::AddrInUse));

    let mut rt = testing::runtime(testing::notes());
    rt.update(|s, _| s.on_focus(true));
    let agent = std::thread::spawn(move || agent(port));
    let started = Instant::now();
    let mut card_answered = false;
    while !agent.is_finished() {
        assert!(started.elapsed() < Duration::from_secs(60), "the agent never finished");
        // What the window's own channels hand it, here by hand: the card
        // for an agent asking, and the questions to answer.
        while let Ok(request) = waiting.try_recv() {
            rt.update(move |s, _| {
                s.on_mcp_approval(request);
            });
            settle(&mut rt);
            testing::at_rest(&mut rt, 0.5);
            tap(&mut rt, "mcp-allow");
            card_answered = true;
        }
        while let Ok(query) = asked.try_recv() {
            rt.state.answer_mcp(query);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let text = agent.join().unwrap_or_else(|_| panic!("the agent's flow failed"));
    assert!(card_answered, "the sign-in waited on the card");
    let chats: serde_json::Value = serde_json::from_str(&text).expect("the chats as JSON");
    let ids: Vec<&str> = chats.as_array().expect("a list").iter().filter_map(|c| c["id"].as_str()).collect();
    let model = rt.state.m.read();
    let sidebar: Vec<&str> = model.sidebar.folders.iter().flat_map(|f| &f.chats).chain(&model.sidebar.recent).map(|c| c.id.as_str()).collect();
    assert_eq!(ids, sidebar, "the window's sidebar, as list_chats tells it");
    assert_eq!(ids.first(), Some(&DESIGN_REVIEW));

    // The agent is kept in the test copy's own store, by its token's hash.
    let kept = std::fs::read_to_string(&store).expect("the test copy's store");
    assert!(kept.contains("Fixture Agent") && kept.contains("token_hash"));
    drop(model);
    rt.state.svc.mcp.server = Some(Ok(server));
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    rt.update(|s, _| {
        s.open_settings_at(teams_rune::SettingsPage::Agents);
        s.ui.settings.agents = teams_rune::Agents::Listed(Vec::new());
    });
    settle(&mut rt);
    let address = format!("http://127.0.0.1:{port}/mcp");
    assert!(texts_in(&rt, "row-mcp-address").contains(&address));
    assert_eq!(element(&rt, "mcp-listening").role, "status");
    assert_eq!(texts_in(&rt, "mcp-listening"), ["Listening"]);
    tap(&mut rt, "mcp-address-copy");
    assert_eq!(clipboard.text().as_deref(), Some(&address));
    assert!(rt.state.m.read().prefs.mcp_server, "Copy isn't the row's switch");
    let steps = texts_in(&rt, "agents-none").join("\n");
    assert!(steps.contains("1. Add the address") && steps.contains("\n2. Connect from the agent"), "{steps}");
    rt.state.stop_mcp();
    let _cleanup = std::fs::remove_dir_all(&dir);
}

#[test]
fn streamer_mode_hides_the_requester_and_prevents_blind_approval() {
    let mut rt = testing::runtime(testing::notes());
    let (request, mut answer) = asking("Larkspur assistant");
    rt.update(move |s, _| {
        s.on_focus(true);
        s.m.write().prefs.streamer_mode = true;
        s.on_mcp_approval(request);
    });
    settle(&mut rt);
    assert!(texts_in(&rt, "mcp-approval").iter().all(|line| !line.contains("Larkspur assistant")));
    assert!(rt.accessibility_tree().nodes.iter().all(|(_, n)| !n.label().unwrap_or_default().contains("Larkspur assistant")));
    tap(&mut rt, "mcp-allow");
    assert!(answer.try_recv().is_err());
    tap(&mut rt, "mcp-deny");
    assert_eq!(answer.try_recv(), Ok(false));
}
