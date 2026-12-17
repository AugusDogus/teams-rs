//! Device loopback and speech model status on Settings > Calls.

use rune::El;
#[cfg(feature = "calls")]
use rune::{el, row};
#[cfg(feature = "calls")]
use anomaly_rune_ui::{Button, ButtonSize, CopyButton, Tone};

#[cfg(feature = "calls")]
use super::view::setting_row_marked;

use crate::look::Look;
use crate::state::Teams;

#[cfg(feature = "calls")]
use teams_call::call::media::{MicTest, MicTestPhase};
#[cfg(feature = "calls")]
use teams_call::transcribe::{self, ModelState};

#[cfg(feature = "calls")]
#[derive(Default)]
pub struct Audio {
    pub(super) error_copy: anomaly_rune_ui::CopyButtonState,
    test: Option<MicTest>,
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
        if !self.svc.online() || teams_call::call::media::in_call() || self.m.read().call.prejoin.is_some() {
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
        let recording = self.svc.live() && self.m.read().prefs.local_recording();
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
                    if matches!(self.ui.settings.audio.model, Some(ModelState::Failed(_))) {
                        self.notify_private(notice, "Could not download the speech model. Recordings are still available.");
                    } else {
                        self.notify(notice);
                    }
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

/// What the microphone test's row says (the GPUI app's
/// `render_mic_test`): why it can't run, what it is doing, how the last
/// one ended, else what it does.
#[cfg(feature = "calls")]
fn mic_test_says(held: Option<MicHeld>, phase: Option<MicTestPhase>) -> &'static str {
    match (held, phase) {
        (Some(MicHeld::InCall), _) => "A call has the microphone now.",
        (Some(MicHeld::Offline), _) => "This window is offline, so it opens no microphone.",
        (None, Some(MicTestPhase::Recording)) => "Listening: say something.",
        (None, Some(MicTestPhase::Playing)) => "Playing back what a call would have sent.",
        (None, Some(MicTestPhase::Silent)) => "No voice was heard. Check the microphone chosen above, and that it isn't muted.",
        (None, Some(MicTestPhase::Failed)) => "The test could not run: a device did not open. The log says which.",
        (None, Some(MicTestPhase::Done) | None) => "Listens for five seconds as a call would, then plays it back on your speaker.",
    }
}

/// Why the microphone test can't start now.
#[cfg(feature = "calls")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MicHeld {
    /// A call or the pre-join screen has the microphone.
    InCall,
    /// This window opens no devices (offline, on fixtures).
    Offline,
}

/// The meter's cells, as the pre-join screen's.
#[cfg(feature = "calls")]
const METER_CELLS: usize = 24;

/// The test of the microphone and speaker chosen above it, a row of the
/// Devices card: a button that starts it, and while it runs a meter of
/// what is heard, then of what is played back (24 cells, lit by level, in
/// the accent while a voice is heard or played).
#[cfg(feature = "calls")]
pub(super) fn mic_test(s: &Teams, t: &Look) -> Option<El> {
    let test = s.ui.settings.audio.test.as_ref();
    let phase = test.map(MicTest::phase);
    let running = phase.is_some_and(active);
    let held = if teams_call::call::media::in_call() || s.m.read().call.prejoin.is_some() {
        Some(MicHeld::InCall)
    } else if !s.svc.online() {
        Some(MicHeld::Offline)
    } else {
        None
    };
    let meter = test.filter(|_| running).map(|test| {
        let lit = ((test.level() * METER_CELLS as f32).round() as usize).min(METER_CELLS);
        let voiced = test.is_speaking() || phase == Some(MicTestPhase::Playing);
        row().key("mic-test-meter").role("meter").label("Microphone level").gap(3.0).h(10.0).items_end().children((0..METER_CELLS).map(|cell| {
            el().w(4.0).h(10.0).radius(2.0).fill(if cell >= lit { t.overlay_strong } else if voiced { t.accent } else { t.tertiary })
        }))
    });
    let button = Button::new(if running { "Stop" } else { "Test" })
        .size(ButtonSize::Small)
        .disabled(held.is_some())
        .on_press(|s: &mut Teams| s.toggle_mic_test())
        .build(t.paint())
        .key("mic-test-button");
    let control = row().gap(12.0).items_center().children(meter).child(button);
    let tone = match (held, phase) {
        (None, Some(MicTestPhase::Silent)) => Tone::Warning,
        (None, Some(MicTestPhase::Failed)) => Tone::Danger,
        _ => Tone::Muted,
    };
    Some(setting_row_marked(s, t, "row-mic-test", "Test microphone and speaker", None, (mic_test_says(held, phase), tone), control))
}

