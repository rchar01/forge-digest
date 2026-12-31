mod parse;

use anyhow::{Context, Result};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use url::Url;

use crate::config::{Account, Notifications, Provider};
use crate::http::{AccessError, Fetch, Page, ResponseKind};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Feed {
    Inbox,
    Issues,
    Merges,
    Releases,
    Tags,
    Commits,
    MergeCommits(u64),
}

#[derive(Clone, Copy)]
pub struct Source<'a> {
    pub account: &'a Account,
    pub repository: &'a str,
    pub feed: Feed,
}

impl Account {
    pub fn sources<'a>(&'a self, options: &Notifications) -> Vec<Source<'a>> {
        let mut sources = Vec::new();
        if self.inbox {
            sources.push(Source {
                account: self,
                repository: "",
                feed: Feed::Inbox,
            });
        }
        for repo in &self.repositories {
            for (enabled, feed) in [
                (repo.issues.unwrap_or(options.issues), Feed::Issues),
                (repo.merges.unwrap_or(options.merges), Feed::Merges),
                // A release found in this check also confirms its tag.
                (repo.releases.unwrap_or(options.releases), Feed::Releases),
                (repo.tags.unwrap_or(options.tags), Feed::Tags),
                (repo.commits.unwrap_or(options.commits), Feed::Commits),
            ] {
                if enabled {
                    sources.push(Source {
                        account: self,
                        repository: &repo.path,
                        feed,
                    });
                }
            }
        }
        sources
    }
}

impl Source<'_> {
    pub fn key(self) -> String {
        format!(
            "{}|{}|{}|{:?}",
            self.account.name, self.account.api, self.repository, self.feed
        )
    }

    fn base_url(self) -> Url {
        let mut url = self.account.api.clone();
        let mut path = url.path_segments_mut().unwrap();
        path.pop_if_empty();
        if self.feed != Feed::Inbox {
            if self.account.provider == Provider::Gitlab {
                // A namespace, including every subgroup, is one API segment.
                path.push("projects").push(self.repository);
            } else {
                path.push("repos").extend(self.repository.split('/'));
            }
        }
        drop(path);
        url
    }

    fn endpoint(self) -> Url {
        let mut url = self.base_url();
        match self.account.provider {
            Provider::Github => github(&mut url, self.feed),
            Provider::Forgejo => forgejo(&mut url, self.feed),
            Provider::Gitlab => gitlab(&mut url, self.feed),
        }
        url
    }

    pub fn releases_disabled(self, client: &mut impl Fetch, error: &anyhow::Error) -> Result<bool> {
        // Forgejo also returns 404 for inaccessible repositories. Only trust
        // an explicit setting from the same repository on the same account.
        if self.account.provider != Provider::Forgejo
            || !matches!(error.downcast_ref::<AccessError>(), Some(AccessError(404)))
        {
            return Ok(false);
        }
        let page = client
            .get(self.base_url(), 1, ResponseKind::Object)
            .context("checking Forgejo repository settings after HTTP 404 for releases")?;
        let [repo] = page.rows.as_slice() else {
            return Ok(false);
        };
        Ok(repo["has_releases"].as_bool() == Some(false)
            && repo["full_name"]
                .as_str()
                .is_some_and(|name| name.eq_ignore_ascii_case(self.repository)))
    }

    pub fn page(self, client: &mut impl Fetch, number: usize, since: Option<i64>) -> Result<Page> {
        let mut url = self.endpoint();
        let filter = match (self.account.provider, self.feed) {
            (Provider::Github | Provider::Forgejo, Feed::Issues | Feed::Inbox)
            | (Provider::Forgejo, Feed::Merges) => Some("since"),
            (Provider::Gitlab, Feed::Issues) => Some("created_after"),
            (Provider::Gitlab, Feed::Merges) => Some("updated_after"),
            _ => None,
        };
        if let (Some(key), Some(since)) = (filter, since) {
            // Some providers apply an exclusive lower bound. Keep ties for
            // the local ID check regardless of the provider's precision.
            let date =
                OffsetDateTime::from_unix_timestamp(since.saturating_sub(1))?.format(&Rfc3339)?;
            url.query_pairs_mut().append_pair(key, &date);
        }
        let limit = match (self.account.provider, self.feed) {
            (_, Feed::Commits) => 1,
            (Provider::Forgejo, Feed::Merges) => 5,
            // Larger release pages can time out on busy Codeberg projects.
            (Provider::Forgejo, Feed::Releases) => 10,
            (Provider::Forgejo, Feed::Issues) => 20,
            (Provider::Forgejo, _) | (Provider::Github, Feed::Inbox) => 50,
            _ => 100,
        };
        let kind = if self.feed == Feed::Commits {
            ResponseKind::BranchTip
        } else {
            ResponseKind::List
        };
        self.paginate(&mut url, number, limit);
        client.get(url, limit, kind)
    }

    pub fn commit_range(
        self,
        client: &mut impl Fetch,
        base: Option<&str>,
        head: &str,
        page: usize,
    ) -> Result<Page> {
        let mut url = self.endpoint();
        let mut kind = ResponseKind::List;
        match (self.account.provider, base) {
            (Provider::Github, Some(old)) => {
                url.path_segments_mut()
                    .unwrap()
                    .pop()
                    .push("compare")
                    .push(&format!("{old}...{head}"));
                kind = ResponseKind::GithubComparison;
            }
            (Provider::Gitlab, old) => {
                let revision = old.map_or_else(|| head.to_owned(), |id| format!("{id}..{head}"));
                url.query_pairs_mut().append_pair("ref_name", &revision);
            }
            (_, old) => {
                url.query_pairs_mut().append_pair("sha", head);
                if let Some(id) = old {
                    url.query_pairs_mut().append_pair("not", id);
                }
            }
        }
        let limit = if self.account.provider == Provider::Forgejo {
            50
        } else {
            100
        };
        self.paginate(&mut url, page, limit);
        client.get(url, limit, kind)
    }

    fn paginate(self, url: &mut Url, number: usize, limit: usize) {
        let param = if self.account.provider == Provider::Forgejo {
            "limit"
        } else {
            "per_page"
        };
        url.query_pairs_mut()
            .append_pair(param, &limit.to_string())
            .append_pair("page", &number.to_string());
    }
}

