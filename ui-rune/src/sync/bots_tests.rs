use super::*;
use crate::testing::{element, fixtures, runtime, settle};

#[test]
fn installed_bot_names_the_chat_and_membership_event_and_guards_sending() {
    let mut state = fixtures();
    crate::panel_scenes::notification_bot(&mut state);
    let mut rt = runtime(state);
    settle(&mut rt);
    assert_eq!(element(&rt, "chat-title").text.as_deref(), Some("Larkspur Studio"));
    assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some("You added Larkspur Studio to the chat")));
    assert!(rt.find("bot-read-only").is_some());
    assert!(rt.find("composer-input").is_none());
    {
        let model = rt.state.m.read();
        let chat = model.sidebar.find(model.open_id(Pane::Main).unwrap()).unwrap();
        assert_eq!(chat.title, "Larkspur Studio");
        assert!(crate::avatar::chat_picture(chat, &model).is_some());
    }
    rt.update(|s, _| {
        s.composer_mut(Pane::Main).set_text("Keep this draft");
        s.stash_shortcut(Pane::Main);
        assert!(!s.send_now(Pane::Main));
        assert_eq!(s.composer(Pane::Main).text(), "Keep this draft");
        let bot = BotProfile { name: "Larkspur Studio".into(), icon: None, notification_only: false };
        s.on_bots(Ok(HashMap::from([("28:fx-studio".into(), bot)])));
    });
    settle(&mut rt);
    assert!(rt.find("composer-input").is_some());
    assert!(rt.find("bot-read-only").is_none());
}
