# ipRotate for Omarchy

An Omarchy bar widget for Cloudflare WARP: connection state, IPv4 block,
egress address, IP rotation, power, and per-app and per-plugin exclusion in
hot.

It is a bar widget, not a standalone window: it loads inside `omarchy-shell`
at login. The installer also adds an **ipRotate** entry to the app launcher,
which is only a shortcut that opens the same popup.

This repository **is** the Omarchy plugin: `manifest.json`, the QML files,
`helper/` and `i18n/` live at the root and are installed as a git-managed
checkout in `~/.config/omarchy/plugins/omarchy-iprotate/`. The bundled engine
lives at `helper/omarchy-iprotate.sh` and is driven internally by the widget's
Python helper.

## What works

- **Bar entry with planet icon.** The planet keeps the bar's normal
  foreground colour in every state. While disconnected, a thin urgent-coloured
  ring follows the satellite's exact orbit (same radii and tilt) and breathes
  gently instead of turning the whole globe red or slashing it. When a rotation
  starts, the satellite erases that ring behind its path until it is gone at
  the end of the first revolution. Satellite animations use only two colour
  families: green for a
  working connection and red for a failure. While connected, a green dot is
  always parked on one of the planet's landmasses (the last impact point after
  a rotation, or a fixed land spot after a fresh start) and blinks every
  1.5 s. While ipRotate is working, a green satellite orbits the planet; a
  successful rotation crashes onto one of the planet's landmasses, lands a
  compact green patch over a quarter of the planet at the hit point and moves
  the parked green dot to that exact spot. A failed rotation ejects a red fire
  trail and leaves the previous mark untouched, and the disconnected red ring
  returns complete. Pressing Turn off sends the parked green dot back to the
  orbit while it shifts smoothly from green to red, then makes one revolution
  around the planet drawing the red ring behind it until the ring is complete.
  The bar icon shows no hover tooltip.
- **Minimal accordion panel (360 px, scrollable).** The top bar pairs the
  **Network** toggle directly with the centred Rotate IP and Turn off
  buttons, with no logo, title or label. Thin separators divide the
  collapsible sections: **Network** (current egress address, IPv4
  block, last rotation and expandable history; the address has a copy button
  next to it), then a search field (its placeholder says it is for finding
  apps to exclude)
  with the currently excluded apps listed right below it as compact
  single-line rows; typing searches all apps. No nested cards, apps section
  title, permanent full app list or per-app descriptions clutter the panel.
- **Rotation details and history.** The panel shows the last rotation time
  and an expandable short history of recent rotations with success/failure,
  time and old → new egress (or the failure detail). History comes from the
  same log used by the engine.
- **Rotate IP.** Rotates the WARP egress IP immediately and turns WARP on
  first if it was off. The button spins while the helper works.
- **Turn off.** Shown only while WARP is on; turns WARP off and removes the
  IPv4 block. Both top-bar actions are labeled buttons with icons.
- **Applications and browsers outside WARP.** Any app from the menu can be
  excluded or included in hot, including Google Chrome and other
  Chromium-based browsers: Chromium, Brave, Microsoft Edge, Vivaldi and Opera,
  in stable, Beta/Dev/Canary/Nightly/Snapshot editions, plus Flatpak packages.
  Changes apply immediately, also to already-open apps, without reconnecting
  or rotating WARP.
- **Omarchy plugins outside WARP.** Installed Omarchy plugins that run their
  own user services or processes can be excluded like an app — for example
  **Omdrop** (`netmojo.omdrop`). The engine adds a user systemd drop-in to move
  the plugin's service into `chromebypass.slice` and migrates running plugin
  processes there in hot. The plugin installation and `/usr/share/omdrop` are
  never modified.
- **Nothing excluded on a fresh install.** Chrome, browsers, apps and plugins
  stay on WARP until you exclude them from the panel. Updating keeps existing
  exclusions.
- **Smart search and icons.** The search field receives focus when the
  panel opens, shows app icons and localized `.desktop` names/comments
  (following `~/.config/omarchy/language` or the session locale), folds
  accents and matches every word. Matches are ranked by relevance: exact and
  prefix matches on the app name or id first, then word prefixes, substrings
  and comments.
- **Keyboard.** `↑`/`↓` move the selection, `PageUp`/`PageDown` page through
  the list, `Home`/`End` jump to the ends, `Enter` toggles the selected app or
  plugin, and `Esc` clears the query (a second `Esc` closes the panel).
