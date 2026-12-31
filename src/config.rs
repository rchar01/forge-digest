use std::collections::BTreeSet;
use std::env;
use std::fs::{File, Metadata};
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use rustix::process::geteuid;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::activity::Activity;
use crate::credential::Credential;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    Github,
    Forgejo,
    Gitlab,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, Eq, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum GroupBy {
    #[default]
    Repository,
    Account,
}

#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Notifications {
    pub enabled: bool,
    pub group_by: GroupBy,
    pub issues: bool,
    pub merges: bool,
    pub releases: bool,
    pub tags: bool,
    pub commits: bool,
    pub mentions: bool,
}

impl Default for Notifications {
    fn default() -> Self {
        Self {
            enabled: true,
            group_by: GroupBy::Repository,
            issues: true,
            merges: true,
            releases: true,
            tags: false,
            commits: false,
            mentions: true,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    interval: Option<u64>,
    #[serde(default)]
    notifications: Notifications,
    accounts: Vec<AccountSettings>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AccountSettings {
    provider: Provider,
    name: Option<String>,
    url: Option<String>,
    token_file: Option<PathBuf>,
    pass_entry: Option<String>,
    inbox: Option<bool>,
    #[serde(default)]
    repositories: Vec<RepositoryEntry>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RepositoryEntry {
    Path(String),
    Settings(Repository),
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Repository {
    pub path: String,
    pub issues: Option<bool>,
    pub merges: Option<bool>,
    pub releases: Option<bool>,
    pub tags: Option<bool>,
    pub commits: Option<bool>,
    notify: Option<bool>,
}

pub struct Config {
    pub interval: u64,
    pub notifications: Notifications,
    pub accounts: Vec<Account>,
}

pub struct Account {
    pub provider: Provider,
    pub name: String,
    pub site: Url,
    pub api: Url,
    pub credential: Option<Credential>,
    pub inbox: bool,
    pub repositories: Vec<Repository>,
}

fn home() -> Result<PathBuf> {
    env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .context("set HOME to an absolute path")
}

pub fn xdg(variable: &str, fallback: &str) -> Result<PathBuf> {
    let base = match env::var_os(variable).map(PathBuf::from) {
        Some(path) if path.is_absolute() => path,
        _ => home()?.join(fallback),
    };
    Ok(base.join("forge-digest"))
}

fn token_path(path: PathBuf) -> Result<PathBuf> {
    if path.is_absolute() {
        Ok(path)
    } else if let Ok(relative) = path.strip_prefix("~") {
        Ok(home()?.join(relative))
    } else {
        bail!("token_file must be an absolute path or start with ~/")
    }
}

fn valid_segment(s: &str) -> bool {
    !matches!(s, "" | "." | "..")
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

pub fn valid_repository(s: &str, provider: Provider) -> bool {
    let parts = s.split('/').count();
    (parts == 2 || (provider == Provider::Gitlab && parts > 2)) && s.split('/').all(valid_segment)
}

impl Account {
    fn new(raw: AccountSettings) -> Result<Self> {
        let provider = raw.provider;
        let base = match (raw.url.as_deref(), provider) {
            (Some(url), _) => url,
            (None, Provider::Github) => "https://github.com",
            (None, Provider::Gitlab) => "https://gitlab.com",
            (None, Provider::Forgejo) => bail!("set url for Forgejo, e.g. https://codeberg.org"),
        };
        let mut site = Url::parse(base).context("invalid forge URL")?;
        ensure!(
            site.scheme() == "https"
                && site.has_host()
                && site.username().is_empty()
                && site.password().is_none()
                && site.query().is_none()
                && site.fragment().is_none()
                && !base.contains(['\\', '@'])
                && !base.contains(char::is_whitespace),
            "use an HTTPS forge URL without credentials, query or fragment"
        );
        site.path_segments_mut().unwrap().pop_if_empty().push("");
        let api = match provider {
            Provider::Github if site.as_str() == "https://github.com/" => {
                Url::parse("https://api.github.com/")?
            }
            Provider::Github => site.join("api/v3/")?,
            Provider::Forgejo => site.join("api/v1/")?,
            Provider::Gitlab => site.join("api/v4/")?,
        };
        let name = raw.name.unwrap_or_else(|| site.host_str().unwrap().into());
        ensure!(
            valid_segment(&name) && name.len() <= 100,
            "use letters, digits, dot, dash or underscore for the account name"
        );
        let credential = match (raw.token_file, raw.pass_entry) {
            (None, None) => None,
            (Some(path), None) => Some(Credential::File(token_path(path)?)),
            (None, Some(entry)) => {
                ensure!(
                    !entry.starts_with('-') && entry.split('/').all(valid_segment),
                    "pass_entry must be a relative Pass name using letters, digits, dot, dash, underscore or slash"
                );
                Some(Credential::Pass(entry))
            }
            (Some(_), Some(_)) => bail!("choose either pass_entry or token_file for one account"),
        };
        // A repository token does not imply consent to collect unrelated
        // activity from the account-wide inbox.
        let inbox = raw
            .inbox
            .unwrap_or(credential.is_some() && raw.repositories.is_empty());
        ensure!(
            !inbox || credential.is_some(),
            "{name}: inbox requires pass_entry or token_file"
        );
        ensure!(
            inbox || !raw.repositories.is_empty(),
            "{name}: enable the inbox or select repositories"
        );
        let repositories: Vec<_> = raw
            .repositories
            .into_iter()
            .map(|entry| match entry {
                RepositoryEntry::Path(path) => Repository {
                    path,
                    ..Repository::default()
                },
                RepositoryEntry::Settings(repo) => repo,
            })
            .collect();
        let mut unique = BTreeSet::new();
        for repo in &repositories {
            ensure!(
                valid_repository(&repo.path, provider),
                "{name}: expected an owner/repository path"
            );
            // All three forges resolve paths case-insensitively. A second
            // spelling must not bypass a mute or start a second checkpoint.
            ensure!(
                unique.insert(repo.path.to_ascii_lowercase()),
                "{name}: duplicate repository"
            );
        }
        Ok(Self {
            provider,
            name,
            site,
            api,
            credential,
            inbox,
            repositories,
        })
    }
}

impl Config {
    pub fn popup_items(&self, mut items: Vec<Activity>) -> Vec<Activity> {
        if !self.notifications.enabled {
            return Vec::new();
        }
        // An inbox thread can name a selected repository but still belongs
        // to the independently enabled account inbox.
        items.retain(|item| {
            item.kind.is_inbox()
                || self
                    .accounts
                    .iter()
                    .find(|a| a.name == item.account)
                    .and_then(|a| a.repositories.iter().find(|r| r.path == item.repository))
                    .is_some_and(|r| r.notify != Some(false))
        });
        items
    }

    pub fn load(path: Option<&Path>) -> Result<Self> {
        let path = match path {
            Some(p) => p.to_owned(),
            None => xdg("XDG_CONFIG_HOME", ".config")?.join("config.toml"),
        };
        let mut file = File::open(&path).with_context(|| {
            format!("cannot read {} (see examples/config.toml)", path.display())
        })?;
        let mut text = String::new();
        file.read_to_string(&mut text)?;
        let config = Self::parse(&text)?;
        if config.accounts.iter().any(|a| a.credential.is_some()) {
            trusted_config(&path, &file.metadata()?)?;
        }
        Ok(config)
    }

    pub fn parse(text: &str) -> Result<Self> {
        // A TOML diagnostic can quote an entire line, including an inline secret.
        let raw: Settings = toml::from_str(text).map_err(|e: toml::de::Error| {
            let line = e
                .span()
                .map_or(1, |s| text[..s.start].matches('\n').count() + 1);
            anyhow::anyhow!("invalid configuration near line {line}; see examples/config.toml")
        })?;
        let interval = raw.interval.unwrap_or(300);
        ensure!(
            (60..=86400).contains(&interval),
            "interval must be 60–86400 seconds"
        );
        ensure!(!raw.accounts.is_empty(), "configure at least one account");
        let mut names = BTreeSet::new();
        let mut accounts = Vec::new();
        let n = &raw.notifications;
        for settings in raw.accounts {
            let account = Account::new(settings)?;
            ensure!(
                names.insert(account.name.clone()),
                "account names must be unique; set name for accounts on the same host"
            );
            ensure!(
                !account.sources(n).is_empty(),
                "{}: no enabled activity sources",
                account.name
            );
            accounts.push(account);
        }
        Ok(Self {
            interval,
            notifications: raw.notifications,
            accounts,
        })
    }
}

// Configuration selects the destination for a bearer token. An authenticated
// setup must not be editable or replaceable by another local user.
fn trusted_config(path: &Path, file: &Metadata) -> Result<()> {
    let trusted_owner = |m: &Metadata| m.uid() == 0 || m.uid() == geteuid().as_raw();
    ensure!(
        file.is_file() && trusted_owner(file) && file.mode() & 0o022 == 0,
        "authenticated configuration must be a regular file owned by you or root without group or public write access"
    );
    let absolute = std::path::absolute(path)?;
    for parent in absolute.ancestors().skip(1) {
        let dir = parent.symlink_metadata()?;
        ensure!(
            dir.is_dir()
                && trusted_owner(&dir)
                && (dir.mode() & 0o022 == 0 || dir.mode() & 0o1000 != 0),
            "authenticated configuration requires trusted parent directories"
        );
    }
    ensure!(
        !path.symlink_metadata()?.is_symlink(),
        "use a regular configuration file for authenticated accounts"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn example_is_credential_free_and_ready_to_poll() {
        let cfg = Config::parse(include_str!("../examples/config.toml")).unwrap();
        assert_eq!(cfg.accounts.len(), 3);
        for account in cfg.accounts {
            assert!(account.credential.is_none());
            assert!(!account.inbox);
            assert_eq!(account.sources(&cfg.notifications).len(), 3);
        }
    }

    #[test]
    fn default_account_for_public_projects() {
        let cfg = Config::parse("[[accounts]]\nprovider='github'\nrepositories=['a/b']").unwrap();
        assert_eq!(cfg.interval, 300);
        assert_eq!(cfg.accounts[0].api.as_str(), "https://api.github.com/");
        assert!(!cfg.accounts[0].inbox);
        assert!(cfg.notifications.merges);
        assert!(!cfg.notifications.commits);
        assert!(!cfg.notifications.tags);
    }

    #[test]
    fn validates_effective_sources_without_enabling_the_inbox() {
        let settings = r#"
            [notifications]
            issues = false
            merges = false
            releases = false
            [[accounts]]
            provider = "gitlab"
            token_file = "/unused"
            repositories = [{ path = "group/sub/repo", commits = true, notify = false }]
        "#;
        let cfg = Config::parse(settings).unwrap();
        let account = &cfg.accounts[0];
        assert!(!account.inbox);
        assert_eq!(account.sources(&cfg.notifications).len(), 1);
        assert!(Config::parse(&settings.replace("commits = true", "commits = false")).is_err());
        let disabled = r#"
            [[accounts]]
            provider = "github"
            repositories = [{ path = "a/b", issues = false, merges = false, releases = false }]
        "#;
        assert!(Config::parse(disabled).is_err());
    }

    #[test]
    fn repository_credentials_do_not_enable_account_wide_notifications() {
        let text = "[[accounts]]\nprovider='gitlab'\ntoken_file='/unused'\nrepositories=['a/b']";
        assert!(!Config::parse(text).unwrap().accounts[0].inbox);
        assert!(
            Config::parse(&format!("{text}\ninbox=true"))
                .unwrap()
                .accounts[0]
                .inbox
        );
    }

    #[test]
    fn pass_uses_the_same_inbox_defaults_as_token_files() {
        let text = "[[accounts]]\nprovider='github'\npass_entry='github/forge-digest'";
        let config = Config::parse(text).unwrap();
        assert!(config.accounts[0].inbox);
        assert!(
            matches!(&config.accounts[0].credential, Some(Credential::Pass(name)) if name == "github/forge-digest")
        );
        let config = Config::parse(&format!("{text}\nrepositories=['a/b']")).unwrap();
        assert!(!config.accounts[0].inbox);
    }

    #[test]
    fn rejects_ambiguous_destinations_and_tokens() {
        for url in [
            "http://example.org",
            "https://secret@example.org",
            "https://example.org/?secret",
            "https://example.org#fragment",
            "https://example.org\\bad",
        ] {
            let text =
                format!("[[accounts]]\nprovider='forgejo'\nurl='{url}'\ntoken_file='/token'");
            assert!(Config::parse(&text).is_err());
        }
        for value in [
            "inbox=true",
            "inbox=false",
            "token_file='relative'",
            "token_file='/unused'\npass_entry='github/forge-digest'",
            "pass_entry=''",
            "pass_entry='/absolute'",
            "pass_entry='-c'",
            "pass_entry='github/../other'",
            "pass_entry='github//token'",
            "pass_entry='github/'",
            "pass_entry='$(PRIVATE)'",
            "repositories=['a/..']",
            "repositories=['/a/b']",
            "repositories=['a/b?c']",
            "repositories=['a/b/c']",
            "repositories=['a/b','a/b']",
            "repositories=['a/b', {path='a/b'}]",
            "repositories=['Team/App', {path='team/app',notify=false}]",
            "repositories=[{path='a/..'}]",
            "repositories=[{issues=false}]",
            "repositories=[{path='a/b',notify='false'}]",
            "repositories=[{path='a/b',mentions=false}]",
            "repositories=[{path='a/b',token='PRIVATE'}]",
            "token='PRIVATE'",
        ] {
            let text = format!("[[accounts]]\nprovider='github'\n{value}");
            assert!(
                !Config::parse(&text)
                    .err()
                    .unwrap()
                    .to_string()
                    .contains("PRIVATE")
            );
        }
    }

    #[test]
    fn instances_can_share_a_host_with_distinct_names() {
        let account = "[[accounts]]\nprovider='gitlab'\nurl='https://git.example.org/lab'\nrepositories=['a/b/c']\n";
        assert!(Config::parse(&account.repeat(2)).is_err());
        let cfg = Config::parse(&format!("{}name='other'", account.repeat(2))).unwrap();
        assert_eq!(
            cfg.accounts[0].api.as_str(),
            "https://git.example.org/lab/api/v4/"
        );
        assert_eq!(cfg.accounts[1].name, "other");
    }
}
