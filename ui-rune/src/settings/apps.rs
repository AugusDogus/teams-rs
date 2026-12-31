//! Preview locally, then submit exactly the reviewed bytes for organization approval.
use std::io::{Cursor, Read};
use std::path::Path;

use anomaly_rune_ui::{Button, ButtonTone, Callout, FactRow, SettingsSection};
use rune::{El, FileDialogOptions, Tx, row};
use teams_core::api::Change;
use uuid::Uuid;

use super::view::setting_row;
use crate::{Teams, look::Look};

#[derive(Default)]
pub(super) enum Submission {
    #[default]
    Idle,
    Reading(Uuid),
    Review(Package),
    Sending(Package),
    Submitted,
    Failed(String),
}

impl Submission {
    pub(super) fn close(&mut self) {
        if !matches!(self, Self::Sending(_)) {
            *self = Self::Idle;
        }
    }
}

pub(super) struct Package {
    name: String,
    version: String,
    id: Uuid,
    bytes: Vec<u8>,
}

impl Package {
    fn read(path: &Path) -> Result<Self, &'static str> {
        // Bound both the file and the inflated manifest. No archive entries
        // are extracted to disk or run, including icons and linked content.
        const MAX_ZIP: u64 = 10 * 1024 * 1024;
        const MAX_MANIFEST: u64 = 1024 * 1024;
        const FILE: &str = "Couldn’t read the ZIP. Choose a local file you can open.";
        const MANIFEST: &str = "Choose a Teams ZIP with manifest.json at the top level.";
        const INVALID: &str = "Check the app ID, short name and version in manifest.json, then choose the corrected ZIP.";
        if !path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("zip")) {
            return Err(MANIFEST);
        }
        if !path.is_file() { return Err(FILE); }
        let mut bytes = Vec::new();
        std::fs::File::open(path).map_err(|_| FILE)?.take(MAX_ZIP + 1).read_to_end(&mut bytes).map_err(|_| FILE)?;
        if bytes.len() as u64 > MAX_ZIP { return Err("Choose a Teams app package no larger than 10 MB."); }
        let mut json = Vec::new();
        {
            let mut zip = zip::ZipArchive::new(Cursor::new(&bytes)).map_err(|_| MANIFEST)?;
            zip.by_name("manifest.json").map_err(|_| MANIFEST)?
                .take(MAX_MANIFEST + 1).read_to_end(&mut json).map_err(|_| MANIFEST)?;
        }
        if json.len() as u64 > MAX_MANIFEST { return Err("Reduce manifest.json to 1 MB or less and try again."); }
        let value: serde_json::Value = serde_json::from_slice(json.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&json)).map_err(|_| INVALID)?;
        let field = |value: &serde_json::Value, max| {
            value.as_str().map(str::trim).filter(|s| !s.is_empty() && s.len() <= max && !s.contains(char::is_control))
                .map(str::to_owned).ok_or(INVALID)
        };
        let name = field(&value["name"]["short"], 128)?;
        let version = field(&value["version"], 64)?;
        let id = Uuid::parse_str(value["id"].as_str().ok_or(INVALID)?).map_err(|_| INVALID)?;
        Ok(Self { name, version, id, bytes })
    }
}

fn blocked(s: &Teams) -> Option<&'static str> {
    if s.m.read().prefs.streamer_mode {
        Some("Turn off streamer mode to review and submit a package.")
    } else if !s.svc.live() || !s.svc.permits(Change::Other) {
        Some("Choose and submit a package in the signed-in live desktop app.")
    } else {
        None
    }
}

