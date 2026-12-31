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
`status` shows all unread groups. GitHub reports a thread reason and GitLab
reports a to-do action. Forgejo supplies no mention reason, so its threads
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
| `url` | HTTPS web URL including any installation prefix. Required for Forgejo and self-hosted sites. GitHub and GitLab default to their public sites. Forge Digest adds the API path. |
| `name` | Defaults to the hostname. Give each account a unique, stable name, including when rotating tokens. Use up to 100 ASCII letters, digits, dots, dashes or underscores. |
| `repositories` | List `owner/repo` paths or [inline tables](#repository-settings). Include all subgroups in GitLab paths. Omit for an inbox-only account. |
| `inbox` | Collect the **whole account inbox**, including projects outside `repositories`. Requires a credential. Defaults to off with selected repositories and on with only a credential. |
| `pass_entry` or `token_file` | Choose one credential source per private account. Public repositories need neither. |

### Repository Settings

You can mix path strings and inline tables in one account. List each path
once per account, even if the spelling differs only in case:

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

If a tag already has a published release, only the release is eligible.
With `releases = false`, you get standalone tags only. A draft or scheduled
release leaves the tag eligible until publication. If you also follow
releases, a later publication replaces the matching unread tag.

Tag checks need read access to both tags and releases, even with
`releases = false`. Each check reads up to three tag pages. When new names
need checking, Forge Digest reads up to 20 additional release pages per
repository. A failed or incomplete lookup defers the batch until a later
check.

The private checkpoint retains every observed tag name, including after
`clear`. Its size grows with the number of names. Version 0.1.0 cannot
read tag checkpoints; use a separate `--state-dir` if you need to keep
running that version.

## Credentials

Review the configured URL before adding a token: it determines where the
token goes. Forge Digest verifies HTTPS certificates, refuses redirects and
uses only GET requests. Keep tokens out of URLs, TOML, history and the checkout.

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

Use a dedicated [Pass](https://www.passwordstore.org/) entry containing one
token line without spaces or notes. Specify the relative name without `.gpg`.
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
file. Use an absolute path or one starting with `~/`. Store one token on
one line in a regular file you own (`0600`) inside a directory you own
(`0700`). Forge Digest rereads it on each poll. Locking Pass leaves it readable.

## Reading the Digest

- **Inbox:** An updated thread or pending GitLab to-do replaces its previous
  local entry. The inbox and repository feeds can both report the same work.
- **Merges:** `3 merged (34 commits)` counts three requests and 34 distinct
  commit IDs across those requests in the repository. Squashing and rebasing
  can change what lands on the target branch. A `+` marks a lower bound.
  GitHub lists at most 250 commits per pull request. Forge Digest reads up
  to 20 pages per request and saves the merge even if a commit lookup fails.
- **Branch commits:** `commits = true` counts commits reachable from the new
  default-branch tip that were absent from the previous tip. This can include
  merged work and rewritten history after a force push.

`status --json` returns `unread` and `summary`. `list --json` returns an array
with `account`, `repository`, `kind`, `id`, `title` and `url`. For
`kind: "tag"`, `id` is the case-sensitive Git tag name. For merges,
`commits` is present when commit IDs are known and `truncated: true` marks
an incomplete count.
Both commands read local state only.

## Polling and Failures

Time windows overlap by five minutes. Each scan reads up to 20 pages and
resumes on later checks. For tags and for GitHub and Forgejo release
notifications, Forge Digest revisits the first page and rotates through
older pages. Newly discovered tag names are checked together against
published releases in a separate scan. Short-lived items, delayed updates
and entries that move between pages can be missed.

| Symptom | What to do |
| --- | --- |
| Timeout or HTTP 5xx | Keep the state and retry later. The failed feed retains its checkpoint; other feeds can still succeed. |
| Rate limit | Forge Digest remembers when to retry. Increase the polling interval or follow fewer repositories, especially on unauthenticated GitHub connections. |
| Missing popup | Run `forge-digest list`. The inbox is saved before desktop delivery. Failed popups are not replayed. |
| `watch` reports a failed check | Run `forge-digest check` in a private terminal for details. `watch` retries automatically. |

`check` exits with status 1 if a source, commit lookup or desktop delivery
fails. Invalid CLI arguments exit with status 2.
