# ipRotate for Omarchy

An Omarchy bar widget and native Rust backend for Cloudflare WARP. It shows
WARP state and egress addresses, forces traffic over IPv6 through an IPv4
egress block, rotates the WARP egress IP on demand, switches WARP power, and
excludes apps, browsers and Omarchy plugins from WARP in hot without
restarting the whole desktop.

## What it does

- **Rotate the WARP egress IP** with escalating recovery: reconnect attempts,
  tunnel key rotation, and a guarded re-registration fallback.
- **Force IPv6 egress** by blocking IPv4 on the WARP tunnel with nftables while
  keeping DNS available, with a watchdog that lifts the block if IPv6 fails.
- **Power WARP on/off** and show its current egress IP.
- **Exclude apps and plugins in hot**: launchers and systemd user services are
  moved into `chromebypass.slice`, which routes around WARP while WARP itself
  stays connected.
- **Exclude Chrome separately** through a wrapper, desktop override, transient
  scopes, nftables marking and a watcher that keeps the bypass rules alive
  across boots and slice changes.
- **Show status, IPv4-block state, last rotation and rotation history** in the
  panel and from `--status`.

## Requirements

- Omarchy on Arch Linux with `omarchy` and `omarchy-shell`
- An interactive terminal and `sudo` for one-time setup
- `bash`, `git`, `jq`, `curl` (or `wget`)
- A Rust toolchain (`cargo` / `rustc`) to build the backend
- `nftables` and Cloudflare WARP (`cloudflare-warp-bin`), installed
  automatically by setup if missing

The installer expects `cargo` on `PATH` or at `~/.cargo/bin/cargo`. If Rust was
installed with rustup, it finds `~/.cargo/bin/cargo` automatically. Keep WARP
off while building if Cargo needs to download crates.

Check the basics:

```bash
for c in curl bash jq git cargo omarchy; do
  command -v "$c" >/dev/null || echo "missing: $c"
done
```

Install missing build tools on Arch:

```bash
sudo pacman -S --needed base-devel curl jq git rust
```

## Install

Run from an interactive terminal:

```bash
curl -fsSL https://raw.githubusercontent.com/ikermiranda98/omarchy-iprotate/main/install.sh | bash
```

Without `curl`:

```bash
bash <(wget -qO- https://raw.githubusercontent.com/ikermiranda98/omarchy-iprotate/main/install.sh)
```

The installer:

1. Adds the git-managed plugin `omarchy-iprotate` from GitHub with
   `omarchy plugin add --enable --yes` (or updates an existing checkout).
2. Builds the Rust backend with `cargo build --release --locked` and installs
   the binary at
   `~/.config/omarchy/plugins/omarchy-iprotate/helper/omarchy-iprotate`.
3. Enables the bar widget on the right and installs the `ipRotate` app-launcher
   entry and icon.
4. On a fresh install, initializes preferences so every app, including Chrome,
   starts inside WARP (`chrome-bypass=off`, empty app exclusion list).
5. Runs the one-time system setup in a terminal, asking for `sudo` once. Setup
   installs missing `nftables`/Cloudflare WARP packages as needed, writes the
   nftables rules, systemd units and root binaries (including the Chrome bypass
   wrapper and units), and installs the limited passwordless sudoers rule. The
   first rotation or Turn on enables and starts the IPv4-block units, starts
   `warp-svc` and registers WARP if needed.

If no terminal is available, the installer prints the one command to run later:

```bash
~/.config/omarchy/plugins/omarchy-iprotate/helper/omarchy-iprotate --setup
```

To skip automatic setup during install, set `IPROTATE_NO_SETUP=1`.

## Update, uninstall and purge

Run the installer from the plugin directory for maintenance:

```bash
installer=~/.config/omarchy/plugins/omarchy-iprotate/install.sh

"$installer"              # update plugin checkout, rebuild and refresh launchers
"$installer" --uninstall  # remove plugin and system integration, keep prefs/history
"$installer" --purge      # remove everything, including state and history
"$installer" --yes        # skip the uninstall confirmation prompt
```

When updating an existing git checkout, the installer runs
`omarchy plugin update`. If that fails (for example because the network is
unavailable or the checkout has local changes), it keeps the installed copy and
finishes rebuilding/refreshing the local files. If WARP is on and its IPv4 block
is preventing GitHub access, turn WARP off in ipRotate and retry.

