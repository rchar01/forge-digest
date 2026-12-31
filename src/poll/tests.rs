use std::collections::VecDeque;

use anyhow::Context;
use serde_json::{Value, json};
use url::Url;

use super::*;
use crate::config::GroupBy;
use crate::digest;
use crate::http::{AccessError, Page, ResponseKind};

const NOW: i64 = 1_704_067_200; // 2024-01-01T00:00:00Z
const OLD: &str = "2023-02-01T00:00:00Z";
const NEW: &str = "2024-01-01T00:00:15Z";

#[derive(Default)]
struct Fixture {
    pages: VecDeque<Result<Page>>,
    urls: Vec<Url>,
    kinds: Vec<ResponseKind>,
}

impl Fixture {
    fn page(mut self, rows: Value, more: bool) -> Self {
        self.pages.push_back(Ok(Page {
            rows: rows.as_array().unwrap().clone(),
            more,
        }));
        self
    }

    fn one(rows: Value) -> Self {
        Self::default().page(rows, false)
    }

    fn access_error(mut self, status: u16) -> Self {
        self.pages.push_back(Err(AccessError(status).into()));
        self
    }

    fn repository(self, metadata: Value) -> Self {
        self.page(json!([metadata]), false)
    }
}

impl Fetch for Fixture {
    fn get(&mut self, url: Url, _limit: usize, kind: ResponseKind) -> Result<Page> {
        self.urls.push(url);
        self.kinds.push(kind);
        self.pages
            .pop_front()
            .context("simulated network failure")?
    }
}

fn accounts() -> Config {
    Config::parse(
        r#"
        [[accounts]]
        provider = "github"
        token_file = "/unused"
        repositories = ["a/b"]
        [[accounts]]
        provider = "forgejo"
        url = "https://codeberg.org"
        token_file = "/unused"
        repositories = ["a/b"]
        [[accounts]]
        provider = "gitlab"
        url = "https://example.org/lab"
        token_file = "/unused"
        repositories = ["group/sub/project"]
    "#,
    )
    .unwrap()
}

fn source(config: &Config, index: usize, feed: Feed) -> Source<'_> {
    let account = &config.accounts[index];
    let repository = if feed == Feed::Inbox {
        ""
    } else {
        &account.repositories[0].path
    };
    Source {
        account,
        repository,
        feed,
    }
}

fn baseline(source: Source<'_>) -> Cursor {
    let mut empty = Fixture::one(json!([]));
    match source.feed {
        Feed::Tags => scan_tags(source, &mut empty, None, NOW, &[]),
        _ => scan_window(source, &mut empty, None, NOW),
    }
    .unwrap()
    .0
}

fn sha(n: u32) -> String {
    format!("{n:040x}")
}

#[test]
fn github_merges_use_merged_time_and_all_request_pages() {
    let config = accounts();
    let src = source(&config, 0, Feed::Merges);
    let existing = json!({"number":1,"merged_at":"2023-12-31T23:59:59Z"});
    let mut first = Fixture::one(json!([existing]));
    let (cursor, items) = scan_window(src, &mut first, None, NOW).unwrap();
    assert!(items.is_empty());
    assert_eq!(first.urls.len(), 1);
    assert_eq!(
        first.urls[0].as_str(),
        "https://api.github.com/repos/a/b/pulls?state=closed&sort=updated&direction=desc&per_page=100&page=1"
    );
    let mut next = Fixture::default()
        .page(
            json!([
                {"number": 2, "merged_at": null, "updated_at": NEW},
                {"number": 3, "merged_at": OLD, "updated_at": NEW}
            ]),
            true,
        )
        .page(
            json!([
                {"number":4,"title":"Fix","merged_at":NEW},
                {"number":5,"title":"Improve","merged_at":NEW}, existing
            ]),
            false,
        )
        .page(json!([{"sha":sha(1)}]), true)
        .page(json!([{"sha":sha(2)}]), false)
        .page(json!([{"sha":sha(1)}, {"sha":sha(3)}]), false);
    let (cursor, items) = scan_window(src, &mut next, Some(&cursor), NOW + 60).unwrap();
    assert_eq!(
        digest::summary(&items, GroupBy::Repository),
        "github.com · a/b\n2 merged (3 commits)"
    );
    assert_eq!(
        next.urls[3].as_str(),
        "https://api.github.com/repos/a/b/pulls/4/commits?per_page=100&page=2"
    );
    let mut replay = Fixture::one(json!([{"number":4,"merged_at":NEW}]));
    assert!(
        scan_window(src, &mut replay, Some(&cursor), NOW + 90)
            .unwrap()
            .1
            .is_empty()
    );
}

#[test]
fn failed_page_keeps_checkpoint_and_does_not_repeat_after_local_clear() {
    let config = accounts();
    let src = source(&config, 0, Feed::Issues);
    let mut state = State::default();
    state.cursors.insert(src.key(), baseline(src));
    let rows = json!([
        {"number":12,"created_at":NEW,"pull_request":{"url":"https://example.org"}},
        {"number":11,"created_at":NEW,"title":"Issue","state":"closed"}
    ]);
    let mut failed = Report::default();
    failed.scan(
        &mut state,
        src,
        &mut Fixture::default().page(rows.clone(), true),
        NOW + 600,
        true,
    );
    assert_eq!(failed.errors.len(), 1);
    assert!(failed.items.is_empty());
    let mut success = Report::default();
    success.scan(
        &mut state,
        src,
        &mut Fixture::one(rows.clone()),
        NOW + 1200,
        true,
    );
    assert!(success.errors.is_empty());
    assert_eq!(success.items.len(), 1);
    assert_eq!(success.items[0].id, "11");
    state.record(&success.items);
    state.unread.clear();
    let mut repeat = Report::default();
    repeat.scan(&mut state, src, &mut Fixture::one(rows), NOW + 1300, true);
    assert!(repeat.items.is_empty());
}

#[test]
fn github_thread_updates_replace_a_local_item_and_preserve_fractional_seconds() {
    let config = accounts();
    let src = source(&config, 0, Feed::Inbox);
    let mut state = State::default();
    state.cursors.insert(src.key(), baseline(src));
    let mut thread = json!({
        "id":"822", "reason":"team_mention", "updated_at":NEW, "repository":{"full_name":"a/b"},
        "subject":{"title":"First\n\u{001b}[2Jtitle","type":"PullRequest",
            "url":"https://api.github.com/repos/a/b/pulls/12"}
    });
    for (time, reason, kind, since) in [
        (NEW, "team_mention", Kind::Mention, "54%3A59"),
        (
            "2024-01-01T00:00:15.15Z",
            "review_requested",
            Kind::Review,
            "55%3A29",
        ),
    ] {
        thread["updated_at"] = json!(time);
        thread["reason"] = json!(reason);
        let mut report = Report::default();
        let mut page = Fixture::one(json!([thread]));
        report.scan(&mut state, src, &mut page, NOW + 30, true);
        assert_eq!(
            page.urls[0].as_str(),
            format!(
                "https://api.github.com/notifications?all=false&since=2023-12-31T23%3A{since}Z&per_page=50&page=1"
            )
        );
        state.record(&report.items);
        assert_eq!(state.unread.len(), 1);
        assert_eq!(state.unread[0].kind, kind);
        assert_eq!(state.unread[0].url, "https://github.com/a/b/pull/12");
        assert!(!state.unread[0].title.contains(char::is_control));
    }
}

