use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Result, bail, ensure};
use time::OffsetDateTime;

use crate::activity::{Activity, Kind};
use crate::config::{Config, Provider};
use crate::http::{Client, Fetch};
use crate::providers::{Feed, Source};
use crate::state::{Cursor, State, Sweep};

#[cfg(test)]
mod tests;

const OVERLAP: i64 = 300;
const MAX_PAGES: usize = 20;

#[derive(Default)]
pub struct Report {
    pub items: Vec<Activity>,
    pub errors: Vec<String>,
}

pub fn poll(config: &Config, state: &mut State) -> Report {
    let mut report = Report::default();
    let now = OffsetDateTime::now_utc().unix_timestamp();
    state.retry_after.retain(|_, until| *until > now);
    state.group_by = config.notifications.group_by;

    for account in &config.accounts {
        let sources = account.sources(&config.notifications);
        if state.unread.iter().any(|item| {
            item.account == account.name && !item.url.starts_with(account.site.as_str())
        }) {
            report.errors.push(format!(
                "{}: local items belong to another site; use a different name or --state-dir",
                account.name
            ));
            continue;
        }
        let key = format!("{}|{}", account.name, account.api);
        if let Some(until) = state.retry_after.get(&key) {
            report.errors.push(format!(
                "{}: rate limited for {}s",
                account.name,
                until - now
            ));
            continue;
        }
        let mut client = match Client::new(account) {
            Ok(client) => client,
            Err(error) => {
                report.errors.push(format!("{}: {error:#}", account.name));
                continue;
            }
        };
        for source in sources {
            report.scan(
                state,
                source,
                &mut client,
                now,
                config.notifications.mentions,
            );
            if let Some(until) = client.retry_after {
                state.retry_after.insert(key, until);
                report
                    .errors
                    .push(format!("{}: pausing after API rate limit", account.name));
                break;
            }
            if client.unauthorized {
                break;
            }
        }
    }
    state.record(&report.items);
    report
}

impl Report {
    fn scan(
        &mut self,
        state: &mut State,
        source: Source<'_>,
        client: &mut impl Fetch,
        now: i64,
        mentions: bool,
    ) {
        let key = source.key();
        let cursor = state.cursors.get(&key);
        let result = if source.feed == Feed::Commits {
            scan_commits(source, client, cursor)
        } else {
            scan_window(source, client, cursor, now)
        };
        match result {
            Ok((next, items)) => {
                state.cursors.insert(key, next);
                if items
                    .iter()
                    .any(|item| item.truncated && item.commits.is_empty())
                {
                    self.errors.push(format!(
                        "{} {}: merge saved, but some commit counts are unavailable",
                        source.account.name, source.repository
                    ));
                }
                self.items.extend(
                    items
                        .into_iter()
                        .filter(|item| mentions || item.kind != Kind::Mention),
                );
            }
            Err(error) => self.errors.push(format!(
                "{} {} {:?}: {error:#}",
                source.account.name, source.repository, source.feed
            )),
        }
    }
}

