# ipRotate for Omarchy

An Omarchy bar widget for Cloudflare WARP: connection state, IPv4 block,
egress address, IP rotation, power, and per-app exclusion in hot.

It is a bar widget, not a standalone window: it loads inside `omarchy-shell`
at login. The installer also adds an **ipRotate** entry to the app launcher,
which is only a shortcut that opens the same popup.

This repository **is** the Omarchy plugin: `manifest.json`, the QML files,
`helper/` and `i18n/` live at the root and are installed as a git-managed
checkout in `~/.config/omarchy/plugins/omarchy-rotate/`. The old standalone
`omarchy-rotate.sh` is no longer installed in `~/.local/bin`; it is now the
bundled engine at `helper/omarchy-rotate.sh` that the widget's Python helper
drives internally.

## What works

- **Bar entry with planet icon.** The planet is shown connected or
  disconnected (urgent color). When WARP is connected and apps are excluded,
  the excluded count is drawn small in the bottom-right corner of the icon,
  with its bottom aligned to the icon and respecting the bar margins.
- **One-row compact panel (380 px).** Icon, name with live status, rotate
  button and power button in a single header row, followed by the IPv4 block
  state and the current egress address.
- **Rotate IP.** Rotates the WARP egress IP immediately (ignoring the
  cooldown) and turns WARP on first if it was off. The button spins while the
  helper works.
- **Turn off.** Shown only while WARP is on; turns WARP off and removes the
  IPv4 block. Both header buttons are icon-only with tooltips.
- **Applications outside WARP.** Any app from the menu, including Google
  Chrome, can be excluded or included in hot. Changes apply immediately, also
  to already-open apps, without reconnecting or rotating WARP.
- **Nothing excluded on a fresh install.** Chrome and every other app stay on
  WARP until you exclude them from the panel.
- **Search and keyboard.** The search field receives focus when the panel
  opens, shows a visible caret, filters as you type, and moves selection with
  `↑`/`↓`; `Enter` toggles the selected app and `Esc` clears the query (a
  second `Esc` closes the panel).
- **Excluded-first ordering.** Excluded apps appear first and the rest
  alphabetically, also inside search results. Deactivating an app returns it
  to its alphabetical place and keyboard selection follows the same app.
- **Automatic refresh.** Full status with egress probes and the app list
  refresh when the panel opens and after every action; local fast status
  refreshes periodically in the background. There is no refresh button, but
  IPC `refresh` is available.
- **Omarchy integration.** Native components (`BarWidget`, `WidgetButton`,
  `KeyboardPanel`, `Button`, `Toggle`, `TextField`, `BorderSurface`,
  `WheelScroll`), active theme tokens, motion, English/Spanish translations,
  and an app-launcher shortcut installed by `install.sh`.
- **WARP rotation core.** Blocks IPv4 inside the tunnel so egress uses IPv6,
  reconnects in levels, verifies that the egress IP really changed, keeps a
  watchdog that lifts the block if IPv6 is lost, and honors cooldowns.
- **Hot app exclusion.** Uses `cgroup v2` plus `nftables`; excluded apps leave
  through the normal connection while the rest of the system stays on WARP.
- **Git-managed plugin.** Repo root is the plugin; `install.sh` installs,
  updates and uninstalls it as a git-managed Omarchy plugin, and the old
  standalone script is removed automatically when upgrading.

## Requirements

- Omarchy with `omarchy-shell`, `jq`, `git` and `python3` (all part of a
  normal Omarchy install).
- `bash`, `systemd`, `nftables`, `curl`, `sudo` and Cloudflare WARP
  (`warp-cli` / `warp-svc`).
- Optional: `gum` for prompts, `notify-send` for error notifications, and
  Google Chrome for Chrome exclusion.

Run the widget as your normal user; never as root. The engine asks for `sudo`
only for the system operations that need it.

## Install

One command installs the plugin as a git checkout, enables the bar widget and
adds the app-launcher entry:

```bash
curl -fsSL https://raw.githubusercontent.com/ikermiranda98/omarchy-iprotate/main/install.sh | bash
```