#[cfg(not(feature = "calls"))]
pub(super) fn mic_test(_: &Teams, _: &Look) -> Option<El> {
    None
}

/// A size in megabytes, as the GPUI app says one.
#[cfg(feature = "calls")]
fn megabytes(bytes: u64) -> u64 {
    (bytes + 500_000) / 1_000_000
}

/// The speech model's row's words: its title and description (the GPUI
/// app's `render_speech_model_row`); none once the model is here.
#[cfg(feature = "calls")]
fn model_says(state: &ModelState) -> Option<(String, String)> {
    let total = megabytes(transcribe::MODEL_BYTES);
    Some(match state {
        ModelState::Here => return None,
        ModelState::Fetching(got, all) => (
            "Downloading the speech model".to_owned(),
            format!("{} of {} MB. Calls are recorded meanwhile, and transcribed once it is here.", megabytes(*got), megabytes(*all)),
        ),
        ModelState::Waiting => ("Downloading the speech model".to_owned(), format!("Starting ({total} MB).")),
        ModelState::Failed(why) => ("The speech model did not download".to_owned(), format!("{why}. Calls are still recorded, and are transcribed once the model is here.")),
        ModelState::Missing => (
            "The speech model is not downloaded".to_owned(),
            format!("Transcripts need it ({total} MB). It is fetched when a recording is ready for it, or now."),
        ),
    })
}

/// The speech model's row under the recording switch, while recording is
/// on and the model is not here: how far its download is, or why it
/// failed, with a way to try again (Download where it was never asked
/// for). Only the live copy fetches it, so only it offers to.
#[cfg(feature = "calls")]
pub(super) fn model_status(s: &Teams, t: &Look) -> Option<El> {
    if !s.m.read().prefs.local_recording() {
        return None;
    }
    let state = s.ui.settings.audio.model.clone().unwrap_or(ModelState::Missing);
    let (title, mut description) = model_says(&state)?;
    let bar = |share| el().w(140.0).child(rune_kit::Progress::new(share).label("Speech model download").build(&t.kit)).key("speech-model-bar");
    let again = |label: &'static str| {
        Button::new(label)
            .size(ButtonSize::Small)
            .disabled(!s.svc.live())
            .on_press(|s: &mut Teams| s.record_calls_turned_on())
            .build(t.paint())
            .key("speech-model-fetch")
    };
    let control = match &state {
        ModelState::Here => return None,
        ModelState::Fetching(got, all) => bar((*all > 0).then(|| (*got as f32 / *all as f32).clamp(0.0, 1.0))),
        ModelState::Waiting => bar(None),
        ModelState::Failed(why) => {
            if t.streamer {
                description = "Details hidden in streamer mode. Calls are still recorded.".into();
                again("Try again")
            } else {
                let copy = CopyButton::new("speech-model-copy", why, &s.ui.settings.audio.error_copy, |s: &mut Teams| &mut s.ui.settings.audio.error_copy)
                    .label("Copy error").build(t.paint());
                row().gap(4.0).items_center().child(copy).child(again("Try again"))
            }
        }
        ModelState::Missing => again("Download"),
    };
    let tone = if matches!(state, ModelState::Failed(_)) { Tone::Danger } else { Tone::Muted };
    Some(setting_row_marked(s, t, "speech-model", title, None, (description, tone), control))
}