/// Keep IDs only in the overlapping part of the next scan. The first
/// successful observation of each source establishes a quiet baseline.
fn scan_window(
    source: Source<'_>,
    client: &mut impl Fetch,
    cursor: Option<&Cursor>,
    now: i64,
) -> Result<(Cursor, Vec<Activity>)> {
    let (mut since, mut seen, progress) = match cursor {
        Some(Cursor::Window { since, seen, sweep }) => (*since, seen.clone(), sweep.as_ref()),
        None => (now - OVERLAP, BTreeMap::new(), None),
        _ => bail!("unexpected checkpoint type"),
    };
    let started = progress.map_or(now, |s| s.started);
    let baseline = progress.map_or(cursor.is_none(), |s| s.baseline);
    let mut resume = progress.filter(|s| s.next_page > 2 && !s.anchor.is_empty());
    // Always check the front page for fresh activity. Visit older releases
    // one page at a time: an old draft can be published anywhere in the list.
    let budget = match (source.account.provider, source.feed) {
        (Provider::Github | Provider::Forgejo, Feed::Releases) => 2 + usize::from(resume.is_some()),
        _ => MAX_PAGES,
    };
    let mut items: Vec<Activity> = Vec::new();
    let mut page = 1;
    let mut sweep = None;
    for remaining in (0..budget).rev() {
        let response = source.page(client, page, Some(since))?;
        // A dismissed thread or reopened pull shifts later pages. Revisit
        // the last page and rewind if its saved item is no longer there.
        if page > 1
            && let Some(previous) = resume.take()
            && !response
                .rows
                .iter()
                .any(|row| source.item_id(row).is_ok_and(|id| id == previous.anchor))
        {
            page = 2;
            continue;
        }
        for row in &response.rows {
            let Some(time) = source.event_time(row)? else {
                continue;
            };
            // Leave scheduled tags unseen until publication, even if the
            // provider omitted the upcoming_release flag.
            if time.unix_timestamp() < since
                || (source.feed == Feed::Releases && time.unix_timestamp() > now)
            {
                continue;
            }
            let item = source.item(row)?;
            let version = time.unix_timestamp_nanos();
            if let Some(previous) = seen.get(&item.id) {
                if source.feed != Feed::Inbox || version <= *previous {
                    continue;
                }
                items.retain(|other| other.id != item.id);
            }
            seen.insert(item.id.clone(), version);
            if cursor.is_none() || (baseline && time.unix_timestamp() <= started) {
                continue;
            }
            items.push(item);
        }
        if !response.more
            || response.rows.is_empty()
            || source.past_window(response.rows.last().unwrap(), since)?
        {
            since = started - OVERLAP;
            seen.retain(|_, at| *at >= i128::from(since) * 1_000_000_000);
            break;
        }
        if remaining == 0 {
            // A middle item tolerates small shifts in either direction.
            let anchor = source.item_id(&response.rows[response.rows.len() / 2])?;
            sweep = Some(Sweep {
                started,
                next_page: page + 1,
                baseline,
                anchor,
            });
            break;
        }
        page = resume.map_or(page + 1, |s| s.next_page - 1);
    }
    let next = Cursor::Window { since, seen, sweep };
    // Resolve counts only after gathering the requests. A missing commit
    // list must not block other merges or prevent the checkpoint advancing.
    if source.feed == Feed::Merges {
        for item in &mut items {
            let commits = Source {
                feed: Feed::MergeCommits(item.id.parse()?),
                ..source
            };
            (item.commits, item.truncated) = merge_commits(commits, client).unwrap_or_default();
            item.truncated |= item.commits.is_empty();
        }
    }
    Ok((next, items))
}

fn merge_commits(source: Source<'_>, client: &mut impl Fetch) -> Result<(Vec<String>, bool)> {
    let mut ids = BTreeSet::new();
    for page in 1..=MAX_PAGES {
        let response = source.page(client, page, None)?;
        for row in &response.rows {
            ids.insert(source.commit_id(row)?);
        }
        // GitHub returns at most 250 commits even for a larger pull request.
        if source.account.provider == Provider::Github && ids.len() >= 250 {
            return Ok((ids.into_iter().collect(), true));
        }
        if !response.more || response.rows.is_empty() {
            ensure!(!ids.is_empty(), "merged request returned no commits");
            return Ok((ids.into_iter().collect(), false));
        }
    }
    Ok((ids.into_iter().collect(), true))
}

/// A merge can bring in commits older than the previous tip. Ask for the
/// difference between fixed revisions so page boundaries stay stable.
fn scan_commits(
    source: Source<'_>,
    client: &mut impl Fetch,
    cursor: Option<&Cursor>,
) -> Result<(Cursor, Vec<Activity>)> {
    let (base, head, first_page) = match cursor {
        Some(Cursor::Range {
            base,
            head,
            next_page,
        }) => (base.clone(), head.clone(), *next_page),
        None | Some(Cursor::Head(_)) => {
            let tip = source
                .page(client, 1, None)?
                .rows
                .first()
                .map(|row| source.commit_id(row))
                .transpose()?;
            let Some(Cursor::Head(base)) = cursor else {
                return Ok((Cursor::Head(tip), Vec::new()));
            };
            // A temporarily empty response must not erase a known tip:
            // the next observation would announce the entire history.
            let Some(head) = tip.filter(|id| Some(id) != base.as_ref()) else {
                return Ok((Cursor::Head(base.clone()), Vec::new()));
            };
            (base.clone(), head, 1)
        }
        _ => bail!("unexpected checkpoint type"),
    };
    let mut items = Vec::new();
    let mut seen = BTreeSet::new();
    for page in (first_page..).take(MAX_PAGES) {
        let response = source.commit_range(client, base.as_deref(), &head, page)?;
        for row in &response.rows {
            let item = source.item(row)?;
            if seen.insert(item.id.clone()) {
                items.push(item);
            }
        }
        if !response.more || response.rows.is_empty() {
            return Ok((Cursor::Head(Some(head)), items));
        }
    }
    Ok((
        Cursor::Range {
            base,
            head,
            next_page: first_page + MAX_PAGES,
        },
        items,
    ))
}
