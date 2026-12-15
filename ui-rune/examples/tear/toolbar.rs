//! Hover the last message after changing the viewport, layout and text.
//! The first painted toolbar must already be at its resting position.

use rune::Runtime;
use teams_rune::{History, Teams, testing};
use tear_host::{Choice, Failure, Hosts, Test, TestInfo, World, g};

use super::{Action, HOST, Window, WindowHost, size_gen};

pub(super) const MESSAGE: &str = "1761750900000";

pub(super) fn check_faces(elements: &[rune::ElementInfo]) {
    if !elements.iter().any(|e| e.key.as_deref() == Some("bar-reply")) {
        return;
    }
    for key in ["bar-rx0", "bar-rx1", "bar-rx2"] {
        let face = elements.iter().find(|e| e.key.as_deref() == Some(key)).unwrap_or_else(|| panic!("missing {key}"));
        let path = format!("{}/", face.path);
        assert!(elements.iter().any(|e| e.path.starts_with(&path) && e.role == "image"), "blank {key}: {:?}", face.label);
    }
}

pub(super) fn hover(rt: &mut Runtime<Teams>, text: &str, bubbles: bool) -> f32 {
    rt.pointer_move(1.0, 1.0);
    testing::at_rest(rt, 0.4);
    rt.update(|s, tx| {
        let mut m = s.m.write();
        m.prefs.own_bubbles = Some(bubbles);
        if let Some(conv) = &mut m.panes[0].conv
            && let History::Known(messages) = &mut conv.history
            && let Some(message) = messages.iter_mut().find(|m| m.id == MESSAGE)
        {
            message.html = format!("<p>{text}</p>");
        }
        m.panes[0].rev += 1;
        tx.scroll_into_view(format!("m-{MESSAGE}"));
    });
    testing::settle(rt);
    let row = testing::element(rt, &format!("m-{MESSAGE}")).path;
    let body = rt
        .elements()
        .into_iter()
        .find(|e| e.path.starts_with(&row) && e.key.as_deref() == Some("b0.0"))
        .unwrap_or_else(|| panic!("missing message body for {text}"));
    rt.pointer_move(body.rect[0] + 4.0, body.rect[1] + 4.0);
    let key = format!("bar-{MESSAGE}");
    (0..5)
        .find_map(|_| {
            rt.frame(1.0 / 60.0);
            rt.find(&key).map(|(x, _)| x)
        })
        .unwrap_or_else(|| panic!("no toolbar over {text} at {:?}", body.rect))
}

pub(super) struct ReactionBar;

impl Test for ReactionBar {
    type State = ();
    type Action = Action;

    fn info(&self) -> TestInfo {
        TestInfo {
            id: "reaction-bar".to_owned(),
            description: Some("First hover frame on short and long messages after resizing".to_owned()),
            max_steps: Some(8),
            hosts: vec![HOST.to_owned()],
            ..TestInfo::default()
        }
    }

    fn hosts(&self) -> Hosts {
        Hosts::new().host(HOST, WindowHost)
    }

    fn state(&self) {}

    fn choices(&self, w: &World<'_, ()>) -> Vec<Choice<Action>> {
        if !w.app::<Window>(HOST).snap.started {
            return vec![Choice::generated("open_notes", size_gen("open_notes"))];
        }
        let hover = g::object([
            ("kind", g::constant("hover_message")),
            ("text", g::element(["ok", "Looks good to me.", "Remember to book the invented room."])),
            ("bubbles", g::element([true, false])),
        ]);
        vec![
            Choice::generated("resize", size_gen("resize")),
            Choice::generated("hover_message", hover).weight(3),
            Choice::exact(Action::LateRecents),
            Choice::exact(Action::ReactionArt),
        ]
    }

    fn act(&self, w: &mut World<'_, ()>, action: Action) -> Result<(), Failure> {
        w.send(HOST, action);
        Ok(())
    }

    fn check(&self, w: &World<'_, ()>) -> Result<(), Failure> {
        let snap = &w.app::<Window>(HOST).snap;
        if let Some(first) = snap.first_bar_x
            && snap.bar_x.is_none_or(|x| (first - x).abs() >= 0.5)
        {
            return Err(Failure::assert("stable-bar", format!("toolbar moved from {first} to {:?} at {:?}", snap.bar_x, snap.size)));
        }
        Ok(())
    }
}
