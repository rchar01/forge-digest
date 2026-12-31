# Desktop Integration

Start with the [installation instructions](../README.md#install-for-your-account).
Run `forge-digest demo --notify` in your graphical session. Expect one
normal-priority notification. Your desktop's focus mode and timeout settings
apply to Forge Digest.

## Start at Login

Choose **one schedule per inbox**. Both use the same credentials,
checkpoints and unread items. Stop the current schedule and remove its
startup command or disable its unit before switching. Run the installation
commands below from the checkout. They replace units with the same names.
If you set `XDG_CONFIG_HOME`, use the same value as your systemd user manager.

### Systemd User Timer

The [timer](forge-digest-check.timer) starts a [one-shot service](forge-digest-check.service)
about a second after activation. It runs `~/.local/bin/forge-digest check`
and waits five minutes after the command exits, even after a failed check.
No Forge Digest process runs between checks. Change `OnUnitInactiveSec` in
the timer to adjust the delay. The TOML `interval` applies only to `watch`.

Install both units, then start the timer in a desktop session with a
running notification daemon:

```sh
install -Dm644 -t "${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user" \
  examples/forge-digest-check.service examples/forge-digest-check.timer
systemctl --user daemon-reload
systemctl --user start forge-digest-check.timer
systemctl --user list-timers forge-digest-check.timer
```

For automatic startup, check `systemctl --user is-active graphical-session.target`:

- **Active:** Run `systemctl --user enable forge-digest-check.timer`.
  The desktop starts and stops the timer with the graphical session.
- **Inactive:** Some standalone compositors leave this target inactive.
  Run `systemctl --user start forge-digest-check.timer` from the session's
  startup hook after the notification daemon starts. Stop the timer from
  the logout hook if the user manager can outlive the session.

Use `systemctl --user status forge-digest-check.service` to inspect the last
result. The service discards command output to keep private repository
names out of the journal. Run `forge-digest check` in a private terminal
for details. For [Pass](../README.md#private-accounts), make sure the user
manager can find `pass`, GnuPG and the same store as your terminal.

To stop the timer and disable automatic startup:

```sh
systemctl --user disable --now forge-digest-check.timer
```

Remove any session startup hook you added. Only the timer needs enabling;
it starts the one-shot service as needed.

### Built-in Watch Loop

`forge-digest watch` checks immediately and stays running between checks.
With Hyprland, add the command to the startup code you already use for
session services, after the notification daemon starts. In a Lua
configuration, for example:

```lua
hl.on("hyprland.start", function()
    hl.exec_cmd("$HOME/.local/bin/forge-digest watch")
end)
```

On desktops that manage `graphical-session.target`, you can have systemd
supervise the same `watch` process with [forge-digest.service](forge-digest.service).
The service restarts the watcher after 30 seconds if the process fails.
Use this in place of a compositor startup command:

```sh
install -Dm644 -t "${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user" \
  examples/forge-digest.service
systemctl --user daemon-reload
systemctl --user enable --now forge-digest.service
```

Use `systemctl --user restart forge-digest.service` after changing settings.
To stop it and disable startup:

```sh
systemctl --user disable --now forge-digest.service
```

## Waybar and Rofi

[waybar.jsonc](waybar.jsonc) defines `custom/forge-digest`. Merge the
module into your Waybar configuration and add `"custom/forge-digest"` to a
module list such as `modules-right`. Every 15 seconds, it uses `jq` to turn
the cached status into an unread count and tooltip. The module hides when
the inbox is empty.

The example's click action runs [forge-digest-rofi](forge-digest-rofi).
Install the script from the project root:

```sh
install -Dm755 examples/forge-digest-rofi "$HOME/.local/bin/forge-digest-rofi"
```

Ensure Waybar's `PATH` includes `~/.local/bin`, Bash, `jq`, `rofi` and
`xdg-open`. You can also run `forge-digest-rofi` directly. The menu shows
repository names even when you
[group by account](../docs/reference.md#notifications).

Selecting a row opens its saved link in your browser. If a direct link is
unavailable, the link can lead to the repository or forge home page. The
GitLab tag `new` opens the tags list because GitLab reserves that name for
its tag creation form. Opening a link leaves the local inbox unchanged.
Run `forge-digest clear` when you have finished reading.

The bar and menu use the same local state as the CLI. Either schedule can
collect new items. With a custom `--state-dir`, supply it to the status
and list commands in the examples as well.
