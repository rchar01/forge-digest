use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail, ensure};
use serde::Deserialize;
use serde_json::Value;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc2822;
use ureq::Agent;
use ureq::http::{HeaderMap, HeaderValue, Request};
use url::Url;

use crate::config::{Account, Provider};
use crate::state::read_token;

pub struct Page {
    pub rows: Vec<Value>,
    pub more: bool,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum ResponseKind {
    List,
    BranchTip,
    GithubComparison,
}

pub trait Fetch {
    fn get(&mut self, url: Url, limit: usize, kind: ResponseKind) -> Result<Page>;
}

pub struct Client<'a> {
    account: &'a Account,
    agent: Agent,
    token: Option<String>,
    pub retry_after: Option<i64>,
    pub unauthorized: bool,
}

impl<'a> Client<'a> {
    pub fn new(account: &'a Account) -> Result<Self> {
        let token = account
            .token_file
            .as_deref()
            .map(read_token)
            .transpose()
            .context("cannot read token_file")?;
        let agent = Agent::config_builder()
            .https_only(true)
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(30)))
            .user_agent(concat!("forge-digest/", env!("CARGO_PKG_VERSION")))
            .build()
            .into();
        Ok(Self {
            account,
            agent,
            token,
            retry_after: None,
            unauthorized: false,
        })
    }
}

fn header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name)?.to_str().ok()
}

fn more_pages(headers: &HeaderMap, count: usize, limit: usize) -> bool {
    // Never follow a server-supplied URL with a token. The next request is
    // built locally from the same endpoint and the next numeric page.
    if let Some(page) = header(headers, "x-next-page") {
        return !page.is_empty();
    }
    if headers.contains_key("link") {
        return headers.get_all("link").iter().any(|link| {
            link.to_str()
                .is_ok_and(|s| s.contains("rel=\"next\"") || s.contains("rel=next"))
        });
    }
    count >= limit
}

fn retry_at(headers: &HeaderMap, status: u16, now: i64) -> Option<i64> {
    if let Some(value) = header(headers, "retry-after") {
        if let Ok(seconds) = value.parse::<u32>() {
            return Some(now + i64::from(seconds));
        }
        if let Ok(date) = OffsetDateTime::parse(value, &Rfc2822) {
            return Some(date.unix_timestamp());
        }
    }
    if header(headers, "x-ratelimit-remaining") == Some("0")
        && let Some(reset) = header(headers, "x-ratelimit-reset").and_then(|v| v.parse().ok())
    {
        return Some(reset);
    }
    (status == 429).then_some(now + 60)
}

impl Client<'_> {
    fn request(&self, url: &Url) -> Result<Request<()>> {
        ensure!(
            url.as_str().starts_with(self.account.api.as_str()),
            "unexpected API destination"
        );
        ensure!(self.retry_after.is_none(), "rate limit reached");
        ensure!(!self.unauthorized, "authorization failed");
        let mut req = Request::get(url.as_str());
        if self.account.provider == Provider::Github {
            req = req.header("Accept", "application/vnd.github+json");
            if self.account.api.host_str() == Some("api.github.com") {
                req = req.header("X-GitHub-Api-Version", "2026-03-10");
            }
        }
        if let Some(token) = &self.token {
            let (name, value) = match self.account.provider {
                Provider::Github => ("Authorization", format!("Bearer {token}")),
                Provider::Forgejo => ("Authorization", format!("token {token}")),
                Provider::Gitlab => ("PRIVATE-TOKEN", token.clone()),
            };
            let mut secret = HeaderValue::from_str(&value)?;
            secret.set_sensitive(true);
            req = req.header(name, secret);
        }
        req.body(()).context("cannot build API request")
    }
}

#[derive(Deserialize)]
struct Comparison {
    commits: Vec<Value>,
}