- **Excluded-first ordering.** Excluded apps and plugins appear first and the
  rest alphabetically; while searching, relevance ranks entries inside both
  groups. Toggling an entry keeps the selection on the same app or plugin
  across reordering.
- **Automatic refresh.** Full status with egress probes and the app list
  refresh when the panel opens and after every action; local fast status
  refreshes periodically in the background.
- **No notifications.** Rotation runs silently and the panel shows no action
  or error banners; outcomes are recorded in history.
- **Omarchy integration.** Native components (`BarWidget`, `WidgetButton`,
  `KeyboardPanel`, `Button`, `ToggleSwitch`, `TextField`, `BorderSurface`,
  `Flickable`, `WheelScroll`), active theme tokens, motion, English/Spanish
  translations, and an app-launcher shortcut installed by `install.sh`.
- **WARP rotation core.** Blocks IPv4 inside the tunnel so egress uses IPv6,
  reconnects in levels, verifies that the egress IP really changed, keeps a
  watchdog that lifts the block if IPv6 is lost, and protects the last-resort
  re-registration against Cloudflare rate limits.
- **Hot exclusion.** Uses `cgroup v2` plus `nftables`; excluded apps,
  browsers and plugins leave through the normal connection while the rest of
  the system stays on WARP. Including Chrome or the last excluded app again
  restores the original `.desktop` files, removes the prewarm drop-in and
  removes the user wrappers when no exclusion remains.
- **Git-managed plugin with clean removal.** Repo root is the plugin;
  `install.sh` installs, updates and uninstalls it as a git-managed Omarchy
  plugin. Uninstalling removes the system files, nftables rules, services,
  sudoers rule, wrappers, overrides and plugin drop-ins; `--purge` also deletes
  saved state and history.

## Requirements

- Omarchy with `omarchy-shell`, `jq`, `git` and `python3` (all part of a
  normal Omarchy install).
- `bash`, `systemd`, `nftables`, `curl`, `sudo` and Cloudflare WARP
  (`warp-cli` / `warp-svc`).
- Optional: `gum` for prompts, and Google Chrome or another supported
  Chromium browser for browser exclusion.

Run the widget as your normal user; never as root. The engine asks for `sudo`
only for the system operations that need it.

## Install

One command installs the plugin as a git checkout, enables the bar widget,
adds the app-launcher entry and runs the one-time system preparation. It asks
for your `sudo` password once (and installs missing `nftables` / Cloudflare
WARP packages if needed):

```bash
curl -fsSL https://raw.githubusercontent.com/ikermiranda98/omarchy-iprotate/main/install.sh | bash
```

Or do the two steps yourself:

```bash
omarchy plugin add https://github.com/ikermiranda98/omarchy-iprotate --enable --yes
~/.config/omarchy/plugins/omarchy-iprotate/install.sh
```

The preparation writes the systemd/nftables files and the limited sudoers rule
so the panel can rotate IP and toggle exclusions without asking for a password.
It runs automatically whenever the installer has a terminal (the `curl | bash`
pipeline reads the password prompt from `/dev/tty`). In a non-interactive
script with no terminal, run it once manually:

```bash
~/.config/omarchy/plugins/omarchy-iprotate/helper/omarchy-iprotate.sh --setup
```

After that, **Rotate IP** and app/plugin exclusion work directly from the panel.

There is no separate daemon or autostart entry: the widget is part of the
shell, so it starts with the desktop session. The **ipRotate** entry in the app
launcher is just a shortcut to the popup. Click the planet icon, the launcher
entry, or run `omarchy-shell omarchy-iprotate toggle`.

### Update and remove

```bash
~/.config/omarchy/plugins/omarchy-iprotate/install.sh              # update
~/.config/omarchy/plugins/omarchy-iprotate/install.sh --uninstall  # remove, keep preferences
~/.config/omarchy/plugins/omarchy-iprotate/install.sh --purge      # remove everything
```

Both removal modes ask first; add `--yes` for a script. Before removing the
plugin they run its cleanup: disconnect/stop WARP, remove the IPv4 block,
nftables tables and services, restore the original Chrome/app `.desktop`
files, remove the prewarm and plugin drop-ins, user wrappers, `/etc` and
`/usr/local` files and `/etc/sudoers.d/omarchy-iprotate`.

`--uninstall` keeps your preferences and history in
`~/.local/state/omarchy-iprotate/` (so a reinstall keeps exclusions). `--purge`
also deletes that directory. Cleanup needs `sudo`; with `--yes` in a
non-interactive script, make sure `sudo` is already cached or passwordless, or
the system files cannot be removed.

