//! The Calls settings page's microphone and speaker, as the GPUI app's
//! (`refresh_device_selects`, `set_preferred_device`): where this window
//! joins calls, what is plugged in now (listed as the page shows and as
//! a list opens), the
//! preferred device selected and one that is away listed as "(not
//! connected)", so the choice stays visible and kept; picking one keeps
//! it as prefs.json's `mic_device` or `speaker_device`, a setting as any
//! other (`Teams::prefs_changed`). Elsewhere (an observer, an offline
//! window, a copy without calls) the choice teams-client saved shows,
//! unchangeable.

use rune::El;
use rune_kit::{Select, SelectAppearance};

use crate::call::link::Device;
use crate::look::Look;
use crate::prefs::PreferredDevice;
use crate::state::Teams;

/// The first choice of each list.
pub const DEVICE_DEFAULT: &str = "System default";
const AWAY: &str = " (not connected)";

impl Teams {
    /// Whether the Calls page can change the devices: where calls are
    /// joined.
    pub fn devices_choosable(&self) -> bool {
        self.call_held().is_none()
    }

    /// The Calls page shown: what is plugged in now is listed, as the GPUI
    /// app's page lists its devices as it opens, so a preferred device
    /// that is away reads "(not connected)" before its list is opened.
    /// Only where the devices can be chosen.
    pub fn list_call_devices(&mut self) {
        if self.devices_choosable() {
            let listed = self.m.read().call.dialer.as_ref().map(|d| d.devices()).unwrap_or_default();
            self.m.write().call.listed = listed;
        }
    }

    /// Open the microphone's list (`mic`) or the speaker's, listing what
    /// is plugged in now; or close it when it is the one open.
    pub fn toggle_device_select(&mut self, mic: bool) {
        if self.m.read().call.device_select == Some(mic) {
            self.m.write().call.device_select = None;
            return;
        }
        let listed = self.m.read().call.dialer.as_ref().map(|d| d.devices()).unwrap_or_default();
        let mut m = self.m.write();
        m.call.listed = listed;
        m.call.device_select = Some(mic);
    }

    /// A list's choices after the default: what is plugged in, then the
    /// preferred device when it is away.
    /// Until something has been listed, the preferred device is shown as
    /// it was saved.
    pub fn device_choices(&self, mic: bool) -> Vec<Device> {
        let m = self.m.read();
        let listed = &m.call.listed;
        let any = !listed.inputs.is_empty() || !listed.outputs.is_empty() || !listed.cameras.is_empty();
        let listed = if mic { &listed.inputs } else { &listed.outputs };
        let preferred = if mic { m.prefs.mic_device.as_ref() } else { m.prefs.speaker_device.as_ref() };
        let mut choices = listed.clone();
        if let Some(p) = preferred.filter(|p| !listed.iter().any(|d| d.id == p.id)) {
            choices.push(Device { id: p.id.clone(), name: if any { format!("{}{AWAY}", p.name) } else { p.name.clone() } });
        }
        choices
    }

    /// `name` picked from the microphone's list (`mic`) or the speaker's:
    /// kept as the preferred one (the default's none).
    pub fn choose_preferred_device(&mut self, mic: bool, name: &str) {
        self.m.write().call.device_select = None;
        let chosen = (name != DEVICE_DEFAULT)
            .then(|| self.device_choices(mic).into_iter().find(|d| d.name == name))
            .flatten()
            .map(|d| PreferredDevice { id: d.id, name: d.name.trim_end_matches(AWAY).to_owned() });
        {
            let mut m = self.m.write();
            let slot = if mic { &mut m.prefs.mic_device } else { &mut m.prefs.speaker_device };
            if *slot == chosen {
                return;
            }
            *slot = chosen;
        }
        self.prefs_changed();
    }
}

/// The microphone's (`mic`) or the speaker's picker, keyed `key`.
pub fn select(s: &Teams, key: &str, mic: bool, t: &Look, floating: &mut Vec<El>) -> El {
    let m = s.m.read();
    let preferred = if mic { m.prefs.mic_device.as_ref() } else { m.prefs.speaker_device.as_ref() };
    let current = preferred.map_or(DEVICE_DEFAULT, |d| d.name.as_str());
    if !s.devices_choosable() {
        return Select::new(key, &[current]).current(Some(current)).appearance(SelectAppearance::Field).width(260.0).disabled(true).build(&t.kit, floating);
    }
    let choices = s.device_choices(mic);
    let names: Vec<&str> = std::iter::once(DEVICE_DEFAULT).chain(choices.iter().map(|d| d.name.as_str())).collect();
    // The preferred one as its list names it (away, with the mark).
    let shown = preferred.and_then(|p| choices.iter().find(|d| d.id == p.id)).map_or(current, |d| d.name.as_str());
    Select::new(key, &names)
        .current(Some(shown))
        .appearance(SelectAppearance::Field)
        .width(260.0)
        .open(s.m.read().call.device_select == Some(mic))
        .on_toggle(move |s: &mut Teams| s.toggle_device_select(mic))
        .on_close(|s: &mut Teams| s.m.write().call.device_select = None)
        .on_choose(move |s: &mut Teams, name: &str, _| s.choose_preferred_device(mic, name))
        .build(&t.kit, floating)
}
