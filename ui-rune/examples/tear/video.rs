//! A seek changes the position without toggling playback. Pausing,
//! resuming, resizing or releasing a hold must preserve that position.
use std::time::Duration;

use rune::Runtime;
use teams_rune::{Teams, rec_scenes, testing};
use tear_host::{Choice, Failure, Hosts, Test, TestInfo, World};

use super::{Action, HOST, Window, WindowHost, size_gen};

pub(super) fn open() -> Runtime<Teams> {
    let (mut s, _) = rec_scenes::video_inline_fake(Duration::ZERO, true);
    s.expand_video();
    testing::runtime_sized(s, (900.0, 600.0))
}

pub(super) fn hold(rt: &mut Runtime<Teams>, cancel: bool) {
    let [left, top, width, height] = testing::element(rt, "video-picture").rect;
    let (x, y) = (left + width / 2.0, top + height / 2.0);
    rt.pointer_down(x, y);
    rt.frame(0.6);
    assert!(rt.find("video-speed").is_some());
    if cancel {
        rt.cancel_pointer();
    } else {
        rt.pointer_up(x, y);
    }
}

pub(super) struct Video;

impl Test for Video {
    type State = (bool, bool, &'static str);
    type Action = Action;

    fn info(&self) -> TestInfo {
        TestInfo {
            id: "video".to_owned(),
            description: Some("Scrub, pause, resume and hold for double speed across resizes".to_owned()),
            max_steps: Some(10),
            hosts: vec![HOST.to_owned()],
            ..TestInfo::default()
        }
    }

    fn hosts(&self) -> Hosts {
        Hosts::new().host(HOST, WindowHost)
    }

    fn state(&self) -> Self::State {
        (true, false, "1×")
    }

    fn choices(&self, w: &World<'_, Self::State>) -> Vec<Choice<Action>> {
        if !w.app::<Window>(HOST).snap.started {
            return vec![Choice::exact(Action::OpenVideo)];
        }
        let mut choices = vec![
            Choice::exact(Action::VideoToggle),
            Choice::exact(Action::VideoSeek),
            Choice::exact(Action::VideoRate),
            Choice::generated("resize", size_gen("resize")),
        ];
        if w.state.0 {
            choices.push(Choice::exact(Action::VideoHold { cancel: true }));
            choices.push(Choice::exact(Action::VideoHold { cancel: false }));
        }
        choices
    }

    fn act(&self, w: &mut World<'_, Self::State>, action: Action) -> Result<(), Failure> {
        match action {
            Action::VideoToggle => w.state.0 = !w.state.0,
            Action::VideoSeek => w.state.1 = true,
            Action::VideoRate => w.state.2 = "1.75×",
            _ => {}
        }
        w.send(HOST, action);
        Ok(())
    }

    fn check(&self, w: &World<'_, Self::State>) -> Result<(), Failure> {
        let snap = &w.app::<Window>(HOST).snap;
        let (playing, sought, rate) = *w.state;
        let expected = (playing, if sought { 1500 } else { 0 }, false);
        if snap.started && snap.video_rate.as_deref() != Some(rate) {
            return Err(Failure::assert("playback speed", format!("expected {rate}, got {:?} at {:?}", snap.video_rate, snap.size)));
        }
        if snap.started && snap.video != Some(expected) {
            return Err(Failure::assert("playback", format!("expected {expected:?}, got {:?} at {:?}", snap.video, snap.size)));
        }
        Ok(())
    }
}
