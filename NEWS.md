# Forge Digest News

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