#[test]
fn forgejo_filters_pull_metadata_by_update_and_counts_only_new_merges() {
    let config = accounts();
    let src = source(&config, 1, Feed::Merges);
    let mut api = Fixture::default()
        .page(
            json!([
                {"pull_request":{"merged":false},"updated_at":NEW},
                {"pull_request":{"merged":true,"merged_at":OLD},"closed_at":OLD,"updated_at":NEW}
            ]),
            true,
        )
        .page(
            json!([{
                "pull_request":{"merged":true,"merged_at":"2024-01-01T01:00:02+01:00"},
                "id":97,"number":3,
                "html_url":"https://codeberg.org/a/b/pulls/3"
            }]),
            false,
        )
        .page(json!([{"sha":sha(1)}]), false);
    let (_, items) = scan_window(src, &mut api, Some(&baseline(src)), NOW + 60).unwrap();
    assert_eq!(
        api.urls[0].as_str(),
        "https://codeberg.org/api/v1/repos/a/b/issues?type=pulls&state=closed&sort=recentupdate&since=2023-12-31T23%3A54%3A59Z&limit=5&page=1"
    );
    assert_eq!(api.urls[2].path(), "/api/v1/repos/a/b/pulls/3/commits");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].url, "https://codeberg.org/a/b/pulls/3");
    assert_eq!(items[0].commits, [sha(1)]);
}

#[test]
fn incomplete_merge_metadata_keeps_the_checkpoint_for_a_retry() {
    let cfg = accounts();
    for (index, row) in [
        (0, json!({"number":1,"merged":true})),
        (1, json!({"number":1,"pull_request":{"merged":true}})),
        (1, json!({"number":1})),
        (2, json!({"iid":1,"merged_at":null})),
    ] {
        let src = source(&cfg, index, Feed::Merges);
        let mut state = State::default();
        state.cursors.insert(src.key(), baseline(src));
        let mut report = Report::default();
        report.scan(
            &mut state,
            src,
            &mut Fixture::one(json!([row])),
            NOW + 60,
            true,
        );
        assert_eq!(report.errors.len(), 1);
        assert!(report.items.is_empty());
        assert!(
            matches!(state.cursors[&src.key()], Cursor::Window { since, .. } if since == NOW - OVERLAP)
        );
    }
}

#[test]
fn forgejo_prefers_comment_links_and_never_opens_external_links() {
    let config = accounts();
    let src = source(&config, 1, Feed::Inbox);
    let mut row = json!({
        "id":123, "unread":true, "updated_at":NEW, "repository":{"full_name":"a/b"},
        "subject":{"type":"Issue","title":"Sample",
            "latest_comment_html_url":"https://codeberg.org/a/b/issues/1#issuecomment-42",
            "html_url":"https://codeberg.org.evil.invalid/a/b/issues/1"}
    });
    let item = src.item(&row).unwrap();
    assert_eq!(item.kind, Kind::Notification);
    assert!(item.url.ends_with("#issuecomment-42"));
    row["subject"]["latest_comment_html_url"] =
        json!("https://codeberg.org/a/b/issues/1?private=fixture#unexpected");
    assert_eq!(
        src.item(&row).unwrap().url,
        "https://codeberg.org/a/b/issues/1"
    );
    row["subject"]["latest_comment_html_url"] = json!("file:///somewhere");
    assert_eq!(src.item(&row).unwrap().url, "https://codeberg.org/a/b");
    row["unread"] = json!(false);
    assert!(src.event_time(&row).unwrap().is_none());
}

#[test]
fn selected_feeds_are_independent_of_the_account_inbox() {
    let cfg = Config::parse(
        r#"
        [notifications]
        merges = false
        commits = true
        releases = false
        [[accounts]]
        provider = "forgejo"
        url = "https://codeberg.org"
        repositories = ["a/b"]
        inbox = true
        token_file = "/unused"
    "#,
    )
    .unwrap();
    let sources = cfg.accounts[0].sources(&cfg.notifications);
    assert_eq!(
        sources.iter().map(|s| s.feed).collect::<Vec<_>>(),
        [Feed::Inbox, Feed::Issues, Feed::Commits]
    );
    let mut api = Fixture::one(json!([]));
    sources[1].page(&mut api, 1, Some(NOW)).unwrap();
    assert!(
        api.urls[0]
            .query_pairs()
            .any(|(k, v)| k == "since" && v == "2023-12-31T23:59:59Z")
    );
    assert_eq!(api.urls[0].path(), "/api/v1/repos/a/b/issues");
}

#[test]
fn repository_settings_override_only_the_selected_feeds() {
    let cfg = Config::parse(
        r#"
        [notifications]
        merges = false
        [[accounts]]
        provider = "github"
        repositories = [
            "org/ordinary",
            { path = "org/busy", issues = false, merges = true, notify = false },
            { path = "org/small", releases = false, commits = true },
        ]
        inbox = true
        token_file = "/unused"
    "#,
    )
    .unwrap();
    let feeds: Vec<_> = cfg.accounts[0]
        .sources(&cfg.notifications)
        .into_iter()
        .map(|s| (s.repository, s.feed))
        .collect();
    assert_eq!(
        feeds,
        [
            ("", Feed::Inbox),
            ("org/ordinary", Feed::Issues),
            ("org/ordinary", Feed::Releases),
            ("org/busy", Feed::Merges),
            ("org/busy", Feed::Releases),
            ("org/small", Feed::Issues),
            ("org/small", Feed::Commits),
        ]
    );
}

#[test]
fn tags_can_be_enabled_as_the_only_feed_per_repository() {
    let settings = r#"
        [notifications]
        issues = false
        merges = false
        releases = false
        [[accounts]]
        provider = "github"
        repositories = [{ path = "org/lib", tags = true }]
    "#;
    let cfg = Config::parse(settings).unwrap();
    let sources = cfg.accounts[0].sources(&cfg.notifications);
    assert_eq!(sources.len(), 1);
    assert_eq!(
        sources[0].key(),
        "github.com|https://api.github.com/|org/lib|Tags"
    );

    let cfg = Config::parse(
        r#"
        [notifications]
        tags = true
        [[accounts]]
        provider = "github"
        repositories = ["org/lib", { path = "org/app", tags = false }]
        "#,
    )
    .unwrap();
    let sources = cfg.accounts[0].sources(&cfg.notifications);
    assert_eq!(sources.len(), 7);
    assert_eq!(
        sources.iter().filter(|s| s.repository == "org/lib").count(),
        4
    );
}

#[test]
fn repository_overrides_and_paused_feeds_keep_existing_checkpoints() {
    let mut state = State::default();
    let mut now = NOW;
    let mut check = |entry: &str, rows: Value| {
        let cfg = Config::parse(&format!(
            "[notifications]\nmerges=false\nreleases=false\n\
             [[accounts]]\nprovider='github'\nrepositories=[{entry}]"
        ))
        .unwrap();
        let mut api = Fixture::one(rows);
        let mut report = Report::default();
        for src in cfg.accounts[0].sources(&cfg.notifications) {
            report.scan(&mut state, src, &mut api, now, true);
        }
        assert!(report.errors.is_empty());
        state = serde_json::from_slice(&serde_json::to_vec(&state).unwrap()).unwrap();
        now += 60;
        report.items.len()
    };
    assert_eq!(check("'Org/Repo'", json!([])), 0);
    assert_eq!(
        check("{path='Org/Repo',issues=false,commits=true}", json!([])),
        0
    );
    let resumed = "{path='Org/Repo',notify=false}";
    let rows = json!([{"number":42,"created_at":NEW}]);
    assert_eq!(check(resumed, rows.clone()), 1);
    assert_eq!(check(resumed, rows), 0);
}

