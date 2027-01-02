//! Where the streamer, desktop and MCP, calls and recordings lanes meet,
//! offline over the synthetic fixtures: streamer mode scrambles and blurs
//! the people a call draws (its tiles, the people panel, a ring's caller,
//! a share's line) and a recording's speakers, while the MCP server's
//! answers keep the real names, as the GPUI app's do; the MCP server is
//! handed teams-call's decoder for a recording's shared screen only in a
//! build with calls.

use rune::Runtime;
use teams_mcp::AppQuery;
use teams_model::streamer::scramble;
use teams_rune::Teams;
use teams_rune::testing::{self, runtime};
use tokio::sync::oneshot;

/// `scene` drawn with streamer mode on, a few frames on.
fn streaming(scene: &str) -> Runtime<Teams> {
    let (_, f) = testing::scenes().iter().find(|(n, _)| *n == scene).unwrap_or_else(|| panic!("no scene {scene}"));
    let mut s = testing::fixtures();
    f(&mut s);
    s.m.write().prefs.streamer_mode = true;
    let mut rt = runtime(s);
    for _ in 0..6 {
        rt.frame(1.0 / 60.0);
    }
    rt
}

/// The texts under `under` that read `name` scrambled, each blurred.
fn scrambled_and_blurred(rt: &Runtime<Teams>, under: &str, name: &str) -> usize {
    let shown = scramble(name);
    let found: Vec<_> = rt.elements().into_iter().filter(|e| e.path.contains(under) && e.text.as_deref() == Some(shown.as_str())).collect();
    assert!(found.iter().all(|e| e.blur > 0.0), "{name} blurred under {under}: {found:?}");
    found.len()
}

#[test]
fn a_call_draws_its_people_scrambled_and_blurred() {
    let rt = streaming("call-4");
    assert!(scrambled_and_blurred(&rt, "call-tile-8:orgid:fx-mira", "Sloane Avery") > 0, "Sloane's tile");
    assert!(scrambled_and_blurred(&rt, "call-tile-8:orgid:fx-me", "Theo Hartley") > 0, "ours");
    let rt = streaming("call-people");
    assert!(scrambled_and_blurred(&rt, "call-person-8:orgid:fx-lena", "Clara Whitmore") > 0, "the people panel");
    let person = testing::element(&rt, "call-person-8:orgid:fx-lena");
    assert_eq!(person.role, "listitem");
    let name = scramble("Clara Whitmore");
    let label = person.label.unwrap_or_default();
    assert!(label == format!("{name}, muted") || label == format!("{name}, unmuted"));
    let rt = streaming("call-incoming");
    assert!(scrambled_and_blurred(&rt, "incoming-call", "Sloane Avery") > 0, "the ring's caller");
    let rt = streaming("call-share");
    let sharer = format!("{} is sharing", scramble("Sloane Avery"));
    assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some(sharer.as_str())), "the share's line");
}

#[test]
fn a_recordings_speakers_are_scrambled_and_blurred() {
    let rt = streaming("recap");
    assert!(scrambled_and_blurred(&rt, "recap-transcript", "Theo Hartley") > 0, "the recap's speaker");
    #[cfg(feature = "calls")]
    {
        let rt = streaming("recording");
        assert!(scrambled_and_blurred(&rt, "rec-cue-", "Owen Hale") > 0, "a recording's speaker");
    }
}

#[test]
fn the_mcp_servers_answers_keep_the_real_names_in_streamer_mode() {
    // Streamer mode is the screen's: an agent is told what the GPUI app
    // tells it, the sidebar's own titles.
    let mut s = testing::notes();
    s.m.write().prefs.streamer_mode = true;
    let (reply, mut chats) = oneshot::channel();
    s.answer_mcp(AppQuery::ListChats { account: None, reply });
    let chats = chats.try_recv().unwrap_or_else(|e| panic!("answered at once: {e}"));
    let model = s.m.read();
    let sidebar: Vec<&str> = model.sidebar.folders.iter().flat_map(|f| &f.chats).chain(&model.sidebar.recent).map(|c| c.title.as_str()).collect();
    let answered: Vec<&str> = chats.iter().map(|c| c.title.as_str()).collect();
    assert_eq!(answered, sidebar);
    assert!(sidebar.iter().any(|t| *t != scramble(t)), "titles that scrambling would change");
}

#[test]
fn the_mcp_server_decodes_a_shared_screen_only_with_calls() {
    assert_eq!(teams_rune::mcp::share_frame().is_some(), cfg!(feature = "calls"));
}
