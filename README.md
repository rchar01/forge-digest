<div align="center">
  <img src="assets/brand/forge-digest-forge-avatar-transparent-512.png" width="160" alt="">
</div>

# Forge Digest

*Many forges. One digest.*

Follow GitHub, Codeberg, other Forgejo instances and GitLab from a Linux
desktop. Forge Digest groups changes into one notification per check. Open
the local inbox for titles and browser links when you have time to read them.

```text
codeberg.org · team/editor
3 merged (34 commits)

github.com · team/docs
1 review request
```

The Rust executable uses HTTPS GET requests and the standard desktop
notification service over D-Bus. You can also use it from a terminal with
notifications disabled. Waybar, Rofi and systemd are optional.

See [News](NEWS.md) for highlights and the [changelog](CHANGELOG.md) for
implementation changes.

## Quick Start

From the checkout on Linux, build with Bash, GNU Make and rootless Podman.
The first build downloads the development image, tools and locked dependencies.
The resulting binary runs outside Podman. The x86-64 build uses glibc
2.38 or later and `libgcc_s`.
Preview the example above without a token, configuration file or forge request:

```sh
make build
./target/release/forge-digest demo
```

To try a real popup, run `./target/release/forge-digest demo --notify` in
your graphical session. A notification daemon such as Mako must be running.

Review [examples/config.toml](examples/config.toml). It follows three public
repositories without signing in. Try a single check with a separate inbox:

```sh
./target/release/forge-digest --config examples/config.toml \
  --state-dir "$HOME/.local/state/forge-digest-example" check --no-notify
```

The first successful check of each source quietly records a starting point.
Run the same command later to see changes. To read the example inbox:

```sh
./target/release/forge-digest --state-dir "$HOME/.local/state/forge-digest-example" list
```

### Install for Your Account

The following commands install the executable in `~/.local/bin` and create
a private configuration. They replace files at those destinations, so skip
the configuration step if you already have settings to keep.

```sh
install -Dm755 target/release/forge-digest "$HOME/.local/bin/forge-digest"
install -Dm600 examples/config.toml "${XDG_CONFIG_HOME:-$HOME/.config}/forge-digest/config.toml"
```

With `~/.local/bin` on `PATH`, edit your repository list and run:

```sh
forge-digest check
forge-digest watch
```

`watch` checks immediately and then waits five minutes between checks by
default. Stop with `Ctrl+C`. Restart it after editing the configuration.
See [Desktop Integration](examples/README.md) to start it at login, show
the unread count in Waybar or open items from Rofi.

## Configuration

The default file is `${XDG_CONFIG_HOME:-$HOME/.config}/forge-digest/config.toml`.
Use `--config PATH` to select another file.

```toml
interval = 300

[notifications]
enabled = true
group_by = "repository"
issues = true
merges = true
commits = false
releases = true
mentions = true

[[accounts]]
provider = "forgejo"
url = "https://codeberg.org"
repositories = ["forgejo/forgejo"]

[[accounts]]
provider = "gitlab"
name = "work"
url = "https://gitlab.example.org"
token_file = "~/.config/secrets/forge-digest/work"
inbox = true
repositories = ["group/subgroup/project"]
```

- `interval` is in seconds, from 60 through 86400. `group_by` accepts
  `repository` or `account`. `enabled = false` disables popups while retaining
  local activity. The other notification settings select which events to collect.
- Repeat `[[accounts]]` for each connection. `provider` accepts `github`,
  `forgejo` or `gitlab`. GitHub and GitLab default to their public sites.
  Supply the HTTPS **web** URL for Forgejo and self-hosted sites, including
  any installation prefix. Forge Digest adds the API path. Names default to
  the hostname. Give each identity a unique `name`, including when using
  multiple accounts on one host. Keep it stable across token rotations.
- `repositories` selects projects for issue, merge, release and optional
  default-branch tracking. Use `owner/repo` or a GitLab project path with
  all subgroups. Omit the list to follow only your personal inbox.
- `inbox = true` collects the **whole account inbox**, including projects
  outside `repositories`. It requires `token_file`. With repositories
  selected, the inbox defaults to off. With only a token, it defaults to on.
- `mentions = false` filters inbox entries identified as mentions. GitHub
  reports a thread reason and GitLab reports a to-do action. Forgejo does
  not supply a mention reason, so its threads appear as notifications.

### Private Accounts

Use a separate, minimally scoped token for each account. Put one token on
one line in a regular file you own, mode `0600`, in a directory you own,
mode `0700`. Use an absolute `token_file` path or a path starting with `~/`.
Keep credentials outside the checkout. Never put a token in the URL or TOML.