#[test]
fn gitlab_handles_subgroups_and_project_local_iids() {
    let config = accounts();
    let src = source(&config, 2, Feed::Merges);
    let mut api = Fixture::default()
        .page(json!([{"iid":42, "id":91, "merged_at":NEW, "web_url":"https://example.org/lab/group/sub/project/-/merge_requests/42"}]), false)
        .page(json!([{"id":sha(13)}]), false);
    let (_, items) = scan_window(src, &mut api, Some(&baseline(src)), NOW + 30).unwrap();
    assert_eq!(
        api.urls[1].path(),
        "/lab/api/v4/projects/group%2Fsub%2Fproject/merge_requests/42/commits"
    );
    assert_eq!(items[0].id, "42");
    assert_eq!(items[0].commits, [sha(13)]);
    assert!(items[0].url.ends_with("/-/merge_requests/42"));
}

#[test]
fn gitlab_todos_tolerate_missing_project_and_filter_mentions() {
    let config = accounts();
    let src = source(&config, 2, Feed::Inbox);
    let mut state = State::default();
    state.cursors.insert(src.key(), baseline(src));
    let mut api = Fixture::default()
        .page(
            json!([{"id":1, "action_name":"mentioned","created_at":OLD}]),
            true,
        )
        .page(
            json!([
                {"id":2,"action_name":"directly_addressed","created_at":NEW},
                {"id":3,"action_name":"review_requested","created_at":NEW,
                 "project":{"path_with_namespace":"group/sub/project"},"target":{"title":"Test"}},
                {"id":4,"action_name":"assigned","created_at":NEW,"target":null}
            ]),
            false,
        );
    let mut report = Report::default();
    report.scan(&mut state, src, &mut api, NOW + 60, false);
    assert_eq!(
        api.urls[1].as_str(),
        "https://example.org/lab/api/v4/todos?state=pending&per_page=100&page=2"
    );
    assert_eq!(report.items.len(), 2);
    assert_eq!(report.items[0].kind, Kind::Review);
    assert_eq!(report.items[1].kind, Kind::Notification);
    assert_eq!(report.items[1].url, "https://example.org/lab/");
}

#[test]
fn releases_exclude_drafts_and_upcoming_tags() {
    let config = accounts();
    for index in 0..3 {
        let src = source(&config, index, Feed::Releases);
        let mut api = Fixture::one(json!([
            {"draft":true}, {"upcoming_release":true},
            {"tag_name":"v1.0","released_at":NEW,"published_at":NEW,"created_at":OLD}
        ]));
        let (_, items) = scan_window(src, &mut api, Some(&baseline(src)), NOW + 30).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "v1.0");
        if src.account.provider == Provider::Forgejo {
            assert_eq!(
                api.urls[0].as_str(),
                "https://codeberg.org/api/v1/repos/a/b/releases?draft=false&limit=10&page=1"
            );
        }
    }
}

#[test]
fn release_checks_keep_display_sanitization_and_respect_legacy_ids() {
    let cfg = accounts();
    let src = source(&cfg, 0, Feed::Releases);
    let long = "build/".repeat(90) + "v1";
    let short = crate::activity::plain_text(&long);
    let time = i128::from(NOW + 15) * 1_000_000_000;
    let previous = serde_json::from_value(json!({"Window":{
        "since":NOW - OVERLAP, "seen":{(short):time}, "sweep":null
    }}))
    .unwrap();
    let second = json!([{"tag_name":"v1\u{2028}beta", "published_at":NEW}]);
    let mut api = Fixture::default()
        .page(json!([{"tag_name":"v1","published_at":NEW}]), true)
        .page(second.clone(), true);
    let (progress, items) = scan_window(src, &mut api, Some(&previous), NOW + 60).unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[1].title, "v1 beta");

    // Only the original shortened ID is a legacy alias. The exact v1
    // above must not hide a different tag while the upgrade is in progress.
    let restored = serde_json::from_slice(&serde_json::to_vec(&progress).unwrap()).unwrap();
    let mut api = Fixture::default()
        .page(json!([{"tag_name":"v1\u{202e}","published_at":NEW}]), true)
        .page(second, true)
        .page(json!([{"tag_name":long,"published_at":NEW}]), false);
    let (_, items) = scan_window(src, &mut api, Some(&restored), NOW + 120).unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].id, "v1\u{202e}");
}

#[test]
fn modern_release_ids_are_distinct_even_with_identical_titles_and_times() {
    let cfg = accounts();
    let src = source(&cfg, 0, Feed::Releases);
    let mut api = Fixture::one(json!([{"tag_name":"v1", "published_at":NEW}]));
    let (cursor, items) = scan_window(src, &mut api, Some(&baseline(src)), NOW + 60).unwrap();
    assert_eq!(items.len(), 1);
    let restored = serde_json::from_slice(&serde_json::to_vec(&cursor).unwrap()).unwrap();
    let mut api = Fixture::one(json!([{"tag_name":"v1\u{202e}", "published_at":NEW}]));
    let (_, items) = scan_window(src, &mut api, Some(&restored), NOW + 120).unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].title, "v1");
    assert_eq!(items[0].id, "v1\u{202e}");
}

#[test]
fn a_malformed_release_name_cannot_replace_a_valid_tag() {
    let cfg = accounts();
    let tag = source(&cfg, 0, Feed::Tags).tag_item("v1".into());
    let release = source(&cfg, 0, Feed::Releases)
        .item(&json!({"id":123,"tag_name":"v1 "}))
        .unwrap();
    assert_eq!(release.title, tag.title);
    assert_ne!(release.id, tag.id);
    assert!(!release.replaces(&tag));
}

#[test]
fn publication_during_a_check_suppresses_the_standalone_tag() {
    let cfg = accounts();
    for index in 0..3 {
        let tags = source(&cfg, index, Feed::Tags);
        let published = match tags.account.provider {
            Provider::Gitlab => json!({"tag_name":"v1","upcoming_release":false,"released_at":NEW}),
            _ => json!({"tag_name":"v1","draft":false,"published_at":NEW}),
        };
        let mut api = Fixture::one(json!([{"name":"v1"}])).page(json!([published]), false);
        let (_, items) = scan_tags(tags, &mut api, Some(&baseline(tags)), NOW + 14, &[]).unwrap();
        assert!(items.is_empty(), "{:?}", tags.account.provider);
    }
}

#[test]
fn scheduled_release_is_not_seen_until_its_publication_time() {
    let cfg = accounts();
    let src = source(&cfg, 2, Feed::Releases);
    let scheduled = json!([{"tag_name":"v3", "released_at":"2024-01-02T00:00:00Z"}]);
    let (cursor, items) = scan_window(
        src,
        &mut Fixture::one(scheduled.clone()),
        Some(&baseline(src)),
        NOW + 60,
    )
    .unwrap();
    assert!(items.is_empty());
    let (_, items) = scan_window(
        src,
        &mut Fixture::one(scheduled),
        Some(&cursor),
        NOW + 86400,
    )
    .unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].id, "v3");
}