The equivalent manual steps for the plugin-specific part are:

```bash
~/.config/omarchy/plugins/omarchy-iprotate/helper/omarchy-iprotate.sh --cleanup
omarchy plugin remove omarchy-iprotate --yes
rm -f ~/.local/share/applications/omarchy-iprotate.desktop \
      ~/.local/share/icons/hicolor/scalable/apps/omarchy-iprotate.svg
```

If updating fails while WARP is connected, the IPv4 block is probably stopping
access to GitHub. Turn WARP off from the panel (or run the engine with `--off`)
and update again.

### From a script or a hotkey

```bash
omarchy-shell omarchy-iprotate toggle
omarchy-shell omarchy-iprotate open
omarchy-shell omarchy-iprotate close
omarchy-shell omarchy-iprotate refresh
omarchy-shell omarchy-iprotate rotate
```

## Engine CLI

The widget normally calls the bundled engine for you, but it can also be used
directly for diagnostics or recovery:

```bash
~/.config/omarchy/plugins/omarchy-iprotate/helper/omarchy-iprotate.sh --status --json --fast
~/.config/omarchy/plugins/omarchy-iprotate/helper/omarchy-iprotate.sh --list-apps --json
~/.config/omarchy/plugins/omarchy-iprotate/helper/omarchy-iprotate.sh --setup
~/.config/omarchy/plugins/omarchy-iprotate/helper/omarchy-iprotate.sh --cleanup
~/.config/omarchy/plugins/omarchy-iprotate/helper/omarchy-iprotate.sh --exclude-app <app.desktop>
~/.config/omarchy/plugins/omarchy-iprotate/helper/omarchy-iprotate.sh --include-app <app.desktop>
~/.config/omarchy/plugins/omarchy-iprotate/helper/omarchy-iprotate.sh --toggle-app <app.desktop>
~/.config/omarchy/plugins/omarchy-iprotate/helper/omarchy-iprotate.sh --exclude-plugin <plugin-id>
~/.config/omarchy/plugins/omarchy-iprotate/helper/omarchy-iprotate.sh --include-plugin <plugin-id>
~/.config/omarchy/plugins/omarchy-iprotate/helper/omarchy-iprotate.sh --toggle-plugin <plugin-id>
~/.config/omarchy/plugins/omarchy-iprotate/helper/omarchy-iprotate.sh --exclude-chrome
~/.config/omarchy/plugins/omarchy-iprotate/helper/omarchy-iprotate.sh --include-chrome
```

`--list-apps --json` returns both `.desktop` entries and installed plugins with
`id`, `kind` (`app`/`plugin`), `name`, `icon`, `comment`, `chrome`, `browser`
family and `excluded`. Chrome's historical IDs
(`google-chrome.desktop`, `com.google.Chrome.desktop`) continue using the
`chrome-bypass` preference and launcher as before.

## Environment variables

The internal engine accepts these environment variables:

```bash
DEEP_COOLDOWN=900   # seconds between re-registrations (last-resort guard)
TRIES=8             # reconnects per level
TIMEOUT=25          # seconds waiting for "Connected"
WARP_MTU=1280       # tunnel MTU (1280-1500)
AUTO_SUDOERS=0      # do not install the sudoers rule automatically
POST_ROTATE_CMD=    # command to run after rotating
WARP_HISTORY_MAX=6  # rotations shown in panel history (capped at 20)
OMARCHY_IPROTATE_SCRIPT=/path/omarchy-iprotate.sh  # override the helper's bundled engine
OMARCHY_LANGUAGE_FILE=/path/language  # override the language file for app names
```

## Your data

