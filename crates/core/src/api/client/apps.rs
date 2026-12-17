//! Submit a new package for review. Omitting requiresReview can publish
//! immediately for an administrator, so there is no direct-publish option.
use super::{consts, Change, TeamsClient};
use anyhow::{bail, Context, Result};

impl TeamsClient {
    pub async fn submit_app_for_review(&self, id: uuid::Uuid, zip: Vec<u8>) -> Result<()> {
        self.write_guard("submitting an app for review", Change::Other)?;
        let token = self.tokens.token(consts::RES_GRAPH).await
            .context("Sign in again before submitting an app. No package was sent.")?;
        // Never replay a private package at a redirect target.
        let client = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build()?;
        let base = "https://graph.microsoft.com";
        #[cfg(feature = "test-service")]
        let (base, client) = match self.test_service.as_deref() {
            Some(stub) => (stub, self.http.clone()),
            None => (base, client),
        };
        let url = format!("{base}/v1.0/appCatalogs/teamsApps?requiresReview=true");
        const UNKNOWN: &str = "Microsoft did not confirm the submission. Check with your admin before trying again.";
        let response = client.post(url).bearer_auth(token)
            .header("Content-Type", "application/zip").body(zip)
            .timeout(std::time::Duration::from_secs(60))
            .send().await.context(UNKNOWN)?;
        let status = response.status();
        match status.as_u16() {
            401 => bail!("Microsoft rejected this sign-in. Sign in again before submitting."),
            403 => bail!("Microsoft denied the submission. Ask your admin about custom app uploads and the AppCatalog.Submit permission."),
            409 => bail!("This app ID is already in the catalog. Ask your admin to update the existing app."),
            413 => bail!("Microsoft rejected the package size. Reduce the ZIP size and try again."),
            429 => bail!("Microsoft is limiting submissions. Wait a few minutes and try again."),
            _ => {}
        }
        // Graph can include a validation error even in an HTTP 200 response.
        let body: serde_json::Value = response.json().await.context(UNKNOWN)?;
        if status.is_client_error() || (status.is_success() && body.get("error").is_some()) {
            let message = body["error"]["message"].as_str().unwrap_or("Check the app manifest and try again.");
            bail!("Microsoft rejected this package ({status}). {message}");
        }
        let external = body["externalId"].as_str().and_then(|value| uuid::Uuid::parse_str(value).ok());
        if !status.is_success() || external != Some(id) || body["id"].as_str().is_none_or(str::is_empty) {
            bail!(UNKNOWN);
        }
        Ok(())
    }
}