### What `--uninstall` removes

- Stops and disables `warpv6.service`, `warpv6-watchdog.service`,
  `chromebypass.service` and `chromebypass-watch.service`; disconnects WARP and
  stops `warp-svc`.
- Deletes the plugin's nftables tables (`ip warpv4block` and
  `inet chrome_bypass`) and root files under `/etc/nftables.d`,
  `/etc/systemd/system`, `/usr/local/lib/omarchy-iprotate` and
  `/usr/local/bin/chrome-warp-bypass`, plus `/run/warpv6-down`.
- Removes the sudoers rule `/etc/sudoers.d/omarchy-iprotate`. Because removing
  it is intentionally not in the passwordless command list, this needs an
  interactive terminal and may ask for your `sudo` password.
- Restores original `.desktop` files for excluded apps and Chrome, removes
  user systemd drop-ins and the browser prewarm drop-in, removes the
  `~/.local/share/omarchy-iprotate` wrappers, and removes the ipRotate launcher
  entry and icon.
- Migrates Chrome and other running bypassed processes out of
  `chromebypass.slice` into a restored transient scope under
  `app-graphical.slice` instead of killing them, then stops and removes the
  slice.
- Kills any leftover root plugin watchers and the widget's helper daemon, removes
  the plugin directory, and scrubs `omarchy-iprotate` entries from
  `~/.config/omarchy/shell.json` (`.bar.id`, `.bar.layout.*`, `.plugins`,
  `.disabled`, `.disabledPlugins`).
- Leaves Cloudflare WARP and `nftables` installed, leaves the WARP
  registration intact, and does not touch the global clipboard history.

A plain `--uninstall` keeps saved preferences and rotation history in
`~/.local/state/omarchy-iprotate` (`chrome-bypass`, `excluded-apps`,
`excluded-plugins`, `history.log*`) and removes transient files. `--purge`
performs the same cleanup and then deletes the entire
`~/.local/state/omarchy-iprotate` directory.

Cleanup is idempotent: running it again on an already clean system reports
success, and it only exits non-zero for real removal, restoration or sudo
errors. Run uninstall/purge from an interactive terminal so privileged cleanup
can authenticate.

## Using ipRotate

### Bar widget and panel

Click the planet in the Omarchy bar to open the ipRotate panel. The planet is
red while WARP is disconnected and green once connected. While a rotation or
turn-on is running, a satellite orbits the planet; on success it lands and
triggers a green shockwave. Animations respect Omarchy's reduced-motion setting.

The panel has:

- **New IP** — rotates the WARP egress IP while WARP stays on. Hidden when WARP
  is off.
- **Power** — turns WARP on (starts `warp-svc`, registers if needed, connects,
  and applies the IPv4 block when IPv6 works) or off (disconnects, removes the
  IPv4 block and stops `warp-svc`).
- **Network** — expandable summary with the current egress IPv6/IPv4 address,
  a copy-address button, IPv4 block state, last rotation timestamp, and a
  rotation history list with success/failure, timestamps and old → new IPs.
- **App exclusions** — when the search field is empty, shows excluded apps and
  plugins; start typing to search all installed desktop apps and eligible
  Omarchy plugins, ranked by relevance. Toggle a row to exclude or include it
  in hot. Chrome appears as a special row backed by the Chrome bypass.

The widget also handles shell IPC commands used by the launcher entry:

```bash
omarchy-shell omarchy-iprotate open
omarchy-shell omarchy-iprotate close
omarchy-shell omarchy-iprotate toggle
omarchy-shell omarchy-iprotate refresh
omarchy-shell omarchy-iprotate rotate
```

Panel labels are translated automatically (English and Spanish are provided).

### App and plugin exclusions

Excluding an app overrides its user `.desktop` file with a wrapper that launches
it under `chromebypass.slice`.

- **Apps** are matched by desktop ID (for example `spotify.desktop`). The
  installer-backed launcher path and process matching support native apps,
  Flatpak apps, and Chromium-family browsers (with browser-specific scope
  prefixes).