| Path | Contents |
| --- | --- |
| `~/.config/omarchy/plugins/omarchy-iprotate/` | Git-managed plugin, QML, helper and bundled engine. |
| `~/.local/state/omarchy-iprotate/` | State, rotation history, Chrome preference, excluded apps/plugins and `.desktop` backups. |
| `~/.local/state/omarchy-iprotate/excluded-apps` | Generic excluded `.desktop` IDs. |
| `~/.local/state/omarchy-iprotate/excluded-plugins` | Excluded plugin IDs such as `netmojo.omdrop`. |
| `~/.local/state/omarchy-iprotate/desktop-backup/` | Backups of user `.desktop` overrides replaced while an app is excluded. |
| `~/.local/share/omarchy-iprotate/warp-bypass-launch` | Launcher for generic excluded apps. |
| `~/.local/share/omarchy-iprotate/warp-bypass-browser` | Launcher for excluded Chromium browsers and Flatpak browsers. |
| `~/.local/share/applications/google-chrome.desktop` and `com.google.Chrome.desktop` | Chrome overrides when Chrome exclusion is managed. |
| `~/.local/share/applications/<app>.desktop` | Overrides only for excluded apps and browsers. |
| `~/.local/share/applications/omarchy-iprotate.desktop` | App-launcher shortcut to the widget popup. |
| `~/.config/systemd/user/omarchy-browser-prewarm.service.d/10-chrome-warp-bypass.conf` | User drop-in for Chrome bypass. |
| `~/.config/systemd/user/<plugin-unit>.d/10-iprotate-bypass.conf` | Drop-in that puts an excluded plugin's user service in `chromebypass.slice` (for Omdrop: `airdrop-receiver.service.d/10-iprotate-bypass.conf`). |

`--uninstall` removes the runtime/system integration and overrides while
keeping the state directory; `--purge` removes the state directory too.

System files prepared by `--setup` and removed by `--cleanup`/uninstall:

- `/etc/nftables.d/warpv6.nft`, `/etc/nftables.d/chromebypass.nft`
- `/etc/systemd/system/warpv6.service`, `warpv6-watchdog.service`
- `/etc/systemd/system/chromebypass.service`, `chromebypass-watch.service`
- `/usr/local/lib/omarchy-iprotate/v6-watchdog.sh`, `chromebypass-watch.sh`
- `/usr/local/bin/chrome-warp-bypass`
- `/etc/sudoers.d/omarchy-iprotate`

Nothing inside `/usr/share/omarchy/` or `/usr/share/omdrop/` is modified, and
the engine only adds user drop-ins for plugin units in
`~/.config/systemd/user/`.

## Test the backend alone

```bash
cd ~/.config/omarchy/plugins/omarchy-iprotate/helper
printf '%s\n' '{"cmd":"fast"}' '{"cmd":"apps"}' '{"cmd":"quit"}' \
  | python3 rotate_helper.py
```

The helper speaks one JSON object per line on stdin/stdout. It also accepts
`{"cmd":"set-plugin","plugin":"netmojo.omdrop","excluded":true}` (and
`false`) alongside `set-app`. Add `2>` to see diagnostics. The engine can
also be inspected directly while debugging:

```bash
~/.config/omarchy/plugins/omarchy-iprotate/helper/omarchy-iprotate.sh --status
~/.config/omarchy/plugins/omarchy-iprotate/helper/omarchy-iprotate.sh --status --json --fast
```

## Development

```bash
python3 -m unittest discover -s tests -p 'test_*.py' -v
python3 -m py_compile helper/*.py
omarchy plugin validate .
bash -n install.sh
bash -n helper/omarchy-iprotate.sh
desktop-file-validate packaging/*.desktop
```

GitHub Actions runs the Python tests, JSON checks, shell syntax checks and
desktop-entry validation on every push to `main` and on pull requests.

## How it works

### Widget and plugin

- The repository is the Omarchy plugin: `manifest.json`, `BarWidget.qml`,
  `Backend.qml`, `Controls.qml`, `helper/` and `i18n/` live at the root.
- `helper/rotate_helper.py` is a persistent Python process that talks
  newline-delimited JSON to QML and runs `helper/omarchy-iprotate.sh` with
  `WARP_ROTATE_NO_TTY=1` (no terminal prompts). It validates and normalizes
  app/plugin entries, including `kind`, `icon` and browser family.
- Fast status refreshes every few seconds; full status with egress probes and
  the app/plugin list refresh on open, on `refresh` IPC and after actions.
- The UI uses native Omarchy components, active theme tokens, app icons
  resolved locally with `Quickshell.iconPath`/`Util.fileUrl`, localized names
  and English/Spanish translations.

### WARP rotation

- Blocks IPv4 inside the tunnel interface (`table ip warpv4block`), allowing
  DNS and traffic marked by excluded apps.
- A watchdog verifies the tunnel keeps IPv6; if lost, it removes the block so
  the machine does not lose connectivity.
- Forces WARP reconnects in levels and confirms the IPv6 egress address really
  changed.
- State and history live in `~/.local/state/omarchy-iprotate/`; the panel reads
  the last rotations from `history.log` and the last-rotation timestamp from
  `last-rotate`.

### App and browser exclusion

