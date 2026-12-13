//! Open VSX, where VS Code themes live: a search for theme extensions, and
//! the download of one, as Nimbus does it.

use anyhow::{bail, Context as _, Result};

#[derive(Clone, Debug, PartialEq)]
pub struct Extension {
    pub namespace: String,
    pub name: String,
    pub display_name: String,
    pub description: String,
    pub downloads: u64,
    pub download_url: String,
}

const SEARCH_LIMIT: usize = 512 * 1024;
const EXTENSION_LIMIT: usize = 20 * 1024 * 1024;

#[cfg(target_arch = "wasm32")]
fn http() -> Result<reqwest::Client> {
    bail!("Installing themes requires the desktop app")
}

#[cfg(not(target_arch = "wasm32"))]
fn http() -> Result<reqwest::Client> {
    reqwest::Client::builder().timeout(std::time::Duration::from_secs(20)).build().context("building the Open VSX client")
}

async fn fetch(url: &str, limit: usize) -> Result<Vec<u8>> {
    let resp = http()?.get(url).send().await.context("Open VSX could not be reached. Check your connection and try again.")?;
    if !resp.status().is_success() {
        bail!("Open VSX could not complete the request (HTTP {}). Try again shortly.", resp.status().as_u16());
    }
    if resp.content_length().is_some_and(|n| n as usize > limit) {
        bail!("The Open VSX response exceeds the import size limit. Try a smaller extension or import a theme JSON file.");
    }
    let bytes = resp.bytes().await.context("reading from Open VSX")?;
    if bytes.len() > limit {
        bail!("The Open VSX response exceeds the import size limit. Try a smaller extension or import a theme JSON file.");
    }
    Ok(bytes.to_vec())
}

/// Theme extensions matching `query`, by relevance, at most twelve.
pub async fn search(query: &str) -> Result<Vec<Extension>> {
    let url = reqwest::Url::parse_with_params(
        "https://open-vsx.org/api/-/search",
        &[("query", query.trim()), ("category", "Themes"), ("size", "12"), ("sortBy", "relevance")],
    )
    .context("building the search address")?;
    let bytes = fetch(url.as_str(), SEARCH_LIMIT).await?;
    let v: serde_json::Value = serde_json::from_slice(&bytes).context("Open VSX returned an unreadable search result. Try again shortly.")?;
    let list = v.get("extensions").and_then(|e| e.as_array()).context("Open VSX returned an unreadable search result. Try again shortly.")?;
    Ok(list
        .iter()
        .filter_map(|e| {
            let download = e.pointer("/files/download")?.as_str()?.to_string();
            // Only Open VSX's own API hands out archives.
            if !download.starts_with("https://open-vsx.org/api/") {
                return None;
            }
            Some(Extension {
                namespace: e.get("namespace")?.as_str()?.to_string(),
                name: e.get("name")?.as_str()?.to_string(),
                display_name: e.get("displayName").and_then(|d| d.as_str()).unwrap_or("").to_string(),
                description: e.get("description").and_then(|d| d.as_str()).unwrap_or("").chars().take(200).collect(),
                downloads: e.get("downloadCount").and_then(|d| d.as_u64()).unwrap_or(0),
                download_url: download,
            })
        })
        .take(12)
        .collect())
}

/// The extension's archive.
pub async fn download(extension: &Extension) -> Result<Vec<u8>> {
    if !extension.download_url.starts_with("https://open-vsx.org/api/") {
        bail!("This extension has an invalid download address. Search again and retry.");
    }
    fetch(&extension.download_url, EXTENSION_LIMIT).await
}
