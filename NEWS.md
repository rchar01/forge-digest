# Forge Digest News

## 0.2.1 — 2026-12-31

You can now follow [Git tags](docs/reference.md#git-tags) on Codeberg and
other Forgejo projects that disable releases. Set `tags = true` and
`releases = false` for the project. Keep your existing checkpoint so the
next check can pick up tags that a previous HTTP 404 blocked.

The [JSON reference](docs/reference.md#json-output) now explains each
activity kind and its ID in `forge-digest list --json`. If Forge Digest
cannot read your inbox, follow the
[recovery steps](docs/reference.md#state-permissions-and-recovery) to
preserve your local data.

## 0.2.0 — 2026-12-31

**Before upgrading:** If an account lists the same repository with
different capitalization, keep just one entry. Forge Digest now rejects
these duplicates so a second spelling cannot bypass a mute.

Choose [which feeds to follow](docs/reference.md#repository-settings) for
each repository. For a busy project, set `notify = false` to keep its feed
items in `check` and `list` without desktop popups. This leaves your
account-wide inbox unchanged. Existing path strings still work.

For projects that publish Git tags without creating releases, enable
[`tags = true`](docs/reference.md#git-tags). Forge Digest needs read access
to both tags and releases to tell them apart. The first scan quietly
records existing tags. Keep `releases` enabled to hear about a later
publication, which replaces the unread tag.

If you also run version 0.1.0, give it a separate `--state-dir` because it
cannot read tag checkpoints.

## 0.1.0 — 2026-12-30

Follow projects on GitHub, Codeberg, other Forgejo sites and GitLab. One
desktop notification groups new issues, releases, merged requests and their
commits. Connect your personal inbox to see notifications and GitLab to-dos
alongside project activity.

Try `forge-digest demo` without an account. Add `--notify` to test your
desktop. The [Quick Start](README.md#quick-start) walks through a first
check against public repositories.

Keep private tokens in [Pass](README.md#private-accounts) with `pass_entry`.
When a key is locked, Forge Digest skips that account without prompting.
Unlock it to resume on the next check.

Choose the built-in `watch` loop or a [systemd user timer](examples/README.md#systemd-user-timer).
The timer runs `check` and lets it exit, freeing memory between checks.

The first successful check of each source is quiet. Use `forge-digest list`
to revisit items after a popup expires and `forge-digest clear` to empty
the local inbox without changing the read status on any forge. The
[desktop examples](examples/README.md) show how to read the same inbox
from Waybar and Rofi.

For custom desktop launchers, the [Merge Bell icon](assets/brand/README.md)
is available as an SVG or a 512 × 512 PNG.
