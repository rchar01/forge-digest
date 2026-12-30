use anyhow::{Context, Result, ensure};
use serde_json::Value;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use url::Url;

use super::{Feed, Source};
use crate::activity::{Activity, Kind, plain_text};
use crate::config::{Provider, valid_repository};

fn timestamp(value: &Value) -> Result<OffsetDateTime> {
    let text = value.as_str().context("missing activity timestamp")?;
    OffsetDateTime::parse(text, &Rfc3339).context("invalid activity timestamp")
}

fn first_text<'a>(fields: &[&'a Value]) -> Option<&'a str> {
    fields
        .iter()
        .filter_map(|v| v.as_str())
        .find(|s| !s.is_empty())
}

fn inbox_kind(row: &Value) -> Kind {
    match first_text(&[&row["reason"], &row["action_name"]]) {
        Some("mention" | "team_mention" | "mentioned" | "directly_addressed") => Kind::Mention,
        Some("review_requested") => Kind::Review,
        _ => Kind::Notification,
    }
}

impl Source<'_> {
    /// An old PR can have a very recent comment. Pagination uses the API's
    /// sorting field; the digest uses the time the merge actually happened.
    pub fn past_window(self, row: &Value, since: i64) -> Result<bool> {
        let value = match (self.feed, self.account.provider) {
            (Feed::Inbox, Provider::Gitlab) => return Ok(false), // No documented sort order.
            (Feed::Inbox | Feed::Merges, _) => &row["updated_at"],
            (Feed::Releases, Provider::Gitlab) => &row["released_at"],
            // Creation order says nothing about when an older draft was published.
            (Feed::Releases, _) => return Ok(false),
            (Feed::Issues, _) => &row["created_at"],
            _ => unreachable!("commit history uses a SHA cursor"),
        };
        Ok(timestamp(value)?.unix_timestamp() < since)
    }

    pub fn event_time(self, row: &Value) -> Result<Option<OffsetDateTime>> {
        ensure!(row.is_object(), "incomplete activity record");
        let value = match self.feed {
            Feed::Inbox if self.account.provider == Provider::Gitlab => &row["created_at"],
            Feed::Inbox if row["unread"] == false => return Ok(None),
            Feed::Inbox => &row["updated_at"],
            Feed::Issues if !row["pull_request"].is_null() => return Ok(None),
            Feed::Issues => &row["created_at"],
            Feed::Merges if self.account.provider == Provider::Forgejo => {
                let pull = &row["pull_request"];
                if !pull["merged"]
                    .as_bool()
                    .context("missing pull request metadata")?
                {
                    return Ok(None);
                }
                &pull["merged_at"]
            }
            Feed::Merges
                if self.account.provider == Provider::Github
                    && row.get("merged_at").is_some_and(Value::is_null)
                    && row["merged"] != true =>
            {
                return Ok(None);
            }
            Feed::Merges => &row["merged_at"],
            Feed::Releases if row["draft"] == true || row["upcoming_release"] == true => {
                return Ok(None);
            }
            Feed::Releases if self.account.provider == Provider::Gitlab => &row["released_at"],
            Feed::Releases if row["published_at"].is_null() => &row["created_at"],
            Feed::Releases => &row["published_at"],
            _ => unreachable!("commit history uses a SHA cursor"),
        };
        timestamp(value).map(Some)
    }

    pub fn commit_id(self, row: &Value) -> Result<String> {
        let field = if self.account.provider == Provider::Gitlab {
            "id"
        } else {
            "sha"
        };
        let id = row[field].as_str().context("missing commit ID")?;
        ensure!(
            matches!(id.len(), 40 | 64) && id.bytes().all(|b| b.is_ascii_hexdigit()),
            "invalid commit ID"
        );
        Ok(id.to_ascii_lowercase())
    }

    pub fn item_id(self, row: &Value) -> Result<String> {
        Ok(match self.feed {
            Feed::Inbox => match &row["id"] {
                Value::String(s) if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) => {
                    s.clone()
                }
                n => n.as_u64().context("missing inbox ID")?.to_string(),
            },
            Feed::Issues | Feed::Merges => {
                let field = if self.account.provider == Provider::Gitlab {
                    "iid"
                } else {
                    "number"
                };
                row[field]
                    .as_u64()
                    .context("missing repository-local number")?
                    .to_string()
            }
            Feed::Releases => plain_text(row["tag_name"].as_str().context("missing release tag")?),
            Feed::Commits | Feed::MergeCommits(_) => self.commit_id(row)?,
        })
    }

    pub fn item(self, row: &Value) -> Result<Activity> {
        let (kind, label) = match self.feed {
            Feed::Inbox => {
                let title = first_text(&[
                    &row["subject"]["title"],
                    &row["target"]["title"],
                    &row["target_type"],
                ]);
                (inbox_kind(row), title)
            }
            Feed::Issues => (Kind::Issue, row["title"].as_str()),
            Feed::Merges => (Kind::Merge, row["title"].as_str()),
            Feed::Releases => (Kind::Release, row["tag_name"].as_str()),
            Feed::Commits => {
                let title = first_text(&[&row["title"], &row["commit"]["message"]]);
                (Kind::Commit, title.and_then(|s| s.lines().next()))
            }
            Feed::MergeCommits(_) => unreachable!("request commits only supply IDs"),
        };
        let repository = if self.feed == Feed::Inbox {
            first_text(&[
                &row["repository"]["full_name"],
                &row["project"]["path_with_namespace"],
            ])
            .filter(|s| valid_repository(s, self.account.provider))
            .unwrap_or("")
        } else {
            self.repository
        };
        Ok(Activity {
            account: self.account.name.clone(),
            repository: repository.into(),
            kind,
            id: self.item_id(row)?,
            title: plain_text(label.unwrap_or(kind.label())),
            url: self.browser_url(row, repository).into(),
            commits: Vec::new(),
            truncated: false,
        })
    }

    fn browser_url(self, row: &Value, repo: &str) -> Url {
        let account = self.account;
        let subject = &row["subject"];
        for field in [
            &subject["latest_comment_html_url"],
            &subject["html_url"],
            &row["target_url"],
            &row["html_url"],
            &row["web_url"],
            &row["_links"]["self"],
        ] {
            if let Some(text) = field.as_str()
                && text.len() <= 4096
                && let Ok(mut url) = Url::parse(text)
                && url.as_str().starts_with(account.site.as_str())
                && url.username().is_empty()
                && url.password().is_none()
            {
                url.set_query(None);
                if let Some(fragment) = url.fragment()
                    && !["issuecomment-", "discussion_r", "note_", "issue-"]
                        .iter()
                        .any(|prefix| {
                            fragment.strip_prefix(prefix).is_some_and(|id| {
                                !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())
                            })
                        })
                {
                    url.set_fragment(None);
                }
                return url;
            }
        }
        let mut fallback = account.site.clone();
        if repo.is_empty() {
            return fallback;
        }
        fallback
            .path_segments_mut()
            .unwrap()
            .pop_if_empty()
            .extend(repo.split('/'));
        // GitHub notifications supply API subjects, not HTML links. Rebuild
        // known paths locally; never open or fetch an arbitrary subject URL.
        if account.provider == Provider::Github
            && let Some(subject_url) = subject["url"].as_str()
            && let Some(last) = subject_url.rsplit('/').next()
            && !last.is_empty()
        {
            let path = match subject["type"].as_str() {
                Some("Issue") if last.bytes().all(|b| b.is_ascii_digit()) => "issues",
                Some("PullRequest") if last.bytes().all(|b| b.is_ascii_digit()) => "pull",
                Some("Commit") if last.bytes().all(|b| b.is_ascii_hexdigit()) => "commit",
                _ => return fallback,
            };
            fallback.path_segments_mut().unwrap().push(path).push(last);
        }
        fallback
    }
}