| Provider | Personal inbox | Selected repositories |
| --- | --- | --- |
| [GitHub](https://docs.github.com/en/rest/activity/notifications) | Classic personal access token with `notifications` | For private projects use a separate fine-grained token with read access to Issues, Pull requests and Contents as needed. |
| [Forgejo](https://forgejo.org/docs/latest/user/authentication/token-scope/) | `read:notification` | `read:issue` for issues and pull metadata; `read:repository` for commit details and releases. Repository-specific tokens exclude inbox access. |
| [GitLab](https://docs.gitlab.com/api/todos/) | Pending to-dos with `read_api` | `read_api` or the corresponding fine-grained read permissions. |

Use two named accounts to separate inbox and repository tokens. GitHub's
classic `notifications` scope also grants some write permissions. Forge Digest
only makes GET requests and never marks remote items read.

Review any config before using it: the URL determines where credentials go.
The client verifies HTTPS certificates and refuses redirects. For authenticated
accounts, the config file and all its parent directories must be owned by you
or root and free of symlinks. Remove group and public write access from the
config file. Use directories without group or public write access, except
for sticky directories such as `/tmp`.

## Local Inbox

| Command | Result |
| --- | --- |
| `forge-digest check` | Poll once, save changes and print the new digest. |
| `forge-digest watch` | Repeat checks until stopped. |
| `forge-digest status` | Show the unread count and grouped summary. |
| `forge-digest list` | Show individual items with browser links. |
| `forge-digest clear` | Clear local unread items and retain polling checkpoints. |
| `forge-digest demo` | Print sample activity. Add `--notify` to test the desktop. |

`check` and `watch` accept `--no-notify`. `status --json` returns `unread`
and `summary`. `list --json` returns an array with `account`, `repository`,
`kind`, `id`, `title` and `url`. For merges, `commits` lists the known
commit IDs and `truncated: true` indicates an incomplete count. Neither
command contacts a forge.

State defaults to `${XDG_STATE_HOME:-$HOME/.local/state}/forge-digest`.
Unread items remain until you clear them, including items from removed
accounts. This private directory can contain repository names, titles and
URLs. Use `--state-dir DIR` consistently for separate profiles; `--config`
alone shares the current inbox and checkpoints. Only one writer can update
the inbox at a time. `list` and `status` remain available during checks.

Popups show up to three groups and a count of the remaining groups. They
omit item titles. Use `group_by = "account"` to keep repository names out
of popups. `status` shows all unread groups.

### What the Counts Mean

- One updated inbox thread or pending GitLab to-do counts as one item. A
  later update replaces its previous local entry. Repository activity and
  personal notifications are separate sources and can refer to the same work.
- Each newly created issue, published release or merged request counts as
  one item. The commit count in parentheses counts unique commit IDs across
  the merged requests in each repository. Squashing and rebasing can change
  what lands on the target branch. A `+` marks a lower bound. GitHub lists
  at most 250 commits per pull request, and Forge Digest reads up to 20
  pages per request. A failed commit lookup still records the merge.
- `commits = true` separately counts commits reachable from the new
  default-branch tip that were absent from the previous tip. This includes
  merged work and can include rewritten commits after a force push.

### Polling and Failures

The timestamp checks overlap by five minutes. Forge Digest reads up to
20 pages per feed per check and resumes larger scans on later checks.
For GitHub and Forgejo releases it checks the first page and rotates
through older pages to find newly published drafts. Polling can miss
short-lived inbox items, delayed updates or entries that move between pages.

If a feed fails, its checkpoint stays in place and other feeds can still
succeed. After a timeout or HTTP 5xx response, leave the state in place
and try `check` later. `watch` retries automatically. When an API reports
a rate limit, Forge Digest remembers when to try again. A longer interval
or fewer repositories can help, especially with unauthenticated GitHub
requests.

`check` exits with status 1 if a source, commit lookup or desktop delivery
fails. It saves the local inbox before sending a popup. Failed popups are
not replayed; use `list` to see the saved items. `watch` keeps polling and
logs a short error on failed checks. Run `check` in a private terminal for
details. Invalid CLI arguments exit with status 2.

## Development

```sh
make help
make verify
make test-desktop
make dist
make shell
```

Run these targets from the checkout. `make shell` opens Bash with the
checkout mounted read-write at `/workspace`. The regular development
container has a disposable home, no network and no host credentials or
session sockets mounted. Keep private files out of the checkout, including
files ignored by Git.

`make verify` runs formatting checks, Clippy, ShellCheck and offline tests.
Use `make test` for the Rust suite alone or
`./scripts/in-container ./scripts/test github` to filter tests.
Run `make test-desktop` from the host to build the optional desktop image
and test Mako in a private headless Sway session. It also checks the Waybar
command and the Rofi example with a simulated selection.

Commit `Cargo.lock` with dependency changes. `make lock` resolves dependencies
again with network access and mounts only the manifest. Review the resulting
lockfile before rebuilding. `make dist` writes a native Linux executable and
a matching `.sha256` file to `dist/` for attaching to a forge release.

## License

Forge Digest and its [artwork](assets/brand/README.md) are licensed under
the [MIT License](LICENSE).
