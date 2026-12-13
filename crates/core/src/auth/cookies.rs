//! Read and update the browser's Netscape cookie jar for silent Microsoft sign-in.

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use reqwest::header::{HeaderMap, HeaderValue, SET_COOKIE};

#[derive(PartialEq, Eq)]
struct Key<'a> {
    domain: &'a str,
    path: &'a str,
    name: &'a str,
}

struct Cookie<'a> {
    key: Key<'a>,
    value: &'a str,
    domain_cookie: bool,
    secure: bool,
    http_only: bool,
    expires: Option<i64>,
    same_site: Option<&'static str>,
}

fn same_site(value: &str) -> Option<&'static str> {
    ["None", "Lax", "Strict"].into_iter().find(|mode| mode.eq_ignore_ascii_case(value))
}

impl<'a> Cookie<'a> {
    fn from_row(row: &'a str) -> Option<Self> {
        let http_only = row.starts_with("#HttpOnly_");
        let row = row.strip_prefix("#HttpOnly_").unwrap_or(row);
        if row.starts_with('#') {
            return None;
        }
        // WebKitGTK adds SameSite after the seven standard Netscape fields.
        let mut fields = row.split('\t');
        let domain = fields.next()?;
        let flag = fields.next()?;
        let path = fields.next()?;
        let secure = fields.next()?;
        let expires = fields.next()?.parse::<i64>().ok()?;
        let name = fields.next()?;
        let value = fields.next()?;
        Some(Self {
            key: Key { domain: domain.trim_start_matches('.'), path, name },
            value,
            domain_cookie: flag == "TRUE",
            secure: secure == "TRUE",
            http_only,
            expires: (expires != 0).then_some(expires),
            same_site: fields.next().and_then(same_site),
        })
    }

    fn from_header(header: &'a str, request: &'a reqwest::Url, now: i64) -> Option<Self> {
        let host = request.host_str()?;
        let mut parts = header.split(';').map(str::trim);
        let (name, value) = parts.next()?.split_once('=')?;
        let (name, value) = (name.trim(), value.trim());
        if !valid_pair(name, value) {
            return None;
        }
        let default_path = request.path().rsplit_once('/').map_or("/", |(parent, _)| {
            if parent.is_empty() { "/" } else { parent }
        });
        let mut cookie = Self {
            key: Key { domain: host, path: default_path, name },
            value,
            domain_cookie: false,
            secure: false,
            http_only: false,
            expires: None,
            same_site: None,
        };
        let mut max_age = None;
        for part in parts {
            let (attr, value) = part.split_once('=').unwrap_or((part, ""));
            let value = value.trim();
            match attr.trim().to_ascii_lowercase().as_str() {
                "domain" => {
                    let domain = value.trim_start_matches('.');
                    if !domain_matches(host, domain, true) {
                        return None;
                    }
                    cookie.key.domain = domain;
                    cookie.domain_cookie = true;
                }
                "path" if value.starts_with('/') && !value.contains('\t') => cookie.key.path = value,
                "secure" => cookie.secure = true,
                "httponly" => cookie.http_only = true,
                "samesite" => cookie.same_site = same_site(value),
                "max-age" => max_age = value.parse::<i64>().ok(),
                "expires" => {
                    // Microsoft also uses the Netscape date with hyphens and a four-digit year.
                    cookie.expires = httpdate::parse_http_date(value)
                        .or_else(|_| httpdate::parse_http_date(&value.replace('-', " ")))
                        .ok().map(unix_seconds);
                }
                _ => {}
            }
        }
        if let Some(age) = max_age {
            cookie.expires = Some(now.saturating_add(age));
        }
        Some(cookie)
    }

    fn valid_at(&self, now: i64) -> bool {
        self.expires.is_none_or(|expires| expires > now)
    }

    fn row(&self, previous_same_site: Option<&'static str>) -> String {
        let flag = |on| if on { "TRUE" } else { "FALSE" };
        let http_only = if self.http_only { "#HttpOnly_" } else { "" };
        let dot = if self.domain_cookie { "." } else { "" };
        let mut row = format!("{http_only}{dot}{}\t{}\t{}\t{}\t{}\t{}\t{}", self.key.domain.to_ascii_lowercase(),
            flag(self.domain_cookie), self.key.path, flag(self.secure), self.expires.unwrap_or(0), self.key.name, self.value);
        if let Some(same_site) = self.same_site.or(previous_same_site) {
            row.push('\t');
            row.push_str(same_site);
        }
        row
    }
}