- **Plugins** are discovered from installed Omarchy plugin manifests. The
  backend finds their units or executable paths and writes a systemd user
  drop-in (`~/.config/systemd/user/<unit>.d/10-iprotate-bypass.conf`) that sets
  `Slice=chromebypass.slice`, then reloads and restarts affected units.
- **Existing processes** are migrated into or out of the bypass slice in hot
  using cgroup moves or transient scopes, so already-open apps can be excluded
  without closing them. Chromium-family browsers restart their network-service
  process after migration so open windows pick up the new route.

Exclusion changes take effect immediately and do not start a WARP rotation.
Plugins without discoverable services/processes cannot be excluded; the UI/CLI
reports that.

### Chrome bypass

Chrome has its own toggle in the app list (visible as Chrome and backed by
`--exclude-chrome` / `--include-chrome`). Excluding Chrome:

- Installs `/usr/local/bin/chrome-warp-bypass` and wraps
  `google-chrome.desktop` / `com.google.Chrome.desktop` in
  `~/.local/share/applications`, with the browser prewarm drop-in also using
  the wrapper.
- Applies the `inet chrome_bypass` nftables table and `chromebypass.service` /
  `chromebypass-watch.service`. The watcher keeps the bypass rules and nft table
  alive across boots and slice/table changes.
- Moves running Chrome processes into `chromebypass.slice`; Chrome continues
  running and exits WARP directly, without reconnecting or rotating WARP.

Including Chrome restores the original launcher files, moves Chrome processes
back out of the slice, and removes the bypass once no app, plugin or Chrome
remains excluded. The `chromebypass.slice` cgroup and nftables table are torn
down when they are no longer needed.

## Command line

The helper binary can be called directly:

```bash
ROTATE=~/.config/omarchy/plugins/omarchy-iprotate/helper/omarchy-iprotate
```

Common modes:

| Command | Effect |
| --- | --- |
| `"$ROTATE"` | Prepare WARP, check connectivity and rotate the egress IP |
| `"$ROTATE" --status` | Human-readable diagnostics; does not change anything |
| `"$ROTATE" --status --json [--fast]` | JSON status for scripts (fast skips egress trace probes) |
| `"$ROTATE" --list-apps --json` | List desktop apps and eligible plugins with `excluded` flags |
| `"$ROTATE" --on` | Turn WARP on and apply the IPv4 block without rotating |
| `"$ROTATE" --off` | Turn WARP off and remove the IPv4 block |
| `"$ROTATE" --setup` | Install/repair system files, units, packages and sudoers rule |
| `"$ROTATE" --cleanup` | Remove system integration, overrides and launchers (keep state) |
| `"$ROTATE" --v4` | Do not apply the IPv4 block for this run (use if IPv6 is unavailable) |
| `"$ROTATE" --exclude-app <id.desktop>` | Exclude an app |
| `"$ROTATE" --include-app <id.desktop>` | Include an app |
| `"$ROTATE" --toggle-app <id.desktop>` | Toggle an app |
| `"$ROTATE" --exclude-plugin <id>` | Exclude a plugin |
| `"$ROTATE" --include-plugin <id>` | Include a plugin |
| `"$ROTATE" --toggle-plugin <id>` | Toggle a plugin |
| `"$ROTATE" --exclude-chrome` / `--chrome-out` | Exclude Chrome from WARP |
| `"$ROTATE" --include-chrome` / `--chrome-in` | Include Chrome in WARP |
| `"$ROTATE" --install-sudoers` | Install the limited passwordless sudoers rule |
| `"$ROTATE" --remove-sudoers` | Remove it and remember not to auto-install it again |
| `"$ROTATE" --quiet`, `-q` | Suppress normal status messages |
| `"$ROTATE" --help` | Show full usage and all options |

`--exclude-chrome` and `--include-chrome` turn Chrome's exclusion on and off;
`--exclude-app`/`--include-app` with a Chrome desktop ID is routed to the same
Chrome bypass path.

`--status --json` emits a single JSON object with `service_active`,
`warp_state`, `warp_connected`, `v4_block`, `v4_block_active` (boolean or
`null` when unknown), `watchdog_active`, `v6_down`, `egress_v4`, `egress_v6`,
`chrome_excluded`, `apps_excluded`, `plugins_excluded`, `excluded_count`,
`any_excluded`, `bypass_table`, `bypass_table_active`, `bypass_enabled`,
`bypass_active`, `bypass_watch_active`, `chrome_wrapper_installed`,
`chrome_pids_outside`, `mtu`, `last_rotate`, `last_ok`, `last_fail`, `history`,
and `fast`.

