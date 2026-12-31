use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use time::OffsetDateTime;

use crate::activity::{Activity, Kind};
use crate::config::{Config, Provider};
use crate::http::{Client, Fetch};
use crate::providers::{Feed, Source};
use crate::state::{Cursor, PageBoundary, State, Sweep, TagCursor};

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
        let result = match source.feed {
            Feed::Commits => scan_commits(source, client, cursor),
            Feed::Tags => scan_tags(source, client, cursor, now, &self.items),
            _ => scan_window(source, client, cursor, now),
        };
        match result {
            Ok((next, items)) => {
                state.cursors.insert(key, next);
                // A confirmed publication must survive a later failed
                // cross-check, even if the user clears the unread release.
                if source.feed == Feed::Releases && !items.is_empty() {
                    let tags = Source {
                        feed: Feed::Tags,
                        ..source
                    };
                    if let Some(Cursor::Tags(saved)) = state.cursors.get_mut(&tags.key()) {
                        for item in &items {
                            saved.pending.remove(&item.id);
                        }
                        if saved.pending.is_empty() {
                            saved.releases = None;
                        }
                    }
                }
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

/// Revisit the front page and the last saved page before continuing a scan.
/// The visitor returns true when all requested items have been found.
fn visit_pages(
    source: Source<'_>,
    client: &mut impl Fetch,
    since: Option<i64>,
    boundary: Option<&PageBoundary>,
    mut visit: impl FnMut(&Value) -> Result<bool>,
) -> Result<Option<PageBoundary>> {
    let mut resume = boundary.filter(|s| s.next_page > 2 && !s.anchor.is_empty());
    let checking_releases = source.feed == Feed::Releases && since.is_none();
    let mut front = None;
    let mut offset = None;
    // Older tags and newly published drafts can occur anywhere. Rotate
    // through one older page per check for these recurring inventories.
    let budget = match (source.account.provider, source.feed, since) {
        (_, Feed::Tags, _) | (Provider::Github | Provider::Forgejo, Feed::Releases, Some(_)) => {
            2 + usize::from(resume.is_some())
        }
        _ => MAX_PAGES,
    };
    let mut page = 1;
    let mut requests = 0;
    loop {
        let response = match source.page(client, page, since) {
            // Only a tag cross-check can finish this way. Never advance a
            // release feed's checkpoint or ignore a failed later page.
            Err(error)
                if checking_releases
                    && page == 1
                    && source.releases_disabled(client, &error)? =>
            {
                return Ok(None);
            }
            result => result?,
        };
        requests += 1;
        ensure!(
            !response.more || !response.rows.is_empty(),
            "empty page with more results"
        );
        if checking_releases && page == 1 && response.more {
            front = Some(source.page_anchor(&response.rows[0])?);
        }
        if page > 1
            && (!checking_releases || offset.is_some())
            && let Some(previous) = resume.take()
        {
            // A prepend shifts both page starts equally. If the boundary
            // moved independently, a release may have crossed it unseen.
            let found = source.anchor_position(&response.rows, &previous.anchor);
            if found.is_none() || (checking_releases && found != offset) {
                page = 2;
                continue;
            }
        }
        for row in &response.rows {
            if visit(row)? {
                return Ok(None);
            }
        }
        if !response.more {
            return Ok(None);
        }
        if let Some(since) = since
            && source.past_window(response.rows.last().unwrap(), since)?
        {
            return Ok(None);
        }
        let next_page = page.checked_add(1).context("invalid page number")?;
        if requests >= budget {
            let index = if checking_releases {
                0
            } else {
                response.rows.len() / 2
            };
            let anchor = source.page_anchor(&response.rows[index])?;
            return Ok(Some(PageBoundary {
                next_page,
                anchor,
                front,
            }));
        }
        // Read any new front pages until the old first release is found.
        // Leave one request after the jump in case we need to rewind.
        if let Some(previous) = resume
            && requests + 1 < budget
        {
            if checking_releases {
                offset = previous
                    .front
                    .as_deref()
                    .and_then(|id| source.anchor_position(&response.rows, id));
                if offset.is_none() {
                    page = next_page;
                    continue;
                }
            }
            page = page
                .checked_add(previous.next_page - 2)
                .context("invalid page number")?;
        } else {
            page = next_page;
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
    let (mut since, mut seen, progress, legacy) = match cursor {
        Some(Cursor::Window {
            since,
            seen,
            sweep,
            legacy_release_ids,
        }) => {
            let legacy = (source.feed == Feed::Releases)
                .then_some(legacy_release_ids.as_ref().unwrap_or(seen));
            (*since, seen.clone(), sweep.as_ref(), legacy)
        }
        None => (now - OVERLAP, BTreeMap::new(), None, None),
        _ => bail!("unexpected checkpoint type"),
    };
    let started = progress.map_or(now, |s| s.started);
    let baseline = progress.map_or(cursor.is_none(), |s| s.baseline);
    let resume = progress.map(|s| &s.boundary);
    let mut items: Vec<Activity> = Vec::new();
    let boundary = visit_pages(source, client, Some(since), resume, |row| {
        let Some(time) = source.event_time(row)? else {
            return Ok(false);
        };
        // A scheduled release stays unseen until publication.
        if time.unix_timestamp() < since
            || (source.feed == Feed::Releases && time.unix_timestamp() > now)
        {
            return Ok(false);
        }
        let item = source.item(row)?;
        let version = time.unix_timestamp_nanos();
        if let Some(previous) = seen.get(&item.id) {
            if source.feed != Feed::Inbox || version <= *previous {
                return Ok(false);
            }
            items.retain(|other| other.id != item.id);
        }
        // Version 0.1.0 used the shortened display title as a release ID.
        // Match it only in the previous checkpoint and at the same time.
        let legacy_release =
            item.id != item.title && legacy.and_then(|old| old.get(&item.title)) == Some(&version);
        seen.insert(item.id.clone(), version);
        if !legacy_release && cursor.is_some() && (!baseline || time.unix_timestamp() > started) {
            items.push(item);
        }
        Ok(false)
    })?;
    let sweep = boundary.map(|boundary| Sweep {
        started,
        baseline,
        boundary,
    });
    if sweep.is_none() {
        since = started - OVERLAP;
        seen.retain(|_, at| *at >= i128::from(since) * 1_000_000_000);
    }
    // Keep only pre-upgrade aliases while resuming an old release scan.
    let legacy_release_ids = (source.feed == Feed::Releases).then(|| {
        legacy
            .filter(|_| sweep.is_some())
            .cloned()
            .unwrap_or_default()
    });
    let next = Cursor::Window {
        since,
        seen,
        sweep,
        legacy_release_ids,
    };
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

/// A lightweight tag can be pushed today for a commit made years ago.
/// Remember exact names across scans instead of comparing commit dates.
fn scan_tags(
    source: Source<'_>,
    client: &mut impl Fetch,
    cursor: Option<&Cursor>,
    now: i64,
    reported: &[Activity],
) -> Result<(Cursor, Vec<Activity>)> {
    let mut tags = match cursor {
        Some(Cursor::Tags(tags)) => tags.clone(),
        None => TagCursor::default(),
        _ => bail!("unexpected checkpoint type"),
    };

    // Finish checking the previous batch before adding names: a release on
    // an already scanned page could otherwise be missed for a new candidate.
    if tags.pending.is_empty() {
        tags.scan = visit_pages(source, client, None, tags.scan.as_ref(), |row| {
            let name = source.item_id(row)?;
            if tags.seen.insert(name.clone()) && tags.initialized {
                tags.pending.insert(name);
            }
            Ok(false)
        })?;
        // The entire first inventory is quiet, including resumed pages.
        tags.initialized |= tags.scan.is_none();
        if tags.pending.is_empty() {
            return Ok((Cursor::Tags(tags), Vec::new()));
        }
    }

    // The release feed can prove presence, but its time window cannot prove
    // absence. Check all remaining names together, even in tags-only mode.
    for item in reported {
        if item.kind == Kind::Release
            && item.account == source.account.name
            && item.repository == source.repository
        {
            tags.pending.remove(&item.id);
        }
    }
    if tags.pending.is_empty() {
        tags.releases = None;
    } else {
        let releases = Source {
            feed: Feed::Releases,
            ..source
        };
        tags.releases = visit_pages(releases, client, None, tags.releases.as_ref(), |row| {
            if let Some(name) = releases.published_tag(row, now)? {
                tags.pending.remove(name);
            }
            Ok(tags.pending.is_empty())
        })?;
    }
    let mut items = Vec::new();
    if tags.releases.is_none() {
        for name in std::mem::take(&mut tags.pending) {
            items.push(source.tag_item(name));
        }
    }
    Ok((Cursor::Tags(tags), items))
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
