//! Presence and typing, offline: the service's presence reads and pushes
//! fed through the named methods the network calls, and typists timing
//! out on the window's own timers, on the poll clock the tests step.

use rune::{Color, Runtime};
use serde_json::json;
use teams_core::realtime::{PushKind, PushPresence, TrouterEvent};
use teams_rune::look::Look;
use teams_rune::testing::{self, SHOWCASE, element, fixture_me, fixtures, settle, showcase};
use teams_rune::{Pane, Subscription, Teams, people};

const MIRA: &str = "19:fx-me_fx-mira@unq.gbl.spaces";
const TOMAS: &str = "19:fx-me_fx-tomas@unq.gbl.spaces";
const PRIYA: &str = "19:fx-me_fx-priya@unq.gbl.spaces";

fn window(open: Option<&str>) -> Runtime<Teams> {
    let mut s = fixtures();
    s.m.write().me = fixture_me();
    if let Some(id) = open {
        s.open(Pane::Main, id, None);
    }
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    rt
}

/// The presence dot on `chat`'s row, when it has one.
fn dot(rt: &Runtime<Teams>, chat: &str) -> Option<Color> {
    let row = element(rt, &format!("c-{chat}")).path;
    rt.elements().into_iter().find(|e| e.path.starts_with(&format!("{row}/")) && e.key.as_deref() == Some("presence")).map(|e| e.fill)
}

fn colour(availability: &str) -> Color {
    people::color(Some(availability), &Look::current())
}

fn presence(entries: serde_json::Value) -> Vec<teams_core::api::models::PresenceEntry> {
    serde_json::from_value(entries).unwrap_or_else(|e| panic!("presence entries: {e}"))
}

#[test]
fn presence_dots_show_what_the_service_says_as_the_gpui_app_draws_them() {
    let mut rt = window(Some(MIRA));
    assert_eq!(dot(&rt, MIRA), None, "no dot until the service has said");
    assert!(rt.find("dm-presence-label").is_none(), "nothing said where it isn't known, as the GPUI app's header");
    let visible = rt.state.m.read().people.visible.clone();
    assert!(visible.iter().any(|id| id == "fx-mira") && visible.iter().any(|id| id == "fx-tomas"), "the people in view: {visible:?}");
    assert!(!visible.iter().any(|id| id == "fx-me"), "not me");

    rt.update_if(|s, _| {
        s.on_presence(Ok(presence(json!([
            {"mri": "8:orgid:fx-mira", "presence": {"availability": "Available", "activity": "Available"}},
            {"mri": "8:orgid:fx-tomas", "presence": {"availability": "Busy", "activity": "InACall"}},
            {"mri": "8:orgid:fx-priya", "presence": {"availability": "Away", "activity": "Away", "calendarData": {"isOutOfOffice": true}}},
            {"mri": "8:orgid:fx-me", "presence": {"availability": "BeRightBack"}}
        ]))))
    });
    settle(&mut rt);
    assert_eq!(dot(&rt, MIRA), Some(colour("Available")));
    assert_eq!(dot(&rt, TOMAS), Some(colour("Busy")));
    // Away with automatic replies on is out of office: the official
    // client's ring, the row's ground showing through it.
    assert_eq!(dot(&rt, PRIYA), Some(Look::current().sidebar));
    assert_eq!(element(&rt, "me-presence").fill, colour("BeRightBack"), "mine, in the footer");
    assert_eq!(element(&rt, "dm-presence-label").text.as_deref(), Some("Available"), "the open chat's person, by its title");
    let mira_dot = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("presence") && e.path.starts_with(&element(&rt, &format!("c-{MIRA}")).path)).map(|e| e.rect);
    assert_eq!(mira_dot.map(|r| [r[2], r[3]]), Some([11.0, 11.0]), "an 11 pt dot");

    // A pushed change.
    let push = TrouterEvent {
        conversation_id: String::new(),
        kind: PushKind::Presence(vec![PushPresence {
            mri: "8:orgid:fx-mira".into(),
            presence: serde_json::from_value(json!({"availability": "DoNotDisturb", "activity": "Presenting"})).unwrap_or_default(),
        }]),
    };
    assert!(rt.update_if(|s, _| s.on_pushes(vec![push])), "a presence push redraws");
    settle(&mut rt);
    assert_eq!(dot(&rt, MIRA), Some(colour("DoNotDisturb")));
    assert_eq!(element(&rt, "dm-presence-label").text.as_deref(), Some("Do not disturb"));
}