fn choose(s: &mut Teams, tx: &mut Tx) {
    if blocked(s).is_some()
        || s.ui.settings.choosing_app
        || matches!(s.ui.settings.submission, Submission::Sending(_) | Submission::Reading(_))
    {
        return;
    }
    s.ui.settings.choosing_app = true;
    let options = FileDialogOptions::new().filter("Teams app package", &["zip"]).confirm_label("Review");
    tx.open_file(options, |s: &mut Teams, result, _| {
        s.ui.settings.choosing_app = false;
        if s.ui.settings.page != Some(super::SettingsPage::Apps) || blocked(s).is_some()
            || matches!(s.ui.settings.submission, Submission::Sending(_) | Submission::Reading(_)) {
            return;
        }
        let path = match result {
            Ok(Some(path)) => path,
            Ok(None) => return,
            Err(_) => {
                s.ui.settings.submission = Submission::Failed("The file picker didn’t open. Try choosing the ZIP again.".into());
                return;
            }
        };
        let request = Uuid::new_v4();
        s.ui.settings.submission = Submission::Reading(request);
        s.svc.spawn(move |_| async move {
            tokio::task::spawn_blocking(move || Package::read(&path)).await
                .unwrap_or(Err("Couldn’t inspect the app. Choose the ZIP again."))
        }, move |s, result, _| {
            if !matches!(s.ui.settings.submission, Submission::Reading(id) if id == request) { return false; }
            s.ui.settings.submission = match result {
                Ok(package) => Submission::Review(package),
                Err(error) => Submission::Failed(error.into()),
            };
            true
        });
    });
}

fn submit(s: &mut Teams) {
    if blocked(s).is_some() || s.ui.settings.page != Some(super::SettingsPage::Apps)
        || !matches!(s.ui.settings.submission, Submission::Review(_)) {
        return;
    }
    let Submission::Review(mut package) = std::mem::replace(&mut s.ui.settings.submission, Submission::Idle) else { return };
    let id = package.id;
    let bytes = std::mem::take(&mut package.bytes);
    s.ui.settings.submission = Submission::Sending(package);
    s.svc.spawn(move |client| async move {
        client.submit_app_for_review(id, bytes).await
    }, |s, result, _| {
        let visible = s.ui.settings.page == Some(super::SettingsPage::Apps);
        s.ui.settings.submission = match result {
            Ok(()) => {
                if !visible { s.notify("App submitted for admin review."); }
                Submission::Submitted
            }
            Err(error) => {
                if !visible { s.notify("App submission wasn’t confirmed. See Settings → Apps for details."); }
                Submission::Failed(error.to_string())
            }
        };
        true
    });
}

pub(super) fn view(s: &Teams, t: &Look) -> El {
    let p = t.paint();
    let state = &s.ui.settings.submission;
    let permission = blocked(s);
    let sending = matches!(state, Submission::Sending(_));
    let choosing_or_reading = s.ui.settings.choosing_app || matches!(state, Submission::Reading(_));
    let control = Button::new("Choose ZIP")
        .icon(&crate::icons::UPLOAD)
        .key("app-choose")
        .disabled(permission.is_some() || sending)
        .busy(choosing_or_reading)
        .on_press_tx(choose)
        .build(p);
    let description = permission.unwrap_or("Review a new Teams app package locally, then send it to your organization’s admins for approval.");
    let upload = setting_row(s, t, "row-upload-app", "Submit an app to your org", description, control);
    let section = SettingsSection::new("manage-apps", "Manage your apps").row(upload);
    let section = match state {
        Submission::Review(package) | Submission::Sending(package) if permission.is_none() => {
            let fields = [
                ("app-name", "App", package.name.clone()),
                ("app-version", "Version", package.version.clone()),
                ("app-id", "App ID", package.id.to_string()),
            ];
            let facts = fields.into_iter().map(|(key, label, value)| FactRow::new(key, label, value).wrap(true).build(p));
            let actions = row().w_full().px(16.0).py(12.0).justify_end().gap(8.0)
                .child(Button::new("Cancel").key("app-cancel").disabled(sending).on_press(|s: &mut Teams| s.ui.settings.submission.close()).build(p))
                .child(Button::new("Submit for review").key("app-submit").tone(ButtonTone::Primary).busy(sending).on_press(submit).build(p));
            section.rows(facts).row(actions)
        }
        Submission::Submitted => section.below(Callout::success("app-submitted", "Submitted for admin review")
            .description("Your organization decides whether to publish the app.").role("status").build(p)),
        Submission::Failed(why) if !t.streamer => section.below(crate::notice::error_callout(s, why, "app-error", "app-copy-error", t)),
        _ => section,
    };
    section.build(p).w_full()
}
