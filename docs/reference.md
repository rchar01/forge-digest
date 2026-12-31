# Forge Digest Reference

See the [quick start](../README.md#quick-start) for a first check and the
[desktop examples](../examples/README.md) for scheduling, Waybar and Rofi.

## Files and Profiles

| Purpose | Default path | Override |
| --- | --- | --- |
| Configuration | `~/.config/forge-digest/config.toml` | `XDG_CONFIG_HOME` or `--config PATH` |
| Inbox and checkpoints | `~/.local/state/forge-digest/` | `XDG_STATE_HOME` or `--state-dir DIR` |

The XDG variables set the base directories. The command-line flags select
the exact file or directory. To keep profiles separate, give each its own
`--state-dir` and use it with every command, including `list` and `clear`.

The private state directory can contain repository names, titles and URLs.
Removing an account leaves its unread items in place. Only one writer can
update the inbox at a time; `list` and `status` remain available during checks.

### State Permissions and Recovery

Forge Digest creates the state directory and files on the first write.
If you create or restore them yourself, use `0700` for the directory and
`0600` for `state.json` and `write.lock`. You must own all three. Forge
Digest rejects symlinks and group or public access to these paths.

If you see `invalid state.json`, stop `watch` or the timer and keep a
private copy of the state directory. `clear` refuses to overwrite an
unreadable inbox. Restore a known good backup, or choose a fresh
`--state-dir` to leave the original files untouched. A fresh directory
starts with an empty inbox and quiet first checks.

## Configuration

The [example TOML](../examples/config.toml) shows the defaults. Set `interval`
before the first table. It controls the delay between `watch` checks in
seconds (60–86400, default 300). The systemd timer uses `OnUnitInactiveSec`.

### Notifications

| `[notifications]` key | Default | Effect |
| --- | --- | --- |
| `enabled` | `true` | Set to `false` to collect activity without popups. |
| `group_by` | `"repository"` | Use `"account"` to hide repository names in popups. |
| `issues` | `true` | Collect newly opened issues. |
| `merges` | `true` | Collect merged pull and merge requests and count their commits. |
| `releases` | `true` | Collect published releases. |
| `tags` | `false` | Collect new Git tags without a published release. |
| `commits` | `false` | Track default-branch history separately. |
| `mentions` | `true` | Set to `false` to filter inbox items identified as mentions. |

Popups omit titles and show up to three groups plus the number remaining.
`status` shows all unread groups. `group_by` also controls the `check`
summary, text `list` headings and the `status` summary used by Waybar.
`list --json` retains repository names, so they remain visible in Rofi.

GitHub thread reasons and GitLab to-do actions distinguish mentions and
review requests. `mentions = false` filters new mentions only. Review
requests still appear. Forgejo supplies no mention reason, so its threads
appear as notifications.

### Accounts

Repeat `[[accounts]]` for each connection. This example follows a private
GitLab project and the account's pending to-dos:

```toml
[[accounts]]
provider = "gitlab"
name = "work"
url = "https://gitlab.example.org"
pass_entry = "gitlab/forge-digest-work"
repositories = ["group/subgroup/project"]
inbox = true
```

| Key | How to set it |
| --- | --- |
| `provider` | `github`, `forgejo` or `gitlab`. |
| `url` | HTTPS web URL including any installation prefix. Required for Forgejo and self-hosted sites. GitHub and GitLab default to their public sites. |
| `name` | Defaults to the hostname. Give each account a unique, stable name, including when rotating tokens. Use up to 100 ASCII letters, digits, dots, dashes or underscores. |
| `repositories` | List `owner/repo` paths or [inline tables](#repository-settings). Include all subgroups in GitLab paths. Omit for an inbox-only account. |
| `inbox` | Collect the **whole account inbox**, including projects outside `repositories`. Requires a credential. Defaults to off with selected repositories and on with only a credential. |
| `pass_entry` or `token_file` | Choose one credential source per private account. Public repositories need neither. |

Each account needs at least one enabled repository feed or an active
inbox. For repository feeds only, set `inbox = false` explicitly. With
that setting, removing the last repository causes a configuration error.

### Repository Settings

Use ASCII letters, digits, dots, dashes and underscores in each part of a
repository path. Empty parts, `.` and `..` are invalid. List each path once
per account, even if the spelling differs only in case. You can mix path
strings and inline tables:

```toml
repositories = [
  "team/docs",
  { path = "team/app", issues = false, commits = true, notify = false },
  { path = "team/lib", issues = false, merges = false, tags = true },
]
```

Each of `issues`, `merges`, `commits`, `releases` and `tags` inherits its
value from `[notifications]` unless you override it. With the defaults,
`team/docs` follows issues, merges and releases. `team/app` skips issues
and adds default-branch commits. `team/lib` follows releases and standalone
Git tags.

`notify = false` excludes only that repository's feed items from popups.
`check` still reports them and saves them as unread locally. Setting
`enabled = false` in `[notifications]` or passing `--no-notify` to `check`
or `watch` suppresses all popups, even with `notify = true`.

Repository settings never filter or mute the account-wide inbox, even for
threads from the same repository. `mentions` and `group_by` remain global.

Turning off a feed keeps its saved checkpoint. When you turn it back on,
Forge Digest can pick up changes that happened while it was off. The first
successful check of a new feed is quiet.

### Git Tags

`tags = true` follows both lightweight and annotated tags. The first scan
records existing names quietly, which can take several checks. Tags first
seen during that scan also become part of the baseline. Afterward, a new
name can trigger an alert even when it points to an old commit. Moving,
deleting or recreating a known name produces no further tag alerts.

When Forge Digest finds a published release for a tag, it skips the tag.
Set `releases = false` to follow standalone tags without release alerts.
Drafts and scheduled releases leave the tag eligible until publication.

Each check reads up to three tag pages per repository. To distinguish new
tags from published releases, Forge Digest reads up to 20 additional
release pages. If the project offers a release list, you need read access
to it even with `releases = false`.

On Codeberg and other Forgejo sites, use `tags = true` and `releases = false`
for projects that disable releases. If the first page of releases returns
HTTP 404 during a tag check, Forge Digest makes one extra request for
repository details. It treats the tags as standalone only if the repository
path matches and `has_releases` is `false`. Otherwise, as with any failed
or incomplete lookup, it retries on a later check. The separate release
feed still reports an error if you leave it enabled.

If a draft is published on a page already scanned, the resumed scan can
miss that change and report the tag as standalone. With `releases = true`,
a release collected later replaces the matching unread tag.

The private checkpoint retains every observed tag name, including after
`clear`. Its size grows with the number of names. Version 0.1.0 cannot
read tag checkpoints; use a separate `--state-dir` if you need to keep
running that version.

## Credentials

Review the configured URL before adding a token. For `https://github.com`,
Forge Digest sends API requests to `https://api.github.com`. For other
sites it adds the API path to the configured URL. Forge Digest verifies
HTTPS certificates, refuses redirects and uses only GET requests.

Keep tokens out of URLs, TOML, history and the checkout. For both Pass and
token files, use one line of printable ASCII without spaces or notes. The
entire input, including any trailing newline, must fit in 8,192 bytes.

For authenticated accounts, the configuration must be a regular file. It
and its parent directories must be owned by you or root, with no symlinks
or group or public write access. Sticky directories such as `/tmp` are
allowed as parents.

### Token Permissions

Use the narrowest permissions for the feeds you enable. Use separate named
accounts when the inbox and selected repositories need different tokens.

| Provider | Personal inbox | Selected private repositories |
| --- | --- | --- |
| [GitHub](https://docs.github.com/en/rest/activity/notifications) | Classic personal access token with `notifications` (also grants some write access). | Fine-grained token with read access to Issues, Pull requests and Contents as needed. Tags and releases use Contents. |
| [Forgejo](https://forgejo.org/docs/latest/user/authentication/token-scope/) | `read:notification`. Repository-specific tokens exclude inbox access. | `read:issue` for issues and pull metadata; `read:repository` for commit details, releases and tags. |
| [GitLab](https://docs.gitlab.com/api/todos/) | `read_api` for pending to-dos. | `read_api` or the corresponding fine-grained read permissions. |

### Pass

Use a dedicated [Pass](https://www.passwordstore.org/) entry.
Specify the relative name without `.gpg`.
Use ASCII letters, digits, dots, underscores and dashes in slash-separated
components. Avoid a leading dash, `.` or `..` components and sensitive names:
the entry name appears in the configuration and the `pass` command line.

Forge Digest runs `pass show` once per account poll with a ten-second timeout.
It needs a running GPG agent and a trusted `PATH` with `pass` and GnuPG. It
respects `PASSWORD_STORE_DIR` and `GNUPGHOME` and sets its own noninteractive
`PASSWORD_STORE_GPG_OPTS`.

If a lookup fails, Forge Digest skips the account and keeps its checkpoints.
Open the store if necessary and unlock the key in a terminal. For the `work`
example, run `pass show -- gitlab/forge-digest-work >/dev/null`. The next
check retries. Polling can refresh the agent's idle timeout; its maximum
cache lifetime still applies.

### Plaintext Token Files

`token_file = "~/.config/secrets/forge-digest/work"` selects a plaintext
file. Use an absolute path or one starting with `~/`. Store the token in
a regular file you own (`0600`) inside a directory you own (`0700`).
Neither the file nor its immediate parent can be a symlink. Forge Digest
rereads the file on each poll. Locking Pass leaves it readable.

## Reading the Digest

- **Inbox:** A newer GitHub or Forgejo thread update replaces its previous
  local entry. Forge Digest tracks pending GitLab to-dos by creation time,
  so editing the same to-do does not refresh its local copy. Reading an
  item on the forge leaves it in the local inbox. The inbox and repository
  feeds can both report the same work.
- **Merges:** `3 merged (34 commits)` counts three requests and 34 distinct
  commit IDs across those requests in the repository. Squashing and rebasing
  can change what lands on the target branch. A `+` marks a lower bound.
  GitHub lists at most 250 commits per pull request. Forge Digest reads up
  to 20 pages per request and saves the merge even if a commit lookup fails.
  Later checks do not retry failed lookups or fill in capped counts.
- **Branch commits:** `commits = true` counts commits reachable from the new
  default-branch tip that were absent from the previous tip. This can include
  merged work and rewritten history after a force push.

### JSON Output

Both commands read only local state:

- `forge-digest status --json` returns an object with the unread count
  (`unread`) and grouped text (`summary`).
- `forge-digest list --json` returns an array of unread items. Each has
  `account`, `repository`, `kind`, `id`, `title` and `url`. The repository
  can be empty for an inbox item. IDs are strings, even for numeric identifiers.

| `kind` | Activity | `id` |
| --- | --- | --- |
| `notification`, `mention`, `review` | Account notification, mention or review request | Thread or to-do ID |
| `issue` | New issue | Issue number within the repository |
| `merge` | Merged pull or merge request | Request number within the repository |
| `release`, `tag` | Published release or standalone Git tag | Case-sensitive tag name or a fallback ID for a malformed release |
| `commit` | Default-branch commit | Full commit ID |

To match a release to its tag, compare `account`, `repository` and the
case-sensitive `id`. Display titles are limited to 512 characters and may
replace control characters with spaces.

For merges, `commits` lists known commit IDs. `truncated: true` marks a
lower bound or an unavailable count. Forge Digest sets this flag at
GitHub's 250-commit limit, even if the request has exactly 250 commits.
If the lookup fails, `commits` is absent.

## Polling and Failures

Time windows overlap by five minutes. Long feed scans resume on later
checks in batches of up to 20 pages. For tags and for GitHub and Forgejo
release notifications, Forge Digest revisits the first page and rotates
through older pages. A separate scan checks new tag names against published
releases. Short-lived items, delayed updates and entries that move between
pages can be missed.

| Symptom | What to do |
| --- | --- |
| Timeout or HTTP 5xx | Keep the state and retry later. The failed feed retains its checkpoint; other feeds can still succeed. |
| Rate limit | Forge Digest remembers when to retry. Increase the polling interval or follow fewer repositories, especially on unauthenticated GitHub connections. |
| Missing popup | Run `forge-digest list`. The inbox is saved before desktop delivery. Failed popups are not replayed. |
| `watch` reports a failed check | Run `forge-digest check` in a private terminal for details. `watch` retries automatically. |

`check` exits with status 1 if a source, commit lookup or desktop delivery
fails. Invalid CLI arguments exit with status 2.