- Each excluded app launches inside `chromebypass.slice` through a
  `systemd-run` wrapper; generic apps use `warp-bypass-launch` and Chromium
  browsers use `warp-bypass-browser` with a browser-family scope prefix
  (`app-com.google.Chrome`, `app-org.chromium.Chromium`,
  `app-com.brave.Browser`, etc.) so browsers and their network processes stay
  in the slice.
- Browser classification recognizes Chromium, Chrome stable/Beta/Dev/Canary,
  Brave stable/Beta/Nightly, Edge stable/Beta/Dev/Canary, Vivaldi
  stable/Snapshot and Opera stable/Beta/Developer by desktop ID, executable,
  Flatpak ID and `/proc` environment/cgroup.
- Legacy Chrome stable IDs keep using the historical
  `/usr/local/bin/chrome-warp-bypass` launcher and `chrome-bypass` state file.
- An `nftables` table (`inet chrome_bypass`) marks packets from that slice and
  masquerades them so they leave through the normal connection.
- When exclusion is active, `ip warpv4block` accepts marked traffic before
  rejecting IPv4 inside the tunnel.
- `chromebypass-watch.service` keeps the accept rules in `inet cloudflare-warp`
  when WARP recreates its firewall on connect or reload.
- Disabling the last exclusion removes the tables and rules; apps return to
  WARP with the current IP without reconnecting.
- Generic app state lives in `~/.local/state/omarchy-iprotate/excluded-apps`;
  Chrome keeps its own preference in `chrome-bypass` (`on`/`off`).

### Plugin exclusion (Omdrop and other Omarchy plugins)

- Each installed plugin is listed from its `manifest.json` when it has user
  services or own executables/processes; `netmojo.omdrop` resolves to its
  `airdrop-receiver.service` user unit and the Omdrop executables under
  `/usr/bin/omdrop` and `/usr/lib/omdrop-core/`.
- Excluding a plugin writes the user drop-in
  `~/.config/systemd/user/<unit>.d/10-iprotate-bypass.conf` with
  `[Service] Slice=chromebypass.slice` (marked as managed), reloads the user
  manager, restarts active units so the new slice applies, and migrates any
  running plugin processes into `chromebypass.slice` using a transient scope.
- Including the plugin removes only our drop-in, reloads the user manager,
  restarts active units and moves its processes back to the normal app slice.
- Root-side services (`owlyd`, `omdrop-radio`) and the Omdrop package or its
  hardening are never touched.

## Troubleshooting

- **Bar icon shows a red ring around the planet:** WARP is disconnected or its
  service is stopped. Open the panel and press Rotate IP to connect and rotate,
  or check `warp-cli --accept-tos status`.
- **No ipRotate entry in the app launcher:** run
  `~/.config/omarchy/plugins/omarchy-iprotate/install.sh`. The entry is only a
  shortcut; the widget itself loads with the shell at login.
- **Widget missing after installing:** run `omarchy plugin enable omarchy-iprotate`
  and `omarchy-shell shell rescanPlugins`, or restart the shell with
  `omarchy restart shell`.
- **Apps still go through WARP:** verify the app id with the panel search and
  check the state file and `systemctl is-active chromebypass.service`.
- **Omdrop or another plugin still goes through WARP:** confirm the plugin is
  marked excluded, check
  `~/.config/systemd/user/airdrop-receiver.service.d/10-iprotate-bypass.conf`
  (or the plugin's own unit drop-in), and inspect
  `systemctl --user show airdrop-receiver.service -p Slice -p DropInPaths`.
- **Rotation asks for a password / first rotation from the panel does
  nothing:** run the engine once in a terminal with `--setup` (installs missing
  dependencies, prepares the system files and the limited sudoers rule;
  `--install-sudoers` alone only handles the rule). The panel's helper runs
  non-interactively and cannot write to `/etc` or install the rule from the
  popup. The installer normally runs `--setup` automatically when a terminal is
  available.
- **Update fails connecting to GitHub:** if WARP is on, its IPv4 block can
  prevent reaching GitHub. Turn WARP off from the panel and retry;
  `install.sh` keeps the installed copy when the fetch fails.
- **QML errors:** check
  `journalctl --user -u omarchy-shell` or the shell log for `omarchy-iprotate`.
- **State looks stuck:** status and history are under
  `~/.local/state/omarchy-iprotate/`; removing the state directory resets
  preferences without touching system files.

## License

GPL-3.0. See `LICENSE` and `NOTICE`.
