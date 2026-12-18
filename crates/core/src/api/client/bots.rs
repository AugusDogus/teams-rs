//! A personal app's display name and image belong to the app definition.
//! Its reply policy belongs to the matching bot, whose ID can differ from the app ID.
use std::collections::{HashMap, HashSet};

use anyhow::{Context, Result};
use serde::Deserialize;

use super::{TeamsClient, consts};

#[derive(Clone, Debug, PartialEq)]
pub struct BotProfile {
    pub name: String,
    pub icon: Option<BotIcon>,
    pub notification_only: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum BotIcon {
    Object(String),
    Cdn(String),
}

impl BotIcon {
    fn parse(src: &str) -> Option<Self> {
        let url = reqwest::Url::parse(src).ok()?;
        if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() || url.port().is_some() {
            return None;
        }
        let host = url.host_str()?;
        if matches!(host, "statics.teams.cdn.office.net" | "teams.public.onecdn.static.microsoft" | "res.cdn.office.net") {
            return Some(Self::Cdn(url.to_string()));
        }
        // Never authenticate to a URL supplied by an app. Use the fixed AMS gateway.
        if !host.ends_with(".asyncgw.teams.microsoft.com") && !host.ends_with(".asm.skype.com") {
            return None;
        }
        let (_, rest) = url.path().strip_prefix("/v1/")?.split_once("objects/")?;
        let id = rest.split('/').next()?;
        (!id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')))
            .then(|| Self::Object(id.to_owned()))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct App {
    name: Option<String>,
    large_image_url: Option<String>,
    small_image_url: Option<String>,
    bots: Option<Vec<Bot>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Bot {
    id: Option<String>,
    is_notification_only: Option<bool>,
}

fn profiles(apps: Vec<App>) -> HashMap<String, BotProfile> {
    let mut profiles = HashMap::new();
    let mut ambiguous = HashSet::new();
    for app in apps {
        let Some(name) = app.name.as_deref().map(str::trim).filter(|s| !s.is_empty()) else { continue };
        for bot in app.bots.into_iter().flatten() {
            let Some(id) = bot.id.filter(|id| !id.trim().is_empty()) else { continue };
            let mri = format!("28:{id}");
            let profile = BotProfile {
                name: name.to_owned(),
                icon: [app.large_image_url.as_deref(), app.small_image_url.as_deref()].into_iter().flatten().find_map(BotIcon::parse),
                notification_only: bot.is_notification_only == Some(true),
            };
            if profiles.insert(mri.clone(), profile).is_some() {
                ambiguous.insert(mri);
            }
        }
    }
    // Shared bots need an app ID to disambiguate. A guess could block replies to the wrong app.
    profiles.retain(|mri, _| !ambiguous.contains(mri));
    profiles
}

impl TeamsClient {
    pub async fn installed_bots(&self) -> Result<HashMap<String, BotProfile>> {
        let url = format!("{}/api/mt/{}/beta/users/apps/entitlements", self.api_base(), consts::REGION);
        let token = self.tokens.token(consts::RES_MT).await?;
        let apps = self.http.get(url).bearer_auth(token)
            .header("behavioroverride", "redirectAs404")
            .send().await.context("fetching installed Teams apps")?
            .error_for_status().context("Teams rejected the installed apps request")?
            .json().await.context("reading installed Teams apps")?;
        Ok(profiles(apps))
    }
}

#[cfg(test)]
#[path = "bots_tests.rs"]
mod tests;