fn valid_pair(name: &str, value: &str) -> bool {
    !name.is_empty() && name.bytes().all(|b| b.is_ascii_graphic() && !b"()<>@,;:\\\"/[]?={}".contains(&b))
        && value.bytes().all(|b| b.is_ascii_graphic() && b != b';')
}

fn domain_matches(host: &str, domain: &str, domain_cookie: bool) -> bool {
    host.eq_ignore_ascii_case(domain) || (domain_cookie && domain.eq_ignore_ascii_case("microsoftonline.com"))
}

fn path_matches(request: &str, cookie: &str) -> bool {
    request == cookie || request.strip_prefix(cookie).is_some_and(|rest| cookie.ends_with('/') || rest.starts_with('/'))
}

fn unix_seconds(time: SystemTime) -> i64 {
    time.duration_since(UNIX_EPOCH).map_or(-1, |elapsed| elapsed.as_secs() as i64)
}

#[cfg(unix)]
pub(super) fn login_scratch() -> Result<tempfile::TempDir> {
    use std::os::unix::fs::PermissionsExt as _;
    anyhow::ensure!(crate::store::persists(), "sign-in requires the live copy");
    tempfile::Builder::new().permissions(std::fs::Permissions::from_mode(0o700))
        .tempdir().context("creating a private directory for sign-in")
}

fn read_jar<'a>(path: &Path, candidate: Option<&'a str>) -> Result<Cow<'a, str>> {
    match candidate {
        Some(jar) => Ok(Cow::Borrowed(jar)),
        None => std::fs::read_to_string(path).map(Cow::Owned).context("reading the saved login cookies"),
    }
}

pub(super) fn request_header(path: &Path, request: &reqwest::Url, candidate: Option<&str>) -> Result<String> {
    let jar = read_jar(path, candidate)?;
    Ok(matching_cookies(&jar, request, unix_seconds(SystemTime::now())))
}

fn matching_cookies(jar: &str, request: &reqwest::Url, now: i64) -> String {
    let mut cookies: Vec<_> = jar.lines().filter_map(Cookie::from_row).filter(|cookie| {
        cookie.valid_at(now) && valid_pair(cookie.key.name, cookie.value)
            && request.host_str().is_some_and(|host| domain_matches(host, cookie.key.domain, cookie.domain_cookie))
            && path_matches(request.path(), cookie.key.path)
            && (!cookie.secure || request.scheme() == "https")
    }).collect();
    cookies.sort_by_key(|cookie| std::cmp::Reverse(cookie.key.path.len()));
    cookies.iter().map(|cookie| format!("{}={}", cookie.key.name, cookie.value)).collect::<Vec<_>>().join("; ")
}

/// Only a completed interactive sign-in can replace the whole account.
/// A silent renewal updates cookies in the saved account instead.
pub(super) struct Renewal {
    path: PathBuf,
    request: reqwest::Url,
    headers: Vec<HeaderValue>,
    received: i64,
    candidate: Option<String>,
}

impl Renewal {
    pub(super) fn new(path: PathBuf, request: reqwest::Url, headers: &HeaderMap, candidate: Option<String>) -> Self {
        Self { path, request, headers: headers.get_all(SET_COOKIE).iter().cloned().collect(), received: unix_seconds(SystemTime::now()), candidate }
    }

    pub(super) fn persist(self) {
        if let Err(error) = self.save() {
            log::warn!("could not save renewed login cookies: {error:#}; sign in again if silent renewal stops working");
        }
    }