impl Fetch for Client<'_> {
    fn get(&mut self, url: Url, limit: usize, kind: ResponseKind) -> Result<Page> {
        let req = self.request(&url)?;
        // Avoid including response bodies, headers or private URLs in errors.
        let mut response = self.agent.run(req).map_err(|error| match error {
            ureq::Error::Timeout(_) => anyhow!("HTTPS request timed out"),
            ureq::Error::Rustls(_) | ureq::Error::Tls(_) => anyhow!("TLS verification failed"),
            ureq::Error::HostNotFound => anyhow!("forge host not found"),
            _ => anyhow!("HTTPS request failed"),
        })?;
        let status = response.status().as_u16();
        self.retry_after = retry_at(
            response.headers(),
            status,
            OffsetDateTime::now_utc().unix_timestamp(),
        );
        match status {
            200 => {}
            300..=399 => bail!("redirect refused; check the configured forge URL"),
            401 => {
                self.unauthorized = true;
                bail!("HTTP 401: check token_file");
            }
            403 | 429 if self.retry_after.is_some() => bail!("HTTP {status}: rate limit reached"),
            403 | 404 => bail!("HTTP {status}: check access, repository and token scopes"),
            409 if kind == ResponseKind::BranchTip && self.account.provider != Provider::Gitlab => {
                // Both GitHub and Forgejo use 409 for an empty repository.
                return Ok(Page {
                    rows: Vec::new(),
                    more: false,
                });
            }
            _ => bail!("HTTP {status}"),
        }
        let body = response.body_mut().with_config().limit(16 * 1024 * 1024);
        let rows = match kind {
            ResponseKind::GithubComparison => body.read_json::<Comparison>().map(|c| c.commits),
            _ => body.read_json::<Vec<Value>>(),
        }
        .map_err(|_| anyhow!("invalid or oversized forge response"))?;
        let more = more_pages(response.headers(), rows.len(), limit);
        Ok(Page { rows, more })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    #[test]
    fn authenticated_requests_are_get_only_and_bound_to_one_https_api() {
        for (provider, site, header, value) in [
            (
                "github",
                "https://github.com",
                "authorization",
                "Bearer fixture",
            ),
            (
                "forgejo",
                "https://codeberg.org",
                "authorization",
                "token fixture",
            ),
            (
                "gitlab",
                "https://git.example.org/lab",
                "private-token",
                "fixture",
            ),
        ] {
            let config = Config::parse(&format!(
                "[[accounts]]\nprovider='{provider}'\nurl='{site}'\nrepositories=['a/b']"
            ))
            .unwrap();
            let account = &config.accounts[0];
            let mut client = Client::new(account).unwrap();
            let endpoint = account.api.join("endpoint").unwrap();
            let public = client.request(&endpoint).unwrap();
            assert!(!public.headers().contains_key(header));
            client.token = Some("fixture".to_owned());
            let request = client.request(&endpoint).unwrap();
            assert_eq!(request.method(), "GET");
            assert_eq!(request.headers()[header], value);
            assert!(request.headers()[header].is_sensitive());
            assert!(!format!("{request:?}").contains("fixture"));
            assert!(client.agent.config().https_only());
            assert_eq!(client.agent.config().max_redirects(), 0);
            assert!(
                client
                    .request(&Url::parse("https://other.invalid/").unwrap())
                    .is_err()
            );
            assert!(client.request(&account.site).is_err());
        }
    }

    #[test]
    fn pagination_honors_server_limits_and_last_page() {
        let mut headers = HeaderMap::new();
        assert!(more_pages(&headers, 50, 50));
        headers.insert(
            "link",
            "<https://other.invalid/>; rel=\"next\"".parse().unwrap(),
        );
        assert!(more_pages(&headers, 20, 50));
        headers.insert("link", "<previous>; rel=\"prev\"".parse().unwrap());
        assert!(!more_pages(&headers, 50, 50));
        headers.insert("x-next-page", "3".parse().unwrap());
        assert!(more_pages(&headers, 10, 50));
    }

    #[test]
    fn rate_limits_use_retry_or_reset_time() {
        let mut headers = HeaderMap::new();
        assert_eq!(retry_at(&headers, 403, 100), None);
        assert_eq!(retry_at(&headers, 429, 100), Some(160));
        headers.insert("x-ratelimit-remaining", "0".parse().unwrap());
        headers.insert("x-ratelimit-reset", "250".parse().unwrap());
        assert_eq!(retry_at(&headers, 200, 100), Some(250));
        headers.insert("retry-after", "360".parse().unwrap());
        assert_eq!(retry_at(&headers, 429, 100), Some(460));
    }
}
