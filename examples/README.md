# Desktop Integration

Start with the [installation instructions](../README.md#install-for-your-account).
Run `forge-digest demo --notify` in your graphical session. Expect one
normal-priority notification. Your desktop's focus mode and timeout settings
apply to Forge Digest.

## Start at Login

Start **one** `forge-digest watch` process. With Hyprland, add the command
to the startup code you already use for session services, after the
notification daemon starts. In a Lua configuration, for example:

```lua
hl.on("hyprland.start", function()
    hl.exec_cmd("$HOME/.local/bin/forge-digest watch")
end)
```

For desktops that manage `graphical-session.target` through systemd,
[forge-digest.service](forge-digest.service) runs the executable from
`~/.local/bin`. To use it, install the unit and start it in your active
graphical session:

```sh
install -Dm644 examples/forge-digest.service "$HOME/.config/systemd/user/forge-digest.service"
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
module list such as `modules-right`. It uses `jq` to turn the cached status
into an unread count and tooltip. The module hides when the inbox is empty.

The example's click action runs [forge-digest-rofi](forge-digest-rofi).
Install the script from the project root:

```sh
install -Dm755 examples/forge-digest-rofi "$HOME/.local/bin/forge-digest-rofi"
```

Ensure Waybar's `PATH` includes `~/.local/bin`, Bash, `jq`, `rofi` and
`xdg-open`. The menu opens a selected item in your browser. Opening a link
leaves the local inbox unchanged. Run `forge-digest clear` to clear the
inbox when you have finished reading.

The bar and menu use the same local state as the CLI. Keep the watch process
running to collect new items. With a custom `--state-dir`, supply it to the
status and list commands in the examples as well.