#[test]
fn all_providers_find_standalone_tags_and_build_local_links() {
    let cfg = accounts();
    for (index, endpoint, web) in [
        (
            0,
            "https://api.github.com/repos/a/b/tags?per_page=100&page=1",
            "https://github.com/a/b/tree",
        ),
        (
            1,
            "https://codeberg.org/api/v1/repos/a/b/tags?limit=50&page=1",
            "https://codeberg.org/a/b/src/tag",
        ),
        (
            2,
            "https://example.org/lab/api/v4/projects/group%2Fsub%2Fproject/repository/tags?per_page=100&page=1",
            "https://example.org/lab/group/sub/project/-/tags",
        ),
    ] {
        let src = source(&cfg, index, Feed::Tags);
        let tag = json!({
            "name":"release/v2#rc%2F", "created_at":null,
            "commit":{"created":OLD,"sha":sha(1)}, "web_url":"https://elsewhere.invalid/",
            "html_url":"https://example.org/lab/private?token=PRIVATE"
        });
        let published = match src.account.provider {
            Provider::Github => json!({"tag_name":"v1","draft":false,"published_at":OLD}),
            Provider::Forgejo => json!({"tag_name":"v1","draft":false,"created_at":OLD}),
            Provider::Gitlab => json!({"tag_name":"v1","upcoming_release":false,"released_at":OLD}),
        };
        let mut api = Fixture::default()
            .page(json!([tag]), true)
            .page(json!([tag,{"name":"v1"}]), false)
            .page(
                json!([{"tag_name":"older","published_at":OLD,"released_at":OLD}]),
                true,
            )
            .page(json!([published]), false);
        let (cursor, items) = scan_tags(src, &mut api, Some(&baseline(src)), NOW, &[]).unwrap();
        assert_eq!(api.urls[0].as_str(), endpoint);
        assert!(api.urls[1].as_str().ends_with("page=2"));
        assert!(api.urls[2].path().ends_with("/releases"));
        assert!(api.urls[3].as_str().ends_with("page=2"));
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].kind, Kind::Tag);
        assert_eq!(items[0].id, "release/v2#rc%2F");
        assert_eq!(items[0].title, items[0].id);
        assert_eq!(items[0].url, format!("{web}/release/v2%23rc%252F"));
        assert!(digest::summary(&items, GroupBy::Account).ends_with("1 tag"));

        // Retargeting, deletion and reappearance keep the same identity.
        let (cursor, _) =
            scan_tags(src, &mut Fixture::one(json!([])), Some(&cursor), NOW, &[]).unwrap();
        let mut again = Fixture::one(json!([
            {"name":"release/v2#rc%2F","commit":{"sha":sha(2)}},{"name":"v1"}
        ]));
        let (_, items) = scan_tags(src, &mut again, Some(&cursor), NOW, &[]).unwrap();
        assert!(items.is_empty());
        assert_eq!(again.urls.len(), 1);
    }
}

#[test]
fn tag_identity_uses_the_full_case_sensitive_name() {
    let cfg = accounts();
    let src = source(&cfg, 2, Feed::Tags);
    let prefix = "feature/".repeat(65);
    let lower = format!("{prefix}v1");
    let upper = format!("{prefix}V1");
    let mut api = Fixture::one(json!([{"name":lower},{"name":upper}]))
        .page(json!([{"tag_name":lower,"released_at":OLD}]), false);
    let (_, items) = scan_tags(src, &mut api, Some(&baseline(src)), NOW, &[]).unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].id, upper);
    assert_eq!(items[0].title.len(), 512);

    let reserved = src.item(&json!({"name":"new"})).unwrap();
    assert_eq!(
        reserved.url,
        "https://example.org/lab/group/sub/project/-/tags"
    );
}

#[test]
fn unicode_line_separators_in_tags_are_safe_in_text_and_json() {
    let cfg = accounts();
    let src = source(&cfg, 0, Feed::Tags);
    let name = "release/v1\u{2028}beta\u{202e}\u{061c}\u{200f}";
    let mut api = Fixture::one(json!([{"name":"ordinary"},{"name":name}])).page(json!([]), false);
    let (_, items) = scan_tags(src, &mut api, Some(&baseline(src)), NOW, &[]).unwrap();
    assert_eq!(items.len(), 2);
    let list = digest::list(&items, GroupBy::Repository);
    assert!(list.contains("Tag: release/v1 beta"));
    assert!(list.contains("/tree/release/v1%E2%80%A8beta%E2%80%AE"));
    let controls = ['\u{2028}', '\u{202e}', '\u{061c}', '\u{200f}'];
    assert!(!list.contains(controls));
    let json = digest::list_json(&items).unwrap();
    assert!(!json.contains(controls));
    let decoded: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(decoded[1]["id"], name);
}

#[test]
fn first_tag_inventory_stays_quiet_across_restart_and_finds_later_pages() {
    let cfg = accounts();
    let src = source(&cfg, 0, Feed::Tags);
    let first = || {
        Fixture::default()
            .page(json!([{"name":"one"}]), true)
            .page(json!([{"name":"two"}]), true)
    };
    let (cursor, items) = scan_tags(src, &mut first(), None, NOW, &[]).unwrap();
    assert!(items.is_empty());
    let saved = serde_json::to_string(&cursor).unwrap();
    let restored = serde_json::from_str(&saved).unwrap();
    let mut finish = first().page(json!([{"name":"three"}]), false);
    let (cursor, items) = scan_tags(src, &mut finish, Some(&restored), NOW, &[]).unwrap();
    assert!(items.is_empty());
    assert!(finish.urls[2].as_str().ends_with("page=3"));
    let (cursor, items) = scan_tags(src, &mut first(), Some(&cursor), NOW, &[]).unwrap();
    assert!(items.is_empty());
    let mut next = first()
        .page(
            json!([{"name":"three"},{"name":"late","created_at":OLD}]),
            false,
        )
        .page(json!([]), false);
    let (_, items) = scan_tags(src, &mut next, Some(&cursor), NOW, &[]).unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].title, "late");
}

#[test]
fn forgejo_tags_work_when_the_repository_disables_releases() {
    let cfg = Config::parse(
        r#"
        [[accounts]]
        provider = "forgejo"
        url = "https://example.org/forge"
        repositories = [{ path = "Team/Project", tags = true, releases = false }]
        "#,
    )
    .unwrap();
    let src = source(&cfg, 0, Feed::Tags);
    let mut first = Fixture::one(json!([{"name":"old"}]));
    let (cursor, items) = scan_tags(src, &mut first, None, NOW, &[]).unwrap();
    assert!(items.is_empty());
    assert_eq!(first.urls.len(), 1);

    let tags = json!([{"name":"old"},{"name":"v1"},{"name":"V1"}]);
    let mut api = Fixture::one(tags.clone())
        .access_error(404)
        .repository(json!({"full_name":"team/project","has_releases":false}));
    let (cursor, items) = scan_tags(src, &mut api, Some(&cursor), NOW, &[]).unwrap();
    assert_eq!(api.urls.len(), 3);
    assert_eq!(api.kinds[2], ResponseKind::Object);
    assert_eq!(
        api.urls[1].as_str(),
        "https://example.org/forge/api/v1/repos/Team/Project/releases?draft=false&limit=10&page=1"
    );
    assert_eq!(
        api.urls[2].as_str(),
        "https://example.org/forge/api/v1/repos/Team/Project"
    );
    assert_eq!(items.len(), 2);
    assert!(items.iter().all(|item| item.kind == Kind::Tag));
    assert_eq!(items[0].id, "V1");
    assert_eq!(items[1].id, "v1");

    let mut again = Fixture::one(tags);
    let (cursor, items) = scan_tags(src, &mut again, Some(&cursor), NOW, &[]).unwrap();
    assert!(items.is_empty());
    assert_eq!(again.urls.len(), 1);

    // The repository can enable releases between checks.
    let mut enabled = Fixture::one(json!([{"name":"v2"}]))
        .page(json!([{"tag_name":"v2","published_at":OLD}]), false);
    let (_, items) = scan_tags(src, &mut enabled, Some(&cursor), NOW, &[]).unwrap();
    assert!(items.is_empty());
    assert_eq!(enabled.urls.len(), 2);
}