    pub(super) fn save(&self) -> Result<()> {
        if (self.headers.is_empty() && self.candidate.is_none()) || !crate::store::persists() {
            return Ok(());
        }
        let jar = read_jar(&self.path, self.candidate.as_deref())?;
        let mut rows: Vec<_> = jar.lines().map(str::to_owned).collect();
        for header in &self.headers {
            let Some(cookie) = header.to_str().ok().and_then(|header| Cookie::from_header(header, &self.request, self.received)) else { continue };
            let mut previous_same_site = None;
            rows.retain(|row| Cookie::from_row(row).is_none_or(|old| {
                let replaced = old.key.name == cookie.key.name && old.key.path == cookie.key.path
                    && old.key.domain.eq_ignore_ascii_case(cookie.key.domain);
                if replaced {
                    previous_same_site = old.same_site.or(previous_same_site);
                }
                !replaced
            }));
            if cookie.valid_at(self.received) {
                rows.push(cookie.row(previous_same_site));
            }
        }
        let updated = format!("{}\n", rows.join("\n"));
        if self.candidate.is_some() || updated != jar {
            if let Some(parent) = self.path.parent() {
                std::fs::create_dir_all(parent).context("creating the sign-in directory")?;
            }
            crate::store::write_private_atomic(&self.path, updated.as_bytes()).context("replacing the login cookie jar")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOST: &str = "login.microsoftonline.com";
    const JAR: &str = concat!(
        "# Netscape HTTP Cookie File\n",
        "#HttpOnly_.login.microsoftonline.com\tTRUE\t/\tTRUE\t2000000000\tAUTH\told\tNone\n",
        ".login.microsoftonline.com\tTRUE\t/\tTRUE\t2000000000\tGONE\told\tLax\n",
        "login.microsoftonline.com\tFALSE\t/\tTRUE\t1\tEXPIRED\told\n",
        "login.microsoftonline.com.attacker.invalid\tTRUE\t/\tTRUE\t0\tUNRELATED\tx\n",
        "login.microsoftonline.com\tFALSE\t/other\tTRUE\t0\tOTHER_PATH\tx\n",
    );

    fn authorize() -> reqwest::Url {
        format!("https://{HOST}/common/oauth2/v2.0/authorize").parse().unwrap()
    }

    fn renewal(path: PathBuf) -> Renewal {
        let mut headers = HeaderMap::new();
        for header in [
            "AUTH=new; Domain=.login.microsoftonline.com; Path=/; Secure; HttpOnly; Expires=Wed, 01-Jan-2042 00:00:00 GMT",
            "GONE=old; Domain=.login.microsoftonline.com; Path=/; Max-Age=0; Expires=Wed, 01-Jan-2042 00:00:00 GMT",
            "NEW=more; Path=/common; Secure; Max-Age=300; SameSite=lax",
            "BAD=ignore; Domain=.com; Path=/",
        ] {
            headers.append(SET_COOKIE, HeaderValue::from_static(header));
        }
        let mut renewal = Renewal::new(path, authorize(), &headers, None);
        renewal.received = 1_900_000_000;
        renewal
    }

    #[test]
    fn cancelled_sign_in_keeps_the_saved_account_and_success_replaces_it_whole() {
        let _exclusive = crate::store::READ_ONLY_TESTS.lock().unwrap();
        let path = crate::store::test_dirs().join("cache/auth-cancel-test.txt");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, JAR).unwrap();
        let candidate = "login.microsoftonline.com\tFALSE\t/\tTRUE\t0\tNEW\tfixture\n";
        let attempt = || Renewal::new(path.clone(), authorize(), &HeaderMap::new(), Some(candidate.into()));
        assert_eq!(request_header(&path, &authorize(), Some(candidate)).unwrap(), "NEW=fixture");
        drop(attempt());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), JAR);
        attempt().save().unwrap();
        let expected = if crate::store::persists() { candidate } else { JAR };
        assert_eq!(std::fs::read_to_string(&path).unwrap(), expected);
    }

    #[test]
    fn cookie_renewal_merges_all_headers_and_respects_no_persist() {
        let _exclusive = crate::store::READ_ONLY_TESTS.lock().unwrap();
        let path = crate::store::test_dirs().join("cache/auth-cookies-test.txt");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, JAR).unwrap();
        renewal(path.clone()).save().unwrap();
        let actual = std::fs::read_to_string(&path).unwrap();
        if std::env::var_os("TEAMS_NO_PERSIST").is_some() {
            assert_eq!(actual, JAR);
            return;
        }
        assert_eq!(matching_cookies(JAR, &authorize(), 1_900_000_000), "AUTH=old; GONE=old");
        assert_eq!(matching_cookies(&actual, &authorize(), 1_900_000_000), "NEW=more; AUTH=new");
        assert!(actual.contains("#HttpOnly_.login.microsoftonline.com\tTRUE\t/\tTRUE\t2272147200\tAUTH\tnew\tNone\n"));
        assert!(actual.contains("\tNEW\tmore\tLax\n"));
        assert!(!actual.contains("\tGONE\t"));
        assert!(actual.contains("\tUNRELATED\t") && actual.contains("\tOTHER_PATH\t"));
        assert!(!actual.contains("\tBAD\t"));
        assert_eq!(matching_cookies(&actual, &authorize(), 1_900_000_301), "AUTH=new");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            assert_eq!(std::fs::metadata(path).unwrap().permissions().mode() & 0o777, 0o600);
        }

        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "auth::cookies::tests::cookie_renewal_merges_all_headers_and_respects_no_persist"])
            .env("TEAMS_NO_PERSIST", "1")
            .status().unwrap();
        assert!(status.success());
    }
}