Or do the two steps yourself:

```bash
omarchy plugin add https://github.com/ikermiranda98/omarchy-iprotate --enable --yes
~/.config/omarchy/plugins/omarchy-rotate/install.sh
```

There is no separate daemon or autostart entry: the widget is part of the
shell, so it starts with the desktop session. The **ipRotate** entry in the app
launcher is just a shortcut to the popup. Click the planet icon, the launcher
entry, or run `omarchy-shell omarchy-rotate toggle`.

### Update and remove

```bash
~/.config/omarchy/plugins/omarchy-rotate/install.sh              # update
~/.config/omarchy/plugins/omarchy-rotate/install.sh --uninstall  # remove
```

`--uninstall` removes the plugin, its launcher entry and icon, and the legacy
standalone script, but keeps your WARP state and exclusions in
`~/.local/state/warp-rotate/`. It asks first; add `--yes` for a script. The
equivalent manual commands are:

```bash
omarchy plugin update omarchy-rotate --yes
omarchy plugin remove omarchy-rotate --yes
rm -f ~/.local/share/applications/omarchy-rotate.desktop \
      ~/.local/share/icons/hicolor/scalable/apps/omarchy-rotate.svg
```

### From a script or a hotkey

```bash
omarchy-shell omarchy-rotate toggle
omarchy-shell omarchy-rotate open
omarchy-shell omarchy-rotate close
omarchy-shell omarchy-rotate refresh
omarchy-shell omarchy-rotate rotate
```

## Environment variables

The internal engine accepts the same environment variables as before:

```bash
COOLDOWN=300        # seconds between rotations
DEEP_COOLDOWN=900   # seconds between re-registrations
TRIES=8             # reconnects per level
TIMEOUT=25          # seconds waiting for "Connected"
WARP_MTU=1280       # tunnel MTU (1280-1500)
NOTIFY=0            # disable error notifications
AUTO_SUDOERS=0      # do not install the sudoers rule automatically
KILL_SOCKETS=0      # do not cut opencode connections while rotating
KILL_ALL=1          # cut all HTTPS (:443) if opencode has no connections
POST_ROTATE_CMD=    # command to run after rotating
OMARCHY_ROTATE_SCRIPT=/path/omarchy-rotate.sh  # override the helper's bundled engine
```

## Your data

| Path | Contents |
| --- | --- |
| `~/.config/omarchy/plugins/omarchy-rotate/` | Git-managed plugin, QML, helper and bundled engine. |
| `~/.local/state/warp-rotate/` | State, rotation history, Chrome preference, excluded apps and `.desktop` backups. |
| `~/.local/share/warp-rotate/warp-bypass-launch` | Launcher for generic excluded apps. |
| `~/.local/share/applications/google-chrome.desktop` and `com.google.Chrome.desktop` | Chrome overrides when Chrome exclusion is managed. |
| `~/.local/share/applications/<app>.desktop` | Overrides only for generic excluded apps. |
| `~/.local/share/applications/omarchy-rotate.desktop` | App-launcher shortcut to the widget popup. |
| `~/.config/systemd/user/omarchy-browser-prewarm.service.d/10-chrome-warp-bypass.conf` | User drop-in for Chrome bypass. |
| `~/.config/opencode/plugin/warp-rotate.ts` | Optional opencode quota-rotation plugin, regenerated when it exists. |

System files applied on demand by the engine:

- `/etc/nftables.d/warpv6.nft`, `/etc/nftables.d/chromebypass.nft`
- `/etc/systemd/system/warpv6.service`, `warpv6-watchdog.service`
- `/etc/systemd/system/chromebypass.service`, `chromebypass-watch.service`
- `/usr/local/lib/warp-rotate/v6-watchdog.sh`, `chromebypass-watch.sh`
- `/usr/local/bin/chrome-warp-bypass`
- `/etc/sudoers.d/warp-rotate`

Nothing inside `/usr/share/omarchy/` is modified.

## Test the backend alone

