//! Device loopback and speech model status on Settings > Calls.

use rune::El;
#[cfg(feature = "calls")]
use rune::{col, row, text};
#[cfg(feature = "calls")]
use rune_kit::{Button, ButtonVariant, ControlSize};

use crate::look::Look;
use crate::state::Teams;

#[cfg(feature = "calls")]
use teams_call::call::media::{MicTest, MicTestPhase};
#[cfg(feature = "calls")]
use teams_call::transcribe::{self, ModelState};

#[cfg(feature = "calls")]
#[derive(Default)]
pub struct Audio {
    #[cfg(feature = "calls")]
    test: Option<MicTest>,
    #[cfg(feature = "calls")]
    model: Option<ModelState>,
}

#[cfg(feature = "calls")]
fn active(phase: MicTestPhase) -> bool {
    matches!(phase, MicTestPhase::Recording | MicTestPhase::Playing)
}

impl Teams {
    #[cfg(feature = "calls")]
    fn toggle_mic_test(&mut self) {
        if self.ui.settings.audio.test.as_ref().is_some_and(|test| active(test.phase())) {
            self.ui.settings.audio.test = None;
            return;
        }
        if !self.svc.online() || teams_call::call::media::in_call() {
            return;
        }
        let model = self.m.read();
        let mic = model.prefs.mic_device.as_ref().map(|device| device.id.clone());
        let speaker = model.prefs.speaker_device.as_ref().map(|device| device.id.clone());
        self.ui.settings.audio.test = Some(MicTest::start(mic, speaker));
    }

    #[cfg(feature = "calls")]
    pub fn settings_audio_poll(&mut self, tx: &mut rune::Tx) -> bool {
        use std::time::Duration;

        if self.ui.settings.page != Some(super::SettingsPage::Calls) {
            self.ui.settings.audio.test = None;
        }
        let recording = self.svc.live() && self.m.read().prefs.record_calls;
        let mut changed = false;
        if recording {
            let state = transcribe::model_state();
            let previous = self.ui.settings.audio.model.as_ref();
            if previous != Some(&state) {
                let notice = match (&state, previous) {
                    (ModelState::Here, Some(ModelState::Waiting | ModelState::Fetching(..))) => {
                        Some("The speech model is ready. Recorded calls will be transcribed.".into())
                    }
                    (ModelState::Failed(error), _) => Some(format!(
                        "Could not download the speech model ({error}). Recordings are still available."
                    )),
                    (ModelState::Waiting | ModelState::Fetching(..), None | Some(ModelState::Missing | ModelState::Failed(_))) => {
                        Some("Downloading the speech model for call transcripts.".into())
                    }
                    _ => None,
                };
                self.ui.settings.audio.model = Some(state);
                if let Some(notice) = notice {
                    self.notify(notice);
                }
                changed = true;
            }
            tx.wake_after(Duration::from_secs(1));
        }
        if self.ui.settings.audio.test.as_ref().is_some_and(|test| active(test.phase())) {
            if teams_call::call::media::in_call() {
                self.ui.settings.audio.test = None;
            }
            tx.wake_after(Duration::from_millis(60));
            changed = true;
        }
        changed
    }

    #[cfg(not(feature = "calls"))]
    pub fn settings_audio_poll(&mut self, _: &mut rune::Tx) -> bool {
        false
    }
}

#[cfg(feature = "calls")]
pub(super) fn mic_test(s: &Teams, t: &Look) -> Option<El> {
    let test = s.ui.settings.audio.test.as_ref();
    let phase = test.map(MicTest::phase);
    let running = phase.is_some_and(active);
    let description = match phase {
        Some(MicTestPhase::Recording) => "Listening for five seconds. Speak normally.",
        Some(MicTestPhase::Playing) => "Playing what the microphone heard.",
        Some(MicTestPhase::Silent) => "No speech passed the voice gate. Check the microphone and try again.",
        Some(MicTestPhase::Failed) => "Could not open an audio device. Check your microphone and speaker selections.",
        Some(MicTestPhase::Done) => "Playback finished.",
        None => "Hear how your microphone sounds on the selected speaker.",
    };
    let control = Button::new(if running { "Stop test" } else { "Test microphone" })
        .variant(ButtonVariant::Outline)
        .control_size(ControlSize::Small)
        .disabled(!s.svc.online() || teams_call::call::media::in_call())
        .on_press(|s: &mut Teams| s.toggle_mic_test())
        .build(&t.kit)
        .key("mic-test-button");
    Some(
        col()
            .key("microphone-test")
            .gap(6.0)
            .child(
                row()
                    .gap(8.0)
                    .items_center()
                    .child(text(description).color(t.secondary).font(t.kit.ty.small).wrap().grow(1.0))
                    .child(control),
            )
            .children(
                test.filter(|_| running)
                    .map(|test| rune_kit::Progress::new(Some(test.level())).build(&t.kit).label("Microphone level")),
            ),
    )
}

#[cfg(not(feature = "calls"))]
pub(super) fn mic_test(_: &Teams, _: &Look) -> Option<El> {
    None
}

#[cfg(feature = "calls")]
pub(super) fn model_status(s: &Teams, t: &Look) -> Option<El> {
    if !s.m.read().prefs.record_calls {
        return None;
    }
    let state = s.ui.settings.audio.model.as_ref();
    let line = match state {
        Some(ModelState::Here) => return None,
        Some(ModelState::Fetching(got, total)) => format!("Downloading the speech model, {} of {} MB", got >> 20, total >> 20),
        Some(ModelState::Waiting) => "Starting the speech model download".into(),
        Some(ModelState::Failed(error)) => format!("Could not download the speech model ({error}). Calls are still recorded."),
        Some(ModelState::Missing) | None => format!("Call transcripts use a {} MB speech model.", transcribe::MODEL_BYTES >> 20),
    };
    let mut status = col()
        .key("speech-model")
        .gap(6.0)
        .child(text(line).font(t.kit.ty.small).color(t.secondary).wrap());
    if let Some(ModelState::Fetching(got, all)) = state {
        if *all > 0 {
            status = status.child(
                rune_kit::Progress::new(Some(*got as f32 / *all as f32))
                    .build(&t.kit)
                    .label("Speech model download progress"),
            );
        }
    } else if matches!(state, Some(ModelState::Failed(_) | ModelState::Missing)) && s.svc.live() {
        status = status.child(
            Button::new("Try again")
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut Teams| s.record_calls_turned_on())
                .build(&t.kit),
        );
    }
    Some(status)
}

#[cfg(not(feature = "calls"))]
pub(super) fn model_status(_: &Teams, _: &Look) -> Option<El> {
    None
}