#[test]
fn forgejo_tag_checks_require_explicit_confirmation_from_the_same_repository() {
    let cfg = accounts();
    let src = source(&cfg, 1, Feed::Tags);
    let mut state = State::default();
    state.cursors.insert(src.key(), baseline(src));
    let before = serde_json::to_value(&state).unwrap();
    let new = || Fixture::one(json!([{"name":"v1"}])).access_error(404);
    for mut api in [
        new(),
        new().access_error(404),
        new().access_error(403),
        new().repository(json!({"full_name":"a/b","has_releases":true})),
        new().repository(json!({"full_name":"a/b"})),
        new().repository(json!({"full_name":"a/b","has_releases":null})),
        new().repository(json!({"full_name":"a/b","has_releases":"false"})),
        new().repository(json!({"has_releases":false})),
        new().repository(json!({"full_name":"PRIVATE/b","has_releases":false})),
        new().repository(json!([{"full_name":"a/b","has_releases":false}])),
    ] {
        let mut report = Report::default();
        report.scan(&mut state, src, &mut api, NOW, true);
        assert_eq!(api.urls.len(), 3);
        assert_eq!(report.errors.len(), 1);
        assert!(!report.errors[0].contains("PRIVATE"));
        assert!(report.items.is_empty());
        assert_eq!(serde_json::to_value(&state).unwrap(), before);
    }

    let mut retry = new().repository(json!({"full_name":"a/b","has_releases":false}));
    let mut report = Report::default();
    report.scan(&mut state, src, &mut retry, NOW, true);
    assert!(report.errors.is_empty());
    assert_eq!(report.items.len(), 1);
    assert_eq!(report.items[0].id, "v1");
}

#[test]
fn other_tag_and_release_errors_never_trigger_a_repository_lookup() {
    let cfg = accounts();
    let tags = || Fixture::one(json!([{"name":"v1"}]));
    let missing = || Fixture::default().access_error(404);
    let later = tags().page(json!([{"tag_name":"older","published_at":OLD}]), true);
    for (index, feed, mut api, requests) in [
        (0, Feed::Tags, tags().access_error(404), 2),
        (2, Feed::Tags, tags().access_error(404), 2),
        (1, Feed::Tags, missing(), 1),
        (1, Feed::Releases, missing(), 1),
        (1, Feed::Tags, tags().access_error(403), 2),
        (1, Feed::Tags, tags(), 2),
        (1, Feed::Tags, later.access_error(404), 3),
    ] {
        let src = source(&cfg, index, feed);
        let mut state = State::default();
        state.cursors.insert(src.key(), baseline(src));
        let before = serde_json::to_value(&state).unwrap();
        let mut report = Report::default();
        report.scan(&mut state, src, &mut api, NOW + 60, true);
        assert_eq!(api.urls.len(), requests);
        assert_eq!(report.errors.len(), 1);
        assert!(report.items.is_empty());
        assert_eq!(serde_json::to_value(&state).unwrap(), before);
    }
}

#[test]
fn disabled_releases_finish_only_the_remaining_tags_in_a_saved_batch() {
    let cfg = accounts();
    let src = source(&cfg, 1, Feed::Tags);
    let mut api = Fixture::one(json!([{"name":"published"},{"name":"pending"}]))
        .page(json!([{"tag_name":"published","published_at":OLD}]), true);
    for n in 2..=MAX_PAGES {
        api = api.page(
            json!([{"tag_name":format!("old{n}"),"published_at":OLD}]),
            true,
        );
    }
    let (cursor, items) = scan_tags(src, &mut api, Some(&baseline(src)), NOW, &[]).unwrap();
    assert!(items.is_empty());
    let mut state = State::default();
    state.cursors.insert(src.key(), cursor);
    let saved = serde_json::to_vec(&state).unwrap();
    let mut restored = serde_json::from_slice(&saved).unwrap();

    let mut unconfirmed = Fixture::default().access_error(404).repository(json!({}));
    let mut report = Report::default();
    report.scan(&mut restored, src, &mut unconfirmed, NOW + 60, true);
    assert!(report.items.is_empty());
    assert_eq!(report.errors.len(), 1);
    assert_eq!(serde_json::to_vec(&restored).unwrap(), saved);

    let mut disabled = Fixture::default()
        .access_error(404)
        .repository(json!({"full_name":"a/b","has_releases":false}));
    let mut retry = Report::default();
    retry.scan(&mut restored, src, &mut disabled, NOW + 120, true);
    assert!(retry.errors.is_empty());
    assert_eq!(retry.items.len(), 1);
    assert_eq!(retry.items[0].id, "pending");
    let Cursor::Tags(tags) = &restored.cursors[&src.key()] else {
        panic!("expected a tag checkpoint");
    };
    assert!(tags.pending.is_empty() && tags.releases.is_none());
}

#[test]
fn tag_lookup_failures_retain_the_checkpoint_and_never_announce_unknowns() {
    let cfg = accounts();
    let src = source(&cfg, 0, Feed::Tags);
    let mut state = State::default();
    state.cursors.insert(src.key(), baseline(src));
    let previous = serde_json::to_value(&state).unwrap();
    let new = || Fixture::one(json!([{"name":"v1"}]));
    for mut api in [
        new(),
        new().page(json!([{"published_at":NEW}]), false),
        new().page(json!([{"tag_name":"v1"}]), false),
        new().page(
            json!([{"tag_name":"v1","draft":"true","published_at":OLD}]),
            false,
        ),
        new().page(
            json!([{"tag_name":"v1","published_at":null,"created_at":OLD}]),
            false,
        ),
        new().page(json!([]), true),
        Fixture::one(json!([{"name":"../PRIVATE"}])),
        Fixture::one(json!([{"name":"PRIVATE\nbad"}])),
        Fixture::one(json!([{}])),
    ] {
        let mut report = Report::default();
        report.scan(&mut state, src, &mut api, NOW + 60, true);
        assert!(report.items.is_empty());
        assert_eq!(report.errors.len(), 1);
        assert!(!report.errors[0].contains("PRIVATE"));
        assert_eq!(serde_json::to_value(&state).unwrap(), previous);
    }
    let mut success = Report::default();
    success.scan(
        &mut state,
        src,
        &mut new().page(json!([]), false),
        NOW + 60,
        true,
    );
    assert_eq!(success.items.len(), 1);
    state.record(&success.items);
    state.unread.clear();
    let mut retry = Report::default();
    retry.scan(&mut state, src, &mut new(), NOW + 120, true);
    assert!(retry.items.is_empty() && retry.errors.is_empty());
}