#[cfg(not(feature = "calls"))]
pub(super) fn model_status(_: &Teams, _: &Look) -> Option<El> {
    None
}

/// Where recordings go and how transcripts are made, said under the
/// Recording card: not a setting.
#[cfg(feature = "calls")]
pub(super) fn recording_note() -> String {
    format!("Recordings stay in ~/.local/share/teams-client/recordings. Transcripts are made on this computer by a speech model ({} MB), downloaded once when recording is turned on.", megabytes(transcribe::MODEL_BYTES))
}

#[cfg(not(feature = "calls"))]
pub(super) fn recording_note() -> String {
    "Recordings stay in ~/.local/share/teams-client/recordings. Transcripts are made on this computer by a speech model, downloaded once when recording is turned on.".to_owned()
}

#[cfg(all(test, feature = "calls"))]
mod tests {
    use super::*;

    #[test]
    fn streamer_mode_hides_speech_download_details_and_their_copy_action() {
        let mut s = crate::testing::fixtures();
        s.open_settings_at(crate::SettingsPage::Calls);
        s.m.write().prefs.record_calls = true;
        s.ui.settings.audio.model = Some(ModelState::Failed("Larkspur download directory".into()));
        let mut rt = crate::testing::runtime(s);
        crate::testing::settle(&mut rt);
        let disclosed = |rt: &rune::Runtime<Teams>| rt.elements().iter().any(|e| e.text.as_deref().is_some_and(|line| line.contains("Larkspur download directory")));
        assert!(disclosed(&rt) && rt.find("speech-model-copy").is_some());
        rt.update(|s, _| s.m.write().prefs.streamer_mode = true);
        crate::testing::settle(&mut rt);
        assert!(!disclosed(&rt) && rt.find("speech-model-copy").is_none());
        assert!(rt.find("speech-model-fetch").is_some());
    }

    #[test]
    fn the_mic_tests_row_says_what_the_gpui_apps_does() {
        assert_eq!(mic_test_says(None, None), "Listens for five seconds as a call would, then plays it back on your speaker.");
        assert_eq!(mic_test_says(None, Some(MicTestPhase::Recording)), "Listening: say something.");
        assert_eq!(mic_test_says(None, Some(MicTestPhase::Playing)), "Playing back what a call would have sent.");
        assert_eq!(mic_test_says(None, Some(MicTestPhase::Silent)), "No voice was heard. Check the microphone chosen above, and that it isn't muted.");
        assert_eq!(mic_test_says(None, Some(MicTestPhase::Failed)), "The test could not run: a device did not open. The log says which.");
        assert_eq!(mic_test_says(None, Some(MicTestPhase::Done)), mic_test_says(None, None), "a test that played to its end says what a new one does");
        assert_eq!(mic_test_says(Some(MicHeld::InCall), Some(MicTestPhase::Silent)), "A call has the microphone now.");
    }

    #[test]
    fn the_speech_models_row_says_each_state_in_megabytes() {
        assert_eq!(megabytes(transcribe::MODEL_BYTES), 731);
        assert_eq!(model_says(&ModelState::Here), None);
        let said = |state| model_says(&state).unwrap_or_default();
        assert_eq!(said(ModelState::Missing), ("The speech model is not downloaded".to_owned(), "Transcripts need it (731 MB). It is fetched when a recording is ready for it, or now.".to_owned()));
        assert_eq!(said(ModelState::Waiting), ("Downloading the speech model".to_owned(), "Starting (731 MB).".to_owned()));
        assert_eq!(said(ModelState::Fetching(100_000_000, 731_357_568)).1, "100 of 731 MB. Calls are recorded meanwhile, and transcribed once it is here.");
        assert_eq!(said(ModelState::Failed("no route to host".to_owned())), ("The speech model did not download".to_owned(), "no route to host. Calls are still recorded, and are transcribed once the model is here.".to_owned()));
    }
}