fn route(url: &mut Url, path: &str, query: &str) {
    url.path_segments_mut().unwrap().extend(path.split('/'));
    if !query.is_empty() {
        url.set_query(Some(query));
    }
}

fn github(url: &mut Url, feed: Feed) {
    match feed {
        Feed::Inbox => route(url, "notifications", "all=false"),
        Feed::Issues => route(url, "issues", "state=all&sort=created&direction=desc"),
        Feed::Merges => route(url, "pulls", "state=closed&sort=updated&direction=desc"),
        Feed::Releases => route(url, "releases", ""),
        Feed::Tags => route(url, "tags", ""),
        Feed::Commits => route(url, "commits", ""),
        Feed::MergeCommits(n) => route(url, &format!("pulls/{n}/commits"), ""),
    }
}

fn forgejo(url: &mut Url, feed: Feed) {
    match feed {
        Feed::Inbox => route(url, "notifications", "status-types=unread"),
        Feed::Issues => route(url, "issues", "type=issues&state=all&sort=latest"),
        // The issues endpoint includes merge metadata and supports a
        // time filter without expanding both repositories of every pull.
        Feed::Merges => route(url, "issues", "type=pulls&state=closed&sort=recentupdate"),
        Feed::Releases => route(url, "releases", "draft=false"),
        Feed::Tags => route(url, "tags", ""),
        Feed::Commits => route(url, "commits", "stat=false&files=false&verification=false"),
        Feed::MergeCommits(n) => route(
            url,
            &format!("pulls/{n}/commits"),
            "files=false&verification=false",
        ),
    }
}

fn gitlab(url: &mut Url, feed: Feed) {
    match feed {
        Feed::Inbox => route(url, "todos", "state=pending"),
        Feed::Issues => route(
            url,
            "issues",
            "state=all&scope=all&order_by=created_at&sort=desc",
        ),
        Feed::Merges => route(
            url,
            "merge_requests",
            "state=merged&scope=all&order_by=updated_at&sort=desc",
        ),
        Feed::Releases => route(url, "releases", "order_by=released_at&sort=desc"),
        Feed::Tags => route(url, "repository/tags", ""),
        Feed::Commits => route(url, "repository/commits", ""),
        Feed::MergeCommits(n) => route(url, &format!("merge_requests/{n}/commits"), ""),
    }
}