#[test]
fn incomplete_release_inventory_defers_tags_and_resumes_the_same_batch() {
    let cfg = accounts();
    let src = source(&cfg, 1, Feed::Tags);
    let release = |n: usize| json!([{"tag_name":format!("v{n}"),"published_at":OLD}]);
    let mut api = Fixture::one(json!([{"name":"standalone"},{"name":"v0"}]));
    for n in 1..=MAX_PAGES {
        api = api.page(release(n), true);
    }
    let (cursor, items) = scan_tags(src, &mut api, Some(&baseline(src)), NOW, &[]).unwrap();
    assert!(items.is_empty());
    let saved = serde_json::to_vec(&cursor).unwrap();
    let restored = serde_json::from_slice(&saved).unwrap();
    let mut next = Fixture::default()
        .page(release(1), true)
        .page(release(MAX_PAGES), true)
        .page(release(0), false);
    let (_, items) = scan_tags(src, &mut next, Some(&restored), NOW + 60, &[]).unwrap();
    assert!(
        next.urls
            .iter()
            .all(|url| url.path().ends_with("/releases"))
    );
    assert!(
        next.urls[2]
            .as_str()
            .ends_with(&format!("page={}", MAX_PAGES + 1))
    );
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].id, "standalone");
}

#[test]
fn unpublished_releases_can_anchor_a_scan_without_saving_draft_names() {
    let cfg = accounts();
    let src = source(&cfg, 0, Feed::Tags);
    for draft in [
        json!({"id":123,"draft":true}),
        json!({"id":123,"draft":true,"tag_name":"PRIVATE"}),
    ] {
        let mut api = Fixture::one(json!([{"name":"candidate"}]));
        for _ in 1..MAX_PAGES {
            api = api.page(json!([{"tag_name":"other","published_at":OLD}]), true);
        }
        api = api.page(json!([draft]), true);
        let (progress, items) = scan_tags(src, &mut api, Some(&baseline(src)), NOW, &[]).unwrap();
        assert!(items.is_empty());
        assert!(
            !serde_json::to_string(&progress)
                .unwrap()
                .contains("PRIVATE")
        );
        let mut next = Fixture::default()
            .page(json!([{"tag_name":"other","published_at":OLD}]), true)
            .page(json!([draft]), true)
            .page(json!([]), false);
        let (_, items) = scan_tags(src, &mut next, Some(&progress), NOW + 60, &[]).unwrap();
        assert_eq!(items.len(), 1);
        assert!(next.urls[2].as_str().ends_with("page=21"));
    }
}

#[test]
fn publication_while_checking_tags_survives_a_failed_lookup_and_clear() {
    let cfg = accounts();
    let releases = source(&cfg, 0, Feed::Releases);
    let tags = source(&cfg, 0, Feed::Tags);
    let mut state = State::default();
    state.cursors.insert(releases.key(), baseline(releases));
    state.cursors.insert(tags.key(), baseline(tags));
    let mut api = Fixture::one(json!([{"name":"v1"},{"name":"v2"}]));
    let other = |n: usize| json!([{"id":n,"tag_name":format!("other{n}"),"published_at":OLD}]);
    for n in 1..=MAX_PAGES {
        let rows = if n == 2 {
            json!([{"id":n,"tag_name":"v1","draft":true}])
        } else {
            other(n)
        };
        api = api.page(rows, true);
    }
    let mut first = Report::default();
    first.scan(&mut state, tags, &mut api, NOW, true);
    assert!(first.items.is_empty() && first.errors.is_empty());
    let mut second = Report::default();
    let mut api = Fixture::one(json!([{"tag_name":"v1","published_at":NEW}]));
    second.scan(&mut state, releases, &mut api, NOW + 60, true);
    second.scan(&mut state, tags, &mut api, NOW + 60, true);
    assert_eq!(second.items.len(), 1);
    assert_eq!(second.errors.len(), 1);
    state.record(&second.items);
    state.unread.clear();
    let mut restored = serde_json::from_slice(&serde_json::to_vec(&state).unwrap()).unwrap();

    // The publication was on an interior page. The overlap won't see it.
    let mut retry = Report::default();
    let mut api = Fixture::default()
        .page(other(1), true)
        .page(other(MAX_PAGES), true)
        .page(json!([]), false);
    retry.scan(&mut restored, tags, &mut api, NOW + 120, true);
    assert!(retry.errors.is_empty());
    assert_eq!(retry.items.len(), 1);
    assert_eq!(retry.items[0].id, "v2");
}

#[test]
fn moving_a_release_across_the_saved_boundary_rechecks_earlier_pages() {
    let cfg = accounts();
    let src = source(&cfg, 2, Feed::Tags);
    let page = |names: &[&str]| {
        json!(
            names
                .iter()
                .map(|name| json!({"tag_name":name, "released_at":OLD}))
                .collect::<Vec<_>>()
        )
    };
    let mut api = Fixture::one(json!([{"name":"candidate"}]));
    for n in 1..MAX_PAGES {
        api = api.page(page(&[&format!("v{n}")]), true);
    }
    api = api.page(page(&["a", "b", "c"]), true);
    let (progress, items) = scan_tags(src, &mut api, Some(&baseline(src)), NOW, &[]).unwrap();
    assert!(items.is_empty());
    // Editing released_at moved the candidate to page 2. The old middle
    // item is still present on the saved page, but the boundary has moved.
    let mut next = Fixture::default()
        .page(page(&["v1"]), true)
        .page(page(&["z", "a", "b"]), true)
        .page(page(&["candidate"]), false);
    let (_, items) = scan_tags(src, &mut next, Some(&progress), NOW + 60, &[]).unwrap();
    assert!(next.urls[2].as_str().ends_with("page=2"));
    assert!(items.is_empty());
}

#[test]
fn a_new_release_at_the_front_of_every_check_does_not_stall_tag_discovery() {
    struct GrowingList {
        width: usize,
        total: usize,
        requests: usize,
    }

    impl Fetch for GrowingList {
        fn get(&mut self, url: Url, _: usize, _: ResponseKind) -> Result<Page> {
            if url.path().ends_with("/tags") {
                return Ok(Page {
                    rows: vec![json!({"name":"candidate"})],
                    more: false,
                });
            }
            assert!(url.path().ends_with("/releases"));
            self.requests += 1;
            assert!(self.requests <= MAX_PAGES);
            let page: usize = url
                .query_pairs()
                .find(|(k, _)| k == "page")
                .unwrap()
                .1
                .parse()?;
            let start = (page - 1) * self.width;
            let rows = (1..=self.total)
                .rev()
                .skip(start)
                .take(self.width)
                .map(|n| json!({"id":n, "tag_name":format!("v{n}"), "published_at":OLD}))
                .collect();
            Ok(Page {
                rows,
                more: start + self.width < self.total,
            })
        }
    }

    let cfg = accounts();
    let src = source(&cfg, 0, Feed::Tags);
    // Prepending one release can displace the old front within page one
    // or move it to the next page entirely.
    for width in [1, 3] {
        let mut cursor = baseline(src);
        for added in 0..3 {
            let mut api = GrowingList {
                width,
                total: 2 * MAX_PAGES * width + added,
                requests: 0,
            };
            let (next, items) = scan_tags(src, &mut api, Some(&cursor), NOW, &[]).unwrap();
            if added == 2 {
                assert_eq!(items.len(), 1);
                assert_eq!(items[0].id, "candidate");
            } else {
                assert!(items.is_empty());
            }
            cursor = next;
        }
    }
}