```bash
cd ~/.config/omarchy/plugins/omarchy-rotate/helper
printf '%s\n' '{"cmd":"fast"}' '{"cmd":"apps"}' '{"cmd":"quit"}' \
  | python3 rotate_helper.py
```

The helper speaks one JSON object per line on stdin/stdout. Add `2>` to see
diagnostics. The engine can also be inspected directly while debugging:

```bash
~/.config/omarchy/plugins/omarchy-rotate/helper/omarchy-rotate.sh --status
~/.config/omarchy/plugins/omarchy-rotate/helper/omarchy-rotate.sh --status --json --fast
```

## Development

```bash
python3 -m unittest discover -s tests -v
python3 -m py_compile helper/*.py
omarchy plugin validate .
bash -n install.sh
bash -n helper/omarchy-rotate.sh
desktop-file-validate packaging/*.desktop
```

GitHub Actions runs the Python tests, JSON checks, shell syntax checks and
desktop-entry validation on every push to `main` and on pull requests.

## How it works

### Widget and plugin

- The repository is the Omarchy plugin: `manifest.json`, `BarWidget.qml`,
  `Backend.qml`, `Controls.qml`, `helper/` and `i18n/` live at the root.
- `helper/rotate_helper.py` is a persistent Python process that talks
  newline-delimited JSON to QML and runs `helper/omarchy-rotate.sh` with
  `WARP_ROTATE_NO_TTY=1` and `NOTIFY=0` (no terminal, no duplicate
  notifications).
- Fast status refreshes every few seconds; full status with egress probes and
  the app list refresh on open, on `refresh` IPC and after actions.
- The UI uses native Omarchy components, active theme tokens and English /
  Spanish translations.

### WARP rotation

- Blocks IPv4 inside the tunnel interface (`table ip warpv4block`), allowing
  DNS and traffic marked by excluded apps.
- A watchdog verifies the tunnel keeps IPv6; if lost, it removes the block so
  the machine does not lose connectivity.
- Forces WARP reconnects in levels and confirms the IPv6 egress address really
  changed.
- State and history live in `~/.local/state/warp-rotate/`.

### App exclusion (Chrome and generic apps)

- Each excluded app launches inside `chromebypass.slice` through a
  `systemd-run` wrapper; generic apps use a `.desktop` override and Chrome uses
  its own launcher.
- An `nftables` table (`inet chrome_bypass`) marks packets from that slice and
  masquerades them so they leave through the normal connection.
- When exclusion is active, `ip warpv4block` accepts marked traffic before
  rejecting IPv4 inside the tunnel.
- `chromebypass-watch.service` keeps the accept rules in `inet cloudflare-warp`
  when WARP recreates its firewall on connect or reload.
- Disabling the last exclusion removes the tables and rules; apps return to
  WARP with the current IP without reconnecting.
- Generic app state lives in `~/.local/state/warp-rotate/excluded-apps`; Chrome
  keeps its own preference in `chrome-bypass` (`on`/`off`).

## Troubleshooting

- **Bar icon is red/urgent:** WARP is disconnected or its service is stopped.
  Open the panel and press Rotate IP to connect and rotate, or check
  `warp-cli --accept-tos status`.
- **No ipRotate entry in the app launcher:** run
  `~/.config/omarchy/plugins/omarchy-rotate/install.sh`. The entry is only a
  shortcut; the widget itself loads with the shell at login.
- **Widget missing after installing:** run `omarchy plugin enable omarchy-rotate`
  and `omarchy-shell shell rescanPlugins`, or restart the shell with
  `omarchy restart shell`.
- **Apps still go through WARP:** verify the app id with the panel search and
  check the state file and `systemctl is-active chromebypass.service`.
- **Rotation asks for a password:** run the engine once in a terminal with
  `--install-sudoers`, or let the helper's first rotation install the limited
  rule.
- **QML errors:** check
  `journalctl --user -u omarchy-shell` or the shell log for `omarchy-rotate`.
- **State looks stuck:** status and history are under
  `~/.local/state/warp-rotate/`; removing the state directory resets
  preferences without touching system files.

## License

GPL-3.0. See `LICENSE` and `NOTICE`.
