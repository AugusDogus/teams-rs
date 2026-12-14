//! The Calls settings page's microphone, speaker and camera, as the GPUI app's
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
use rune_kit::{Select, SelectAppearance, SelectOption};

use crate::call::link::Device;
use crate::look::Look;
use crate::prefs::PreferredDevice;
use crate::state::Teams;

/// The first choice of each list.
pub const DEVICE_DEFAULT: &str = "System default";
const AWAY: &str = " (not connected)";

/// Keep the system choice separate from backend IDs, including a device
/// literally named "System default". Suffixes distinguish duplicate names
/// for the reader only. They never reach the backend or preferences.
pub(super) fn device_options(default: &str, list: &[Device]) -> Vec<SelectOption> {
    let mut options = vec![SelectOption::new("default", default)];
    for (index, d) in list.iter().enumerate() {
        let mut label = d.name.clone();
        let mut n = 2;
        while options.iter().any(|opt| opt.label() == label) {
            label = format!("{} ({n})", d.name);
            n += 1;
        }
        options.push(SelectOption::new(index.to_string(), label));
    }
    options
}

pub(super) fn device_picker(
    key: &str,
    default: &str,
    list: &[Device],
    selected: Option<&str>,
    choose: impl Fn(&mut Teams, Option<&str>, &mut rune::Tx) + Clone + 'static,
) -> Select {
    let options = device_options(default, list);
    // Kit includes option IDs in element keys. Backend IDs can be full
    // picture paths, so keep them in the callback for this exact list.
    let ids: Vec<_> = list.iter().map(|d| d.id.clone()).collect();
    let current = match selected {
        None => "default".to_owned(),
        Some(id) => ids.iter().position(|i| i == id).map_or_else(|| "unknown".to_owned(), |i| i.to_string()),
    };
    Select::options(key, options)
        .current(Some(&current))
        .placeholder("Unknown device")
        .on_choose(move |s: &mut Teams, key, tx| {
            if key == "default" {
                choose(s, None, tx);
            } else if let Some(id) = key.parse::<usize>().ok().and_then(|i| ids.get(i)) {
                choose(s, Some(id), tx);
            }
        })
        .appearance(SelectAppearance::Field)
}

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
        if !self.devices_choosable() {
            return;
        }
        // Driver enumeration can stall. Show the previous list until the
        // latest request completes, even if another picker has opened.
        #[cfg(feature = "calls")]
        if self.svc.live() {
            let request = {
                let mut m = self.m.write();
                m.call.device_request += 1;
                m.call.device_request
            };
            self.svc.spawn(|_| async { tokio::task::spawn_blocking(super::live::list_devices).await }, move |s, result, _| {
                let mut m = s.m.write();
                if m.call.device_request != request {
                    return false;
                }
                match result {
                    Ok(devices) => {
                        m.call.listed = devices;
                        true
                    }
                    Err(error) => {
                        log::warn!("could not refresh call devices: {error}");
                        false
                    }
                }
            });
            return;
        }
        let listed = self.m.read().call.dialer.as_ref().map(|d| d.devices()).unwrap_or_default();
        self.m.write().call.listed = listed;
    }

    /// Open the microphone's list (`mic`) or the speaker's, listing what
    /// is plugged in now; or close it when it is the one open.
    pub fn toggle_device_select(&mut self, mic: bool) {
        if self.m.read().call.device_select == Some(mic) {
            self.m.write().call.device_select = None;
            return;
        }
        self.list_call_devices();
        let mut m = self.m.write();
        m.call.camera_select = false;
        m.call.device_select = Some(mic);
    }

    /// Open the camera's list, listing what is plugged in now; or close
    /// it when it is open.
    pub fn toggle_camera_select(&mut self) {
        if self.m.read().call.camera_select {
            self.m.write().call.camera_select = false;
            return;
        }
        self.list_call_devices();
        let mut m = self.m.write();
        m.call.device_select = None;
        m.call.camera_select = true;
    }

    /// The camera list's choices after the default: the cameras there
    /// are, by name, then the preferred one when it is away (the GPUI
    /// app's `refresh_device_selects`). Until something has been listed,
    /// the preferred camera is shown as it was saved.
    pub fn camera_choices(&self) -> Vec<String> {
        let m = self.m.read();
        let listed = &m.call.listed;
        let any = !listed.inputs.is_empty() || !listed.outputs.is_empty() || !listed.cameras.is_empty();
        let mut names: Vec<String> = listed.cameras.iter().map(|c| c.name.clone()).collect();
        if let Some(p) = m.prefs.camera_device.as_ref().filter(|p| !names.contains(p)) {
            names.push(if any { format!("{p}{AWAY}") } else { p.clone() });
        }
        names
    }

    /// `name` picked from the camera's list: kept as the preferred one
    /// (the default's none, the first camera). A preview that is on would
    /// still show the camera it began on, so it stops, as the GPUI app's.
    pub fn choose_preferred_camera(&mut self, name: &str) {
        self.m.write().call.camera_select = false;
        let chosen = (name != DEVICE_DEFAULT).then(|| name.trim_end_matches(AWAY).to_owned());
        if self.m.read().prefs.camera_device == chosen {
            return;
        }
        self.m.write().prefs.camera_device = chosen;
        self.stop_settings_camera();
        self.prefs_changed();
    }

    /// The preferred camera's id where it is plugged in now.
    pub fn preferred_camera_here(&self) -> Option<String> {
        let m = self.m.read();
        let cameras = m.call.dialer.as_ref().map(|d| d.devices().cameras).unwrap_or_default();
        preferred_camera(m.prefs.camera_device.as_deref(), &cameras)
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

    /// Keep a disconnected preference intact if its entry is selected again.
    fn choose_preferred_device(&mut self, mic: bool, id: Option<&str>) {
        self.m.write().call.device_select = None;
        let chosen = if let Some(id) = id {
            let m = self.m.read();
            let listed = if mic { &m.call.listed.inputs } else { &m.call.listed.outputs };
            let Some(d) = listed.iter().find(|d| d.id == id) else { return };
            Some(PreferredDevice { id: d.id.clone(), name: d.name.clone() })
        } else {
            None
        };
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

/// The camera chosen in settings, where it is among `cameras`: its id
/// now (a camera's index changes between boots; its name doesn't), as the
/// GPUI app's `preferred_camera`.
pub fn preferred_camera(name: Option<&str>, cameras: &[Device]) -> Option<String> {
    let name = name?;
    cameras.iter().find(|c| c.name == name).map(|c| c.id.clone())
}

/// The camera's picker, keyed `key`, as the microphone's: the first
/// camera its default.
pub fn camera_select(s: &Teams, key: &str, t: &Look, floating: &mut Vec<El>) -> El {
    let preferred = s.m.read().prefs.camera_device.clone();
    let current = preferred.as_deref().unwrap_or(DEVICE_DEFAULT);
    if !s.devices_choosable() {
        return Select::new(key, &[current]).label("Camera").current(Some(current)).appearance(SelectAppearance::Field).width(260.0).disabled(true).build(&t.kit, floating);
    }
    let choices = s.camera_choices();
    let selected = choices.iter().position(|c| Some(c.trim_end_matches(AWAY)) == preferred.as_deref()).map_or(0, |i| i + 1);
    let names = std::iter::once(DEVICE_DEFAULT).chain(choices.iter().map(String::as_str)).collect::<Vec<_>>();
    anomaly_rune_ui::SettingsSelect::new(key, "Camera", &names, selected)
        .open(s.m.read().call.camera_select, |s: &mut Teams, open| {
            if open { s.toggle_camera_select() } else { s.m.write().call.camera_select = false }
        })
        .on_select(move |s, i| {
            if i == 0 {
                s.choose_preferred_camera(DEVICE_DEFAULT);
            } else if let Some(name) = choices.get(i - 1) {
                s.choose_preferred_camera(name);
            }
        })
        .build(t.paint(), floating)
}

/// The microphone's (`mic`) or the speaker's picker, keyed `key`.
pub fn select(s: &Teams, key: &str, mic: bool, t: &Look, floating: &mut Vec<El>) -> El {
    let m = s.m.read();
    let preferred = if mic { m.prefs.mic_device.as_ref() } else { m.prefs.speaker_device.as_ref() };
    let current = preferred.map_or(DEVICE_DEFAULT, |d| d.name.as_str());
    if !s.devices_choosable() {
        return Select::new(key, &[current]).label(if mic { "Microphone" } else { "Speaker" }).current(Some(current)).appearance(SelectAppearance::Field).width(260.0).disabled(true).build(&t.kit, floating);
    }
    let choices = s.device_choices(mic);
    // Anomaly returns an index in this exact list. Keep backend IDs out of element keys.
    let selected = choices.iter().position(|d| preferred.is_some_and(|p| d.id == p.id)).map_or(0, |i| i + 1);
    let options = device_options(DEVICE_DEFAULT, &choices);
    let names = options.iter().map(SelectOption::label).collect::<Vec<_>>();
    anomaly_rune_ui::SettingsSelect::new(key, if mic { "Microphone" } else { "Speaker" }, &names, selected)
        .open(m.call.device_select == Some(mic), move |s: &mut Teams, open| {
            if open { s.toggle_device_select(mic) } else { s.m.write().call.device_select = None }
        })
        .on_select(move |s, i| {
            if i == 0 {
                s.choose_preferred_device(mic, None);
            } else if let Some(device) = choices.get(i - 1) {
                s.choose_preferred_device(mic, Some(&device.id));
            }
        })
        .build(t.paint(), floating)
}
