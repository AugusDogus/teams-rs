//! Read receipts under our messages, as the GPUI app draws them, offline:
//! the service's consumption horizons fed through the named method the
//! network calls (`on_receipts`), and the GPUI app's saved read positions
//! taken at open.

use rune::Runtime;
use teams_model::theme::ThemePreference;
use teams_rune::look::{Look, rgba};
use teams_rune::testing::{self, DESIGN_REVIEW, element, fixtures, settle};
use teams_rune::{Pane, Receipt, Teams, receipt};

const MIRA: &str = "19:fx-me_fx-mira@unq.gbl.spaces";
/// Our last three messages to Sloane, oldest first (her last message, after
/// them, is hers).
const MINE: [&str; 3] = ["1793203740019", "1793239920021", "1793240100023"];
/// Our newest message in the design review.
const MINE_IN_REVIEW: &str = "1793184720027";

fn id(s: &str) -> i64 {
    s.parse().unwrap_or_default()
}

fn opened(chat: &str, prepare: impl FnOnce(&mut Teams)) -> Runtime<Teams> {
    let mut s = fixtures();
    s.m.write().me = testing::fixture_me();
    prepare(&mut s);
    s.open(Pane::Main, chat, None);
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    rt
}

/// The receipt drawn under message `msg`, when one is.
fn label(rt: &mut Runtime<Teams>, msg: &str) -> Option<String> {
    let key = format!("m-{msg}");
    rt.update(|_, tx| tx.scroll_into_view(key.clone()));
    settle(rt);
    let row = element(rt, &key).path;
    let receipt = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("receipt") && e.path.starts_with(&format!("{row}/")))?;
    rt.elements().into_iter().filter(|e| e.path.starts_with(&format!("{}/", receipt.path))).find_map(|e| e.text)
}

fn horizons(people: &[(&str, &str)]) -> anyhow::Result<Vec<(String, i64)>> {
    Ok(people.iter().map(|(who, at)| (format!("8:orgid:{who}"), id(at))).collect())
}

fn receipt_color(rt: &Runtime<Teams>) -> rune::Color {
    let path = format!("{}/", element(rt, "receipt").path);
    rt.elements().into_iter().find(|e| e.path.starts_with(&path) && e.text.is_some()).and_then(|e| e.text_color).expect("receipt text")
}

#[test]
fn our_newest_message_says_sent_then_seen_and_the_newest_they_saw_keeps_its_seen() {
    let mut rt = opened(MIRA, |_| {});
    assert_eq!(label(&mut rt, MINE[2]), None, "nothing until where she read to is known");
    // She has read up to our second-last: the newest says Sent, the one she
    // saw keeps its Seen, the older ones say nothing.
    assert!(rt.update_if(|s, _| s.on_receipts(Pane::Main, MIRA, horizons(&[("fx-mira", MINE[1]), ("fx-me", MINE[2])]))));
    settle(&mut rt);
    assert_eq!(label(&mut rt, MINE[2]).as_deref(), Some("Sent"));
    assert_eq!(label(&mut rt, MINE[1]).as_deref(), Some("Seen"));
    assert_eq!(label(&mut rt, MINE[0]), None);
    // Then all of it: the newest says Seen, the one before nothing.
    rt.update_if(|s, _| s.on_receipts(Pane::Main, MIRA, horizons(&[("fx-mira", MINE[2])])));
    settle(&mut rt);
    assert_eq!(label(&mut rt, MINE[2]).as_deref(), Some("Seen"));
    assert_eq!(label(&mut rt, MINE[1]), None);
    let look = Look::current();
    assert_ne!(receipt_color(&rt), look.accent_text);
    assert_ne!(receipt_color(&rt), look.secondary);
    // A thinner answer never takes it back.
    assert!(!rt.update_if(|s, _| s.on_receipts(Pane::Main, MIRA, horizons(&[("fx-mira", MINE[0])]))));
    assert_eq!(label(&mut rt, MINE[2]).as_deref(), Some("Seen"));
}

#[test]
fn seen_by_follows_the_theme_tint_without_taking_the_link_color() {
    let mut rt = opened(DESIGN_REVIEW, |s| {
        let mut model = s.m.write();
        model.prefs.dark_theme = Some("builtin:t3-chat:dark".into());
        model.prefs.light_theme = Some("builtin:t3-chat:light".into());
    });
    rt.update_if(|s, _| s.on_receipts(Pane::Main, DESIGN_REVIEW, horizons(&[("fx-lena", MINE_IN_REVIEW)])));
    // The two palette blends in sRGB, as shown in the preview.
    for (theme, expected) in [(ThemePreference::Dark, "#d9a6c0ff"), (ThemePreference::Light, "#9d165cff")] {
        rt.update(|s, _| s.m.write().prefs.theme = theme);
        settle(&mut rt);
        assert_eq!(label(&mut rt, MINE_IN_REVIEW).as_deref(), Some("Seen by 1"));
        let ink = receipt_color(&rt);
        assert_eq!(rgba(ink).to_hex(), expected);
        assert_ne!(ink, Look::current().accent_text);
        assert!(testing::contrast(ink, Look::current().canvas) >= 4.5);
    }
}

