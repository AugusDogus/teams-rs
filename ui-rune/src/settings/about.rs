//! Version and update state from the same build and worker that own installation.
use anomaly_rune_ui::{AboutPane, Channel, UpdateStatus};
#[cfg(all(feature = "desktop-launch", not(feature = "canary")))]
use anomaly_rune_ui::{Segmented, SettingsRow};
use rune::{El, Pixels, SurfaceFit, el};

use crate::{icons, look::Look, prefs::UpdateChannel, state::Teams};

fn mark() -> El {
    thread_local! {
        static ICON: Pixels = {
            let pixels = Pixels::new();
            if let Ok(image) = image::load_from_memory(include_bytes!("../../../assets/branding/icons/128.png")) {
                let rgba = image.to_rgba8();
                pixels.set(rgba.width(), rgba.height(), rgba.into_raw());
            }
            pixels
        };
    }
    ICON.with(|icon| el().size(64.0, 64.0).pixels_fit(icon, SurfaceFit::Fit).a11y_hidden())
}

pub(super) fn view(s: &Teams, t: &Look) -> El {
    let packaged = cfg!(all(feature = "desktop-launch", not(feature = "canary")));
    let version = env!("CARGO_PKG_VERSION");
    let name = if cfg!(target_arch = "wasm32") { "Teams web demo" } else { "Teams" };
    let pill = if !packaged {
        Channel::Dev
    } else if UpdateChannel::from_version(version) == UpdateChannel::Nightly {
        Channel::Nightly
    } else {
        Channel::Beta
    };
    let pane = AboutPane::new(name, version)
        .mark(mark())
        .channel(pill)
        .update_icon(&icons::DOWNLOAD)
        .copy_version(t.paint(), &s.ui.settings.version_copy, |s: &mut Teams| &mut s.ui.settings.version_copy, |_, _| {});
    #[cfg(all(feature = "desktop-launch", not(feature = "canary")))]
    let pane = {
        let selected = s.m.read().prefs.effective_update_channel(version);
        let index = UpdateChannel::ALL.iter().position(|c| *c == selected);
        let control = Segmented::new("update-channel", &UpdateChannel::ALL.map(UpdateChannel::label), index)
            .label("Release channel")
            .fit()
            .on_pick(|s: &mut Teams, index, tx| {
                let Some(&channel) = UpdateChannel::ALL.get(index) else { return };
                tx.instant();
                s.m.write().prefs.update_channel = Some(channel);
                s.prefs_changed();
                crate::updates::switch_channel(s, channel, tx);
            })
            .build(t.paint());
        pane.update_row(
            SettingsRow::new("update-channel-row", "Release channel")
                .description("Stay on benchmarked production builds or opt into automated nightly builds.")
                .control(control)
                .build(t.paint()),
        )
    };
    #[cfg(all(feature = "desktop-launch", not(feature = "canary")))]
    if let Some(updater) = &s.ui.settings.updater {
        return updater.show(pane, s).build(t.paint());
    }
    let reason = if cfg!(target_arch = "wasm32") {
        "Reload the demo to get the latest version"
    } else if packaged {
        "Updates are off in this window"
    } else {
        "This build updates manually"
    };
    pane.update(UpdateStatus::Disabled { reason: reason.into() }).build(t.paint())
}