#[test]
fn a_refused_presence_subscription_is_not_asked_again() {
    let mut rt = window(None);
    rt.update(|s, _| s.on_push_channel("https://trouter.example/v4/f/fx/".into()));
    assert!(matches!(rt.state.m.read().people.subscription, Subscription::Live { .. }));
    rt.update_if(|s, _| s.on_presence_subscribed("https://trouter.example/v4/f/fx/", 3, Err(anyhow::anyhow!("presence subscription returned 403"))));
    assert_eq!(rt.state.m.read().people.subscription, Subscription::Refused);
    rt.update(|s, _| s.on_push_channel("https://trouter.example/v4/f/fx2/".into()));
    assert_eq!(rt.state.m.read().people.subscription, Subscription::Refused, "a new registration doesn't ask again");
}

#[test]
fn presence_is_subscribed_for_the_sidebars_people_not_only_those_scrolled_past() {
    let rt = window(Some(MIRA));
    let wanted = rt.state.presence_wanted();
    assert_eq!(wanted.first().map(String::as_str), Some("8:orgid:fx-me"), "me first");
    assert_eq!(wanted.iter().filter(|m| *m == "8:orgid:fx-me").count(), 1, "and once");
    // Recent's 1:1 chats beyond what is in view, as the GPUI app lists them.
    let recent: Vec<String> = rt.state.m.read().sidebar.recent.iter().filter_map(|c| c.user_id.clone()).map(|id| format!("8:orgid:{id}")).collect();
    assert!(recent.len() > 10, "{recent:?}");
    for mri in &recent {
        assert!(wanted.contains(mri), "{mri} in {wanted:?}");
    }
}

fn typing(mri: &str, name: &str) -> TrouterEvent {
    TrouterEvent { conversation_id: SHOWCASE.to_owned(), kind: PushKind::Typing { sender_mri: mri.to_owned(), sender_name: name.to_owned(), active: true } }
}

fn typing_line(rt: &Runtime<Teams>) -> Option<String> {
    rt.find("typing").map(|_| element(rt, "typing").text.unwrap_or_default())
}

#[test]
fn a_typist_drops_out_22_seconds_after_their_last_push_on_the_poll_clock() {
    let mut s = showcase();
    s.note_typing(SHOWCASE, "8:orgid:fx-sam", "", false);
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    rt.update_if(|s, _| s.on_pushes(vec![typing("8:orgid:fx-tomas", "Oliver Sterling")]));
    settle(&mut rt);
    assert_eq!(typing_line(&rt).as_deref(), Some("Oliver is typing…"));
    rt.frame(15.0);
    // Sloane starts; Oliver is still within his 22 s.
    rt.update_if(|s, _| s.on_pushes(vec![typing("8:orgid:fx-mira", "Sloane Avery")]));
    settle(&mut rt);
    assert_eq!(typing_line(&rt).as_deref(), Some("Oliver and Sloane are typing…"));
    // Past Oliver's 22 s, the timer he armed redraws the line without him,
    // with nothing else happening.
    assert_eq!(rt.state.m.read().typing.typists(SHOWCASE), 2);
    rt.frame(8.0);
    assert_eq!(rt.state.m.read().typing.typists(SHOWCASE), 1, "his timer dropped him");
    assert_eq!(typing_line(&rt).as_deref(), Some("Sloane is typing…"));
    rt.frame(15.0);
    assert_eq!(rt.state.m.read().typing.typists(SHOWCASE), 0, "and hers her");
    assert_eq!(typing_line(&rt), None);
    assert!(rt.state.ui.timers.is_empty(), "no timer left armed");
}
