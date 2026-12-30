# Forge Digest

## Behavior

- Keep the Linux CLI usable without Waybar, Rofi or systemd. The optional
  examples consume the same local data as `list` and `status`.
- Fetch only over authenticated or public HTTPS GET endpoints. Keep
  certificate verification on, refuse redirects and build API paths locally.
  Never log headers, response bodies or tokens.
- Keep account-wide inbox collection separate from selected repositories.
  Preserve quiet first checks, per-source checkpoints and local-only `clear`.
  Count original request commits separately from default-branch history.
- Keep new settings, example TOML and the README consistent. Update
  `NEWS.md` for user-facing highlights and `CHANGELOG.md` for changes.

## Development

- `make shell` opens the rootless Podman environment at `/workspace`.
  Use `./scripts/in-container COMMAND ...` for one command. Keep credentials
  outside the checkout and never use a real inbox in the test suite.
- `make fmt` formats Rust. `make verify` runs lint and offline tests. Add
  provider fixtures to `src/poll/tests.rs` and command tests to `tests/cli.rs`.
- Run `make test-desktop` from the host for changes to notifications or
  desktop examples. It creates a private headless session inside Podman.
- Keep `Cargo.lock` under version control. Review dependency updates after
  `make lock`. `make dist` prepares local files only.
