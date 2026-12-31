<div align="center">
  <img src="assets/brand/forge-digest-forge-avatar-transparent-512.png" width="160" alt="">
</div>

# Forge Digest

*Many forges. One digest.*

Forge Digest groups activity from GitHub, Codeberg, other Forgejo sites and
GitLab into one Linux desktop notification per check. Read the details later
with `forge-digest list`.

[Documentation](docs/reference.md) · [News](NEWS.md) · [Changelog](CHANGELOG.md) · [Artwork](assets/brand/README.md)

## Requirements

Building on Linux requires Bash, GNU Make and rootless Podman. The first
build downloads the toolchain and dependencies. The x86-64 binary runs
outside Podman with glibc 2.38+ and `libgcc_s`.

## Quick Start

From the repository root, build Forge Digest and run the offline demo:

```sh
make build
./target/release/forge-digest demo
```

The demo prints this digest:

```text
codeberg.org · team/editor
3 merged (34 commits)

github.com · team/docs
1 review request
```

Add `--notify` to test a desktop popup through D-Bus with a notification
daemon such as Mako.

Try three public repositories without a token, using a separate inbox:

```sh
example="$HOME/.local/state/forge-digest-example"
./target/release/forge-digest --config examples/config.toml \
  --state-dir "$example" check --no-notify
./target/release/forge-digest --state-dir "$example" list
```

The first successful check of each source is quiet. Run it again later to
see new activity.

<a id="install-for-your-account"></a>

## Installation

Install Forge Digest for your account. This replaces the executable and
keeps any existing configuration.

```sh
install -Dm755 target/release/forge-digest "$HOME/.local/bin/forge-digest"
config="${XDG_CONFIG_HOME:-$HOME/.config}/forge-digest/config.toml"
if [ ! -e "$config" ] && [ ! -L "$config" ]; then
  install -Dm600 examples/config.toml "$config"
fi
```

## Configuration

Edit `~/.config/forge-digest/config.toml` or the file under `$XDG_CONFIG_HOME`.
Change `repositories` in the matching account block. For example, on Codeberg:

```toml
[[accounts]]
provider = "forgejo"
url = "https://codeberg.org"
repositories = ["forgejo/forgejo"]
```

To follow new Git tags without published releases for this project, replace
the `repositories` line with:

```toml
repositories = [{ path = "forgejo/forgejo", tags = true }]
```

The initial tag scan is quiet. Add `commits = true` to follow the default
branch or `notify = false` to keep this project's feed items in `check`
and `list` without desktop popups.

See the [example config](examples/config.toml) for all three providers and
the [reference](docs/reference.md#repository-settings) for repository
settings, file locations and counts.

### Private Accounts

Store a [minimally scoped token](docs/reference.md#token-permissions) on a
single line in [Pass](docs/reference.md#pass), then unlock the key:

```sh
pass insert github/forge-digest
pass show -- github/forge-digest >/dev/null
```

Keep the token out of TOML. Give each extra account on the same host a
unique `name`:

```toml
[[accounts]]
provider = "github"
name = "private-github"
pass_entry = "github/forge-digest"
repositories = ["my-org/private-repo"]
```

If the key is locked, Forge Digest skips the account and retries next time.
`inbox = true` adds **account-wide** activity, including other repositories.

## Commands

With `~/.local/bin` on `PATH`:

| Command | Result |
| --- | --- |
| `forge-digest check` | Poll once and save new items. |
| `forge-digest watch` | Check now, then wait five minutes between checks by default. Stop with `Ctrl+C`. |
| `forge-digest status` | Show the unread count and summary. |
| `forge-digest list` | Show unread titles and links. |
| `forge-digest clear` | Clear local items. Keep checkpoints and remote read status. |

Use `--no-notify` with `check` or `watch` for terminal use. `status` and
`list` support `--json` for tools like [Waybar and Rofi](examples/README.md#waybar-and-rofi).

Choose **one schedule per inbox**:

- `watch` stays running. Restart it after editing the config.
- The [systemd user timer](examples/README.md#systemd-user-timer) starts
  `check` five minutes after the previous run exits.

## Development

Run these commands from the host:

```sh
make verify        # Formatting, Clippy, ShellCheck and offline tests
make test-desktop  # Headless Mako and desktop example tests
make dist          # Local Linux binary and SHA-256 checksum
make shell         # Development container at /workspace
```

The development container mounts the checkout read-write. Keep credentials
outside it. Run `make lock` on the host and review `Cargo.lock` before committing.

This project is hosted on both [Codeberg](https://codeberg.org/rch/forge-digest)
and [GitHub](https://github.com/rchar01/forge-digest), with Codeberg as the
primary repository. Issues and pull requests are welcome on either platform.

## License

[MIT License](LICENSE)
