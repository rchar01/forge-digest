# Forge Digest Changelog

## 0.2.1 — 2026-12-31

### Changed

- Added a [feature overview](README.md#features) and documented JSON output,
  state recovery and the limits of GitLab to-do updates, merge commit counts
  and [Git tag checks](docs/reference.md#git-tags).
- Updated the [systemd installation examples](examples/README.md#start-at-login)
  to respect `XDG_CONFIG_HOME`.

### Fixed

- Fixed missing [standalone tag alerts](docs/reference.md#git-tags) on
  Forgejo projects with releases disabled. If the release list returns
  HTTP 404, Forge Digest checks the repository settings before announcing tags.

## 0.2.0 — 2026-12-31

### Added

- Inline tables in `repositories` to override `issues`, `merges`, `commits`,
  `releases` and `tags` per repository. Set `notify = false` to exclude that
  repository's feeds from popups while keeping `check` output, local unread
  items and account-wide inbox notifications.
- Opt-in [Git tag tracking](docs/reference.md#git-tags) on GitHub, Forgejo
  and GitLab. Checks skip tags with published releases, resume long scans
  and replace an unread tag when its release arrives. Use a separate
  `--state-dir` to run version 0.1.0 alongside a tag-enabled inbox.

### Changed

- **Breaking:** Each account now rejects repository paths that differ only
  in case. Keep one spelling per repository so a duplicate cannot bypass a
  mute.
- Use full, case-sensitive Git tag names for release IDs in `list --json`.
  Display titles still omit control characters and stop at 512 characters.
- Linked both project repositories and set Codeberg as the primary source.
- Shortened the quick start and moved settings, token permissions and
  troubleshooting to the [reference](docs/reference.md).

## 0.1.0 — 2026-12-30

### Added

- `check` and `watch` for read-only GitHub, Forgejo and GitLab polling.
  Repository feeds cover new issues, merged requests, releases and optional
  default-branch commits.
- Grouped desktop notifications with per-repository commit deduplication
  and an offline `demo` command.
- A private local inbox with per-source checkpoints, resumable pagination,
  rate-limit handling, `list` and `status` JSON output, and a local-only
  `clear` command.
- [Configuration and desktop examples](examples/README.md) for systemd,
  Waybar and Rofi.
- A Podman development environment, offline tests, headless Mako checks
  and a `make dist` target for Linux binaries and checksums.
- [Merge Bell artwork](assets/brand/README.md) for the README and forge
  avatar, with an editable SVG, a CSS specification and two PNG exports.
- [`pass_entry`](README.md#private-accounts) for noninteractive Pass
  lookups with a timeout and per-account retries. Existing `token_file`
  configurations still work.
- An optional [systemd user timer](examples/README.md#systemd-user-timer)
  and one-shot service that run `check` five minutes after each run ends.