#[test]
fn published_releases_take_precedence_and_replace_only_the_matching_unread_tag() {
    let cfg = accounts();
    let releases = source(&cfg, 2, Feed::Releases);
    let tags = source(&cfg, 2, Feed::Tags);
    let mut state = State::default();
    state.cursors.insert(releases.key(), baseline(releases));
    state.cursors.insert(tags.key(), baseline(tags));
    let mut report = Report::default();
    let mut api = Fixture::one(json!([{"tag_name":"v1","released_at":NEW}]))
        .page(json!([{"name":"v1"}]), false);
    report.scan(&mut state, releases, &mut api, NOW + 60, true);
    report.scan(&mut state, tags, &mut api, NOW + 60, true);
    assert!(report.errors.is_empty());
    assert_eq!(api.urls.len(), 2);
    assert_eq!(report.items.len(), 1);
    assert_eq!(report.items[0].kind, Kind::Release);

    let mut next = Report::default();
    let mut api = Fixture::one(json!([{"name":"v2"},{"name":"v3"},{"name":"v4"}])).page(
        json!([
            {"tag_name":"v2","draft":true},
            {"tag_name":"v3","upcoming_release":true},
            {"tag_name":"v4","released_at":"2024-01-02T00:00:00Z"}
        ]),
        false,
    );
    next.scan(&mut state, tags, &mut api, NOW + 120, true);
    assert_eq!(next.items.len(), 3);
    let mut sibling = next.items[0].clone();
    sibling.repository = "group/other".into();
    let mut other = next.items[0].clone();
    other.account = "other".into();
    state.record(&[sibling, other]);
    state.record(&next.items);
    let mut published = Report::default();
    let mut api = Fixture::one(json!([{"tag_name":"v2","released_at":NEW}]));
    published.scan(&mut state, releases, &mut api, NOW + 180, true);
    state.record(&published.items);
    assert_eq!(state.unread[0].kind, Kind::Release);
    assert_eq!(state.unread.len(), 5);
    assert_eq!(state.unread.iter().filter(|i| i.id == "v2").count(), 3);
}

#[test]
fn default_branch_tracks_tips_with_overlap_and_rewritten_history() {
    let config = accounts();
    let src = source(&config, 1, Feed::Commits);
    let first = json!({"sha":sha(1)});
    let second = json!({"sha":sha(2),"commit":{"message":"Title\n\nBody"}});
    let mut api = Fixture::one(json!([first]));
    let (cursor, items) = scan_commits(src, &mut api, None).unwrap();
    assert!(items.is_empty());
    let mut api = Fixture::default()
        .page(json!([second]), true)
        .page(json!([second]), true)
        .page(json!([second]), false);
    let (cursor, items) = scan_commits(src, &mut api, Some(&cursor)).unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].title, "Title");
    let mut rewritten = Fixture::default()
        .page(json!([{"sha":sha(3)}]), true)
        .page(json!([]), false);
    let (cursor, items) = scan_commits(src, &mut rewritten, Some(&cursor)).unwrap();
    assert!(items.is_empty());
    assert!(matches!(cursor, Cursor::Head(Some(id)) if id == sha(3)));
}

#[test]
fn temporarily_empty_branch_does_not_replay_the_whole_history() {
    let cfg = accounts();
    let src = source(&cfg, 0, Feed::Commits);
    let known = Cursor::Head(Some(sha(7)));
    let (cursor, items) = scan_commits(src, &mut Fixture::one(json!([])), Some(&known)).unwrap();
    assert!(items.is_empty());
    let mut again = Fixture::one(json!([{"sha":sha(7)}]));
    let (_, items) = scan_commits(src, &mut again, Some(&cursor)).unwrap();
    assert!(items.is_empty());
    assert_eq!(again.urls.len(), 1);

    let (empty, _) = scan_commits(src, &mut Fixture::one(json!([])), None).unwrap();
    let mut first = Fixture::default()
        .page(json!([{"sha":sha(1)}]), false)
        .page(json!([{"sha":sha(1)}]), false);
    let (_, items) = scan_commits(src, &mut first, Some(&empty)).unwrap();
    assert_eq!(items.len(), 1);
}

#[test]
fn github_commit_limit_produces_a_lower_bound() {
    let config = accounts();
    let src = source(&config, 0, Feed::MergeCommits(1));
    let mut api = Fixture::default();
    for page in [0..100, 100..200, 200..250] {
        let rows = page.map(|i| json!({"sha":sha(i)})).collect();
        api.pages.push_back(Ok(Page { rows, more: true }));
    }
    let (ids, truncated) = merge_commits(src, &mut api).unwrap();
    assert!(truncated);
    assert_eq!(ids.len(), 250);
}

#[test]
fn an_unavailable_commit_list_does_not_block_merges_or_replay_them() {
    let config = accounts();
    let src = source(&config, 0, Feed::Merges);
    let mut state = State::default();
    state.cursors.insert(src.key(), baseline(src));
    let rows = json!([{"number":1,"merged_at":NEW},{"number":2,"merged_at":NEW}]);
    let mut api = Fixture::default()
        .page(rows.clone(), false)
        .page(json!([]), false)
        .page(json!([{"sha":sha(7)}]), false);
    let mut report = Report::default();
    report.scan(&mut state, src, &mut api, NOW + 60, true);
    assert_eq!(report.items.len(), 2);
    assert!(report.items[0].truncated);
    assert_eq!(report.errors.len(), 1);
    assert!(digest::summary(&report.items, GroupBy::Account).contains("2 merged (1+ commits)"));
    let mut next = Report::default();
    next.scan(&mut state, src, &mut Fixture::one(rows), NOW + 120, true);
    assert!(next.items.is_empty() && next.errors.is_empty());
}

#[test]
fn an_old_draft_published_recently_can_follow_a_page_of_old_releases() {
    let config = accounts();
    for index in 0..2 {
        let src = source(&config, index, Feed::Releases);
        let mut api = Fixture::default()
            .page(
                json!([{"created_at":OLD,"published_at":OLD,"tag_name":"v3"}]),
                true,
            )
            .page(
                json!([{"created_at":OLD,"published_at":NEW,"tag_name":"v2"}]),
                false,
            );
        let (_, items) = scan_window(src, &mut api, Some(&baseline(src)), NOW + 30).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "v2");
    }
}

#[test]
fn paginated_threads_keep_the_latest_update_despite_a_repository_rename() {
    let config = accounts();
    let src = source(&config, 0, Feed::Inbox);
    let old = json!({"id":"1","updated_at":NEW,"repository":{"full_name":"old/name"}});
    let newer = json!({"id":"1","updated_at":"2024-01-01T00:00:30Z","reason":"mention"});
    let mut state = State::default();
    state.record(&[src.item(&old).unwrap()]);
    let mut api = Fixture::default()
        .page(json!([newer]), true)
        .page(json!([old]), false);
    let (_, items) = scan_window(src, &mut api, Some(&baseline(src)), NOW + 60).unwrap();
    assert_eq!(items.len(), 1);
    state.record(&items);
    assert_eq!(state.unread.len(), 1);
    assert_eq!(state.unread[0].kind, Kind::Mention);
}

#[test]
fn inactive_accounts_keep_their_own_checkpoints() {
    let mut state = State::default();
    state.cursors.insert("inactive".into(), Cursor::Head(None));
    let cfg = Config::parse("[[accounts]]\nprovider='github'\ntoken_file='/unused'").unwrap();
    let report = poll(&cfg, &mut state);
    assert_eq!(report.errors.len(), 1);
    assert!(state.cursors.contains_key("inactive"));
}