Internal modes used by systemd units, desktop wrappers and the widget daemon:

```text
--daemon
--v6-watchdog
--chrome-watch sync|cleanup|watch
--chrome-launch -- <chrome args...>
--app-launch -- <args...>
--browser-launch <prefix> -- <args...>
```

Use `"$ROTATE" --help` for the canonical option list.

## Environment variables

Rarely needed tuning variables (non-interactive/internal modes ignore most of
these):

| Variable | Default | Meaning |
| --- | --- | --- |
| `TRIES` | `8` | Reconnect attempts per rotation |
| `KEY_TRIES` | `3` | Reconnect attempts after rotating tunnel keys |
| `WAIT` | `2` | Seconds to poll trace for a new healthy egress per attempt (`0` disables waiting) |
| `TIMEOUT` | `25` | Seconds to wait for WARP to become connected |
| `CLI_TIMEOUT` | `20` | Timeout for `warp-cli` calls |
| `RETRY_BACKOFF` | `2` | Seconds between reconnect attempts |
| `DEEP_COOLDOWN` | `900` | Minimum seconds between re-registration attempts |
| `REUSE_TTL` | `86400` | Seconds an IPv6 `/64`-style prefix is remembered as recently used |
| `RATE_LIMIT_COOLDOWN` | `3600` | Seconds to wait after a Cloudflare rate-limit response |
| `V6_CHECKS` | `3` | IPv6 health checks used by the watchdog/rotation preflight |
| `WARP_MTU` | `1280` | Tunnel MTU, between `1280` and `1500` |
| `TRACE` | `https://www.cloudflare.com/cdn-cgi/trace` | Trace URL used to detect egress |
| `TRACE_FALLBACK` | `1` | Try fallback trace endpoint if primary fails |
| `TRACE_TIMEOUT` | `6` | Trace request timeout in seconds |
| `FORCE_V6` | `1` | Apply IPv4 block when IPv6 works (`--v4` disables for one run) |
| `AUTO_SUDOERS` | `1` | Auto-install sudoers rule when an interactive terminal is available |
| `QUIET` | `0` | Same as `--quiet` |
| `POST_ROTATE_CMD` | empty | Shell command run after a successful rotation |
| `WARP_IF` | auto-detected | Override the WARP interface name |
| `WARP_HISTORY_MAX` | `6` | Rotation entries returned in status history (1–20) |
| `IPROTATE_REPO` | GitHub repo URL | Override source repo used by `install.sh` |
| `IPROTATE_NO_SETUP` | `0` | Skip automatic `--setup` during install |

There are also path-override variables intended for testing/sandboxing
(`WARP_LIB_DIR`, `WARP_UNIT_DIR`, `WARP_NFT_FILE`, `WARP_CHROME_NFT_FILE`,
`WARP_WATCHDOG_BIN`, `WARP_CHROME_WATCH_BIN`, `WARP_CHROME_WRAPPER`,
`WARP_DOWN_FLAG`, `WARP_SUDOERS_FILE`, `WARP_CHROME_REAL`,
`WARP_CHROME_SLICE_PATH`, `WARP_REG_FILE`, `WARP_APP_WRAPPER`,
`WARP_BROWSER_WRAPPER`), plus `OMARCHY_IPROTATE_SCRIPT`,
`WARP_ROTATE_ALLOW_NON_ARCH`, `WARP_ROTATE_NO_TTY` and
`WARP_ROTATE_IN_TERM`.

## How it works

### Backend layout