#[test]
fn where_the_gpui_app_saw_them_read_to_is_taken_at_open() {
    let mut rt = opened(MIRA, |s| {
        s.m.write().read_horizons.insert(MIRA.to_owned(), id(MINE[2]));
    });
    assert_eq!(label(&mut rt, MINE[2]).as_deref(), Some("Seen"));
}

#[test]
fn a_groups_seen_lists_who_read_it_while_the_pointer_is_on_it() {
    let mut rt = opened(DESIGN_REVIEW, |s| {
        for (who, name) in [("fx-lena", "Clara Whitmore"), ("fx-sam", "Felix Calder"), ("fx-mira", "Sloane Avery")] {
            s.m.write().sidebar.names.insert(who.to_owned(), name.to_owned());
        }
    });
    let behind = (id(MINE_IN_REVIEW) - 1).to_string();
    rt.update_if(|s, _| s.on_receipts(Pane::Main, DESIGN_REVIEW, horizons(&[("fx-sam", MINE_IN_REVIEW), ("fx-lena", MINE_IN_REVIEW), ("fx-mira", &behind)])));
    assert_eq!(label(&mut rt, MINE_IN_REVIEW).as_deref(), Some("Seen by 2"), "how many, as the GPUI app's label");
    assert!(rt.find("seen-by").is_none(), "shut until the pointer comes");
    let (x, y) = rt.find("receipt").unwrap_or_default();
    rt.pointer_move(x, y);
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    // The GPUI app's hover intent: it opens once the pointer has rested
    // 350 ms on the label.
    assert!(rt.find("seen-by").is_none(), "not before the pointer has rested");
    for _ in 0..24 {
        rt.frame(1.0 / 60.0);
    }
    let list = element(&rt, "seen-by").path;
    // Its texts but the avatars' initials.
    let names: Vec<String> = rt.elements().into_iter().filter(|e| e.path.starts_with(&format!("{list}/"))).filter_map(|e| e.text).filter(|t| t.contains(' ')).collect();
    assert_eq!(names, vec!["Seen by 2", "Clara Whitmore", "Felix Calder"], "those read that far, by name");
    rt.pointer_move(5.0, 5.0);
    // It outlasts the pointer by 80 ms.
    for _ in 0..12 {
        rt.frame(1.0 / 60.0);
    }
    assert!(rt.find("seen-by").is_none(), "shut when it leaves");
    rt.update(|_, tx| tx.focus("seen-trigger", true));
    settle(&mut rt);
    testing::press(&mut rt, rune::Key::Enter, rune::Mods::default());
    settle(&mut rt);
    assert!(rt.find("seen-by").is_some());
    testing::press(&mut rt, rune::Key::Escape, rune::Mods::default());
    settle(&mut rt);
    assert!(rt.find("seen-by").is_none() && element(&rt, "seen-trigger").focused);
}

#[test]
fn the_receipt_rule_is_the_gpui_apps() {
    let message = |id: &str, from_me: bool, pending: bool| {
        serde_json::from_value::<teams_model::MessageVm>(serde_json::json!({
            "id": id, "sender": "Fixture", "html": "<p>x</p>", "time": "", "iso": "", "from_me": from_me,
            "reactions": [], "images": [], "pending": pending,
        }))
        .unwrap_or_else(|e| panic!("{e}"))
    };
    let list = vec![message("10", true, false), message("20", false, false), message("30", true, false), message("pending-1", true, true)];
    assert_eq!(receipt(&list, 3, Some(30)), Some(Receipt::Sending), "ours on its way, where Sent will take its place");
    assert_eq!(receipt(&list, 3, None), None, "no line in a chat with no receipts: it came and went with the send");
    assert_eq!(receipt(&list, 2, None), None);
    assert_eq!(receipt(&list, 1, Some(40)), None, "never someone else's");
    // Our newest is the pending one: the newest they saw keeps its Seen.
    assert_eq!(receipt(&list, 2, Some(30)), Some(Receipt::Seen));
    assert_eq!(receipt(&list, 0, Some(30)), None);
    assert_eq!(receipt(&list, 0, Some(15)), Some(Receipt::Seen));
    let settled = &list[..3];
    assert_eq!(receipt(settled, 2, Some(25)), Some(Receipt::Sent), "our newest, not read yet");
    assert_eq!(receipt(settled, 0, Some(25)), Some(Receipt::Seen));
}