#[test]
fn large_inboxes_resume_after_the_page_budget_without_blocking_new_items() {
    let cfg = accounts();
    let src = source(&cfg, 2, Feed::Inbox);
    let mut api = Fixture::default();
    for n in 1..=MAX_PAGES {
        api = api.page(json!([{"id":n,"created_at":NEW}]), true);
    }
    let (progress, items) = scan_window(src, &mut api, Some(&baseline(src)), NOW + 60).unwrap();
    assert_eq!(items.len(), MAX_PAGES);
    let mut next = Fixture::default()
        .page(
            json!([{"id":111, "created_at":NEW},{"id":1, "created_at":NEW}]),
            true,
        )
        .page(json!([{"id":MAX_PAGES, "created_at":NEW}]), true)
        .page(json!([{"id":222, "created_at":NEW}]), false);
    let (complete, items) = scan_window(src, &mut next, Some(&progress), NOW + 600).unwrap();
    assert_eq!(
        items.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
        ["111", "222"]
    );
    assert!(next.urls[1].as_str().ends_with("page=20"));
    assert!(next.urls[2].as_str().ends_with("page=21"));
    assert!(matches!(complete, Cursor::Window { sweep: None, .. }));
}

#[test]
fn reopening_a_pull_cannot_hide_a_merge_on_the_resumed_page() {
    let cfg = accounts();
    let src = source(&cfg, 1, Feed::Merges);
    let closed = |first: usize| {
        let rows: Vec<_> = (first..first + 5)
            .map(|n| json!({"number":n, "updated_at":NEW, "pull_request":{"merged":false}}))
            .collect();
        Value::Array(rows)
    };
    let mut api = Fixture::default();
    for i in 0..MAX_PAGES {
        api = api.page(closed(5 * i + 1), true);
    }
    let (progress, items) = scan_window(src, &mut api, Some(&baseline(src)), NOW + 3600).unwrap();
    assert!(items.is_empty());
    // Pull 1 reopened, moving the unvisited merge from page 21 onto page 20.
    let mut last = closed(97);
    last[4]["pull_request"] = json!({"merged":true,"merged_at":NEW});
    let mut next = Fixture::default()
        .page(closed(2), true)
        .page(last, false)
        .page(json!([{"sha":sha(4)}]), false);
    let (_, items) = scan_window(src, &mut next, Some(&progress), NOW + 4000).unwrap();
    assert!(next.urls[1].as_str().ends_with("page=20"));
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].id, "101");
    assert_eq!(items[0].commits, [sha(4)]);
}

#[test]
fn a_missing_pagination_boundary_rewinds_before_advancing_the_window() {
    let cfg = accounts();
    let src = source(&cfg, 2, Feed::Inbox);
    let mut api = Fixture::default();
    for n in 1..=MAX_PAGES {
        api = api.page(json!([{"id":n, "created_at":NEW}]), true);
    }
    let (progress, _) = scan_window(src, &mut api, Some(&baseline(src)), NOW + 3600).unwrap();
    let mut next = Fixture::default()
        .page(json!([{"id":1, "created_at":NEW}]), true)
        .page(json!([]), false)
        .page(json!([{"id":21, "created_at":NEW}]), false);
    let (complete, items) = scan_window(src, &mut next, Some(&progress), NOW + 4000).unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].id, "21");
    assert!(next.urls[2].as_str().ends_with("page=2"));
    assert!(matches!(complete, Cursor::Window { sweep: None, .. }));
}

#[test]
fn release_backfill_revisits_the_front_and_keeps_old_drafts_in_scope() {
    let cfg = accounts();
    let src = source(&cfg, 0, Feed::Releases);
    let mut initial = Fixture::default()
        .page(json!([{"tag_name":"v3", "published_at":OLD}]), true)
        .page(json!([{"tag_name":"v2", "published_at":OLD}]), true);
    let (progress, items) = scan_window(src, &mut initial, None, NOW).unwrap();
    assert!(items.is_empty());
    // The shared pagination helper must still read and write 0.1.0 checkpoints.
    let saved = json!({"Window":{
        "since":NOW - OVERLAP, "seen":{},
        "sweep":{"started":NOW,"next_page":3,"baseline":true,"anchor":"v2"}
    }});
    assert_eq!(
        serde_json::to_value(&progress).unwrap()["Window"]["sweep"]["next_page"],
        3
    );
    let progress = serde_json::from_value(saved.clone()).unwrap();
    assert_eq!(serde_json::to_value(&progress).unwrap(), saved);
    let mut next = Fixture::default()
        .page(json!([{"tag_name":"v4", "published_at":NEW}]), true)
        .page(json!([{"tag_name":"v2", "published_at":OLD}]), true)
        .page(json!([{"tag_name":"v1", "published_at":NEW}]), false);
    let (_, items) = scan_window(src, &mut next, Some(&progress), NOW + 600).unwrap();
    assert_eq!(items.len(), 2);
    assert!(next.urls[2].as_str().ends_with("page=3"));
}

#[test]
fn branch_history_uses_the_range_between_tips_even_for_older_feature_commits() {
    let cfg = accounts();
    for index in 0..3 {
        let src = source(&cfg, index, Feed::Commits);
        let merge = json!({"id":sha(3), "sha":sha(3)});
        let feature = json!({"id":sha(2), "sha":sha(2), "committed_date":OLD});
        let mut api = Fixture::default()
            .page(json!([merge]), true)
            .page(json!([merge, feature]), false);
        let previous = Cursor::Head(Some(sha(1)));
        let (next, items) = scan_commits(src, &mut api, Some(&previous)).unwrap();
        assert_eq!(items.len(), 2);
        assert!(matches!(next, Cursor::Head(Some(v)) if v == sha(3)));
        let range = api.urls[1].as_str();
        match src.account.provider {
            Provider::Github => {
                assert!(range.contains(&format!("/compare/{}...{}", sha(1), sha(3))))
            }
            Provider::Forgejo => assert!(range.contains(&format!("sha={}&not={}", sha(3), sha(1)))),
            Provider::Gitlab => {
                assert!(range.contains(&format!("ref_name={}..{}", sha(1), sha(3))))
            }
        }
    }
}

#[test]
fn branch_backlog_resumes_the_same_range_after_restart() {
    let cfg = accounts();
    let src = source(&cfg, 0, Feed::Commits);
    let mut api = Fixture::default().page(json!([{"sha":sha(99)}]), true);
    for n in 1..=MAX_PAGES {
        api = api.page(json!([{"sha":sha(n as u32)}]), true);
    }
    let previous = Cursor::Head(Some(sha(0)));
    let (cursor, items) = scan_commits(src, &mut api, Some(&previous)).unwrap();
    assert_eq!(items.len(), MAX_PAGES);
    let saved = serde_json::to_string(&cursor).unwrap();
    let restored = serde_json::from_str(&saved).unwrap();
    let mut next = Fixture::one(json!([{"sha":sha(99)}]));
    let (cursor, items) = scan_commits(src, &mut next, Some(&restored)).unwrap();
    assert_eq!(next.urls.len(), 1);
    assert!(
        next.urls[0]
            .path()
            .ends_with(&format!("/compare/{}...{}", sha(0), sha(99)))
    );
    assert!(next.urls[0].as_str().ends_with("page=21"));
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].id, sha(99));
    assert!(matches!(cursor, Cursor::Head(Some(id)) if id == sha(99)));
}