- `rust/src/` — native Rust backend, one release binary
  (`omarchy-iprotate`) with only `libc` and `serde_json` as dependencies.
  - `main.rs` — CLI dispatch, locking, launch wrappers and terminal re-exec.
  - `daemon.rs` — long-lived NDJSON backend for the QML widget.
  - `warp.rs` — WARP package/service/registration handling, reconnect,
    MTU, trace probing and rotation escalation.
  - `policy.rs` — IPv4 block nftables table/units, watchdog and Chrome
    bypass nftables table/units/watcher.
  - `bypass.rs` — Chrome/app wrappers, desktop overrides, slice migration and
    Chrome policy application.
  - `plugins.rs` — plugin discovery, drop-ins, process matching and migration.
  - `cleanup.rs` — full uninstall coverage for system/user files, units,
    nftables, overrides, sudoers, Chrome slice migration and transient state.
  - `sudoers.rs` — slim NOPASSWD command alias and rule detection/removal.
  - `sysfiles.rs`, `desktop.rs`, `apps.rs`, `history.rs`, `status.rs`,
    `config.rs`, `util.rs` — supporting modules.
- `BarWidget.qml`, `Controls.qml`, `TopSegment.qml`, `Backend.qml`, `i18n/` —
  QML shell widget and panel talking to the helper over stdin/stdout NDJSON.
- `install.sh` — thin install/update/uninstall bootstrap that adds the plugin,
  builds `--release --locked`, installs launchers, runs setup, and provides the
  user-level uninstall/purge fallback.
- `manifest.json` — Omarchy plugin metadata (`bar-widget`).

### Rotation pipeline and safety

1. Detects the WARP interface, ensures `warp-svc` is running and WARP is
   registered/connected, and sets the tunnel MTU (default `1280`).
2. Applies the IPv4 block only if IPv6 egress is healthy. If IPv6 is
   unavailable, it removes the block and falls back to IPv4 rather than cutting
   connectivity. The watchdog removes the block and records
   `/run/warpv6-down` if IPv6 fails later.
3. Probes the current egress address from the Cloudflare trace endpoint.
4. Reconnect attempts use fast polling instead of fixed sleeps. A new address is
   accepted only when the tunnel reports `warp=on`/`plus`, the address is valid
   for the egress family, differs from the previous address, and (for IPv6) is
   not a prefix already seen within `REUSE_TTL`. A recently reused prefix is
   accepted only as a last resort after all retries fail.
5. If reconnect alone fails, it tries `warp-cli tunnel rotate-keys` and retries.
   If that fails, it attempts re-registration with a deep cooldown and rate-limit
   backoff. Managed/organization/team/enterprise/zero-trust accounts are never
   re-registered.
6. A lock file (`$XDG_RUNTIME_DIR/omarchy-iprotate.lock`) prevents concurrent
   rotations, and an `in-progress` marker lets the widget and subsequent runs
   recover cleanly after interruption. On exit after an interrupted reconnect,
   WARP is reconnected.

Only one rotation runs at a time; other actions (power, app/plugin toggles) use
the same locked helper path.

### System integration and files

Root files:

| Path | Purpose |
| --- | --- |
| `/etc/nftables.d/warpv6.nft` | IPv4 block table `ip warpv4block` |
| `/etc/nftables.d/chromebypass.nft` | Chrome bypass table `inet chrome_bypass` |
| `/etc/systemd/system/warpv6.service` | Loads the IPv4 block |
| `/etc/systemd/system/warpv6-watchdog.service` | Runs the IPv6 watchdog |
| `/etc/systemd/system/chromebypass.service` | Loads Chrome bypass rules and marks `0x100cf` |
| `/etc/systemd/system/chromebypass-watch.service` | Keeps Chrome bypass rules/tables synced |
| `/usr/local/lib/omarchy-iprotate/iprotate` | Root copy of the Rust binary for system units |
| `/usr/local/bin/chrome-warp-bypass` | Chrome launcher wrapper |
| `/run/warpv6-down` | Marker set when IPv6 was unhealthy and the block was removed |
| `/etc/sudoers.d/omarchy-iprotate` | Limited NOPASSWD command alias for rotation |

The sudoers rule allows only the specific `systemctl`, `nft`, `ip`, `ss`, `cp`
and `rm` commands needed by rotation. Removing the rule is intentionally not
passwordless; use an interactive terminal (`--remove-sudoers` is the CLI
opt-out and records `sudoers-off` so the rule is not auto-installed again).

User state (`${XDG_STATE_HOME:-~/.local/state}/omarchy-iprotate`):

- Preferences/history: `chrome-bypass`, `excluded-apps`, `excluded-plugins`,
  `history.log`, `history.log.1`.
- Transient: `in-progress`, `used-prefixes`, `last-rotate`, `last-result`,
  `sudoers.sum`, `sudoers-off`, `last-deep`, `rate-limited-until`,
  `reg.json.bak`, `desktop-backup/`.

User files:

- `~/.local/share/applications/*.desktop` overrides for excluded apps/Chrome.
- `~/.local/share/omarchy-iprotate/warp-bypass-launch` and
  `warp-bypass-browser` wrappers.
- `~/.local/share/applications/omarchy-iprotate.desktop` and
  `~/.local/share/icons/hicolor/scalable/apps/omarchy-iprotate.svg` launcher/icon.
- `~/.config/systemd/user/<unit>.d/10-iprotate-bypass.conf` plugin drop-ins.
- `~/.config/systemd/user/omarchy-browser-prewarm.service.d/10-chrome-warp-bypass.conf`
  Chrome prewarm drop-in.

### Widget daemon protocol

`Backend.qml` starts `helper/omarchy-iprotate --daemon` and exchanges
newline-delimited JSON objects. Requests:

```json
{"cmd":"open"} {"cmd":"close"} {"cmd":"refresh"} {"cmd":"fast"} {"cmd":"apps"}
{"cmd":"rotate"} {"cmd":"power","on":true}
{"cmd":"set-app","app":"spotify.desktop","excluded":true}
{"cmd":"set-plugin","plugin":"omarchy.bar","excluded":true}
{"cmd":"quit"}
```

Events emitted on stdout: `hello` (`version`, `script`), `status` (`fast`,
`data`), `apps` (`items`), `busy` (`active`, `action`), `rotation` (`ok`, `at`),
`rotating` (`active`), and `error` (`message`, empty string clears the error).
A `--help` dump and JSON status/list output are also available for scripts.

## Troubleshooting

- **Network failures during install/update or rotation**: WARP's IPv4 block or
  WARP routing can prevent reaching GitHub. Turn WARP off from the panel and
  retry; Cargo may also need network if crates are not cached.
- **IPv4 block shows unknown**: reading nftables may require sudo outside the
  configured rule; run `--status` in a terminal or `--setup`, or rely on the
  panel's inferred state when IPv4 trace returns no address.
- **Sudo/password prompt during setup or uninstall**: setup asks once to install
  files and the sudoers rule. Uninstall/purge may prompt again because removing
  the sudoers file is intentionally not passwordless. Run from a terminal; pipe
  installs still read `/dev/tty` when available.
- **Rotation fails or reuses a range**: WARP can hand out the same IP/range
  repeatedly. ipRotate retries with backoff, rotates keys, then attempts one
  guarded re-registration. Managed or organizational WARP accounts intentionally
  skip re-registration. IPv6 availability is required for the IPv6 egress path;
  use `--v4` or `FORCE_V6=0` if IPv6 is unavailable.
- **Chrome stays on WARP after exclusion**: Chrome windows opened before the
  bypass are migrated and their network service is restarted. If a Chrome
  process is still outside the slice, close and reopen Chrome through the
  wrapped launcher. On uninstall, Chrome is migrated back to
  `app-graphical.slice` rather than being killed.
- **Plugin cannot be excluded**: only plugins with discovered systemd user
  units or executable paths can be excluded; the UI and CLI report when there
  is nothing to move.
- **Update could not fetch GitHub**: `install.sh` keeps the installed checkout
  and continues rebuilding/refreshing local files, printing a warning. Retry
  with WARP off or check network access to GitHub.
- **`omarchy plugin remove` fails**: uninstall falls back to disabling the
  plugin, removing the plugin directory, rescans via `omarchy-shell` if
  available, scrubs `shell.json`, and removes launchers/daemon. Restart the
  shell if it keeps a stale in-memory plugin list.

## Development

Build the backend from a checkout:

```bash
export PATH="$HOME/.cargo/bin:$PATH"
cd rust
cargo build --release --locked
```

Validate installer syntax and inspect CLI status:

```bash
bash -n install.sh
./helper/omarchy-iprotate --help
./helper/omarchy-iprotate --status --json --fast
```

The backend is deliberately a single release binary with a small dependency
set (`libc`, `serde_json`). The QML files stay in the plugin root and are loaded
by `omarchy-shell`; `install.sh` copies the built binary into `helper/`.

## License

GPL-3.0.
