# ipRotate for Omarchy

An Omarchy bar widget and native Rust backend for Cloudflare WARP. It shows
WARP status and egress addresses, forces IPv6 egress, rotates the WARP IP,
switches WARP power, and excludes apps, browsers and Omarchy plugins from WARP
without restarting the desktop.

## Releases

- **v2.0.0 (current) — Rust rewrite.** Native Rust backend with automatic
  dependency installation, IPv6 egress enforcement, hot app/plugin/Chrome
  exclusions and complete uninstall/purge.
- **v1.1.0** — Initial Rust backend with IPv6 enforcement, hot exclusions and
  Chrome bypass recovery.
- **v1.0.1** — QML widget and Python helper with per-app and per-plugin
  exclusions.
- **v1.0.0** — Original shell-script release.

## Features

- Rotates the WARP egress IP with reconnect retries, tunnel key rotation and a
  guarded re-registration fallback.
- Forces IPv6 egress by blocking IPv4 on the WARP tunnel, with a watchdog that
  lifts the block if IPv6 fails. DNS remains available.
- Turns WARP on and off and shows the current egress address, IPv4-block state,
  last rotation and rotation history.
- Excludes apps and Omarchy plugins in hot through `chromebypass.slice`, moving
  existing processes without closing them.
- Excludes Chrome with its own wrapper, desktop override, nftables rules and
  watcher that keeps the bypass alive across boots and slice changes.

## Requirements

- Omarchy on Arch Linux with `omarchy` and `omarchy-shell`
- An interactive terminal and `sudo` for one-time setup and uninstall
- Internet connection

The install command checks and installs every missing package needed by the app:
`jq`, `git`, `curl`, `rust`, `base-devel`, `nftables`, `iproute2`, `gum` and
Cloudflare WARP (`cloudflare-warp-bin`). Existing tools such as a Rust toolchain
installed through `rustup` are detected and reused.

## Install

Run from an interactive terminal. Copy and paste this single command; the
installer checks dependencies, installs anything missing, builds the backend
and prepares the system integration:

```bash
bash -c 'if ! command -v curl >/dev/null 2>&1; then sudo pacman -S --needed --noconfirm -- curl || exit 1; fi; curl -fsSL https://raw.githubusercontent.com/ikermiranda98/omarchy-iprotate/main/install.sh | bash'
```

Install without running automatic system setup:

```bash
bash -c 'if ! command -v curl >/dev/null 2>&1; then sudo pacman -S --needed --noconfirm -- curl || exit 1; fi; curl -fsSL https://raw.githubusercontent.com/ikermiranda98/omarchy-iprotate/main/install.sh | IPROTATE_NO_SETUP=1 bash'
```

If automatic setup could not run, run it later from a terminal:

```bash
~/.config/omarchy/plugins/omarchy-iprotate/helper/omarchy-iprotate --setup
```

The installer checks and installs missing dependencies, adds or updates the
git-managed plugin, builds the Rust helper, installs the launcher and icon,
enables the bar widget and initializes fresh preferences so every app starts
inside WARP. Setup asks for `sudo` once and installs any remaining runtime
packages, nftables rules, systemd units, root binaries and the limited
passwordless sudoers rule. The first rotation or Turn on enables and starts the
IPv4-block units, starts `warp-svc` and registers WARP if needed.

## Update, uninstall and purge

Update the installed plugin:

```bash
~/.config/omarchy/plugins/omarchy-iprotate/install.sh
```

Uninstall and keep saved preferences and rotation history:

```bash
~/.config/omarchy/plugins/omarchy-iprotate/install.sh --uninstall
```

Uninstall without the confirmation prompt:

```bash
~/.config/omarchy/plugins/omarchy-iprotate/install.sh --uninstall --yes
```

Remove everything, including saved preferences and history:

```bash
~/.config/omarchy/plugins/omarchy-iprotate/install.sh --purge
```

Purge without the confirmation prompt:

```bash
~/.config/omarchy/plugins/omarchy-iprotate/install.sh --purge --yes
```

Uninstall and purge stop and disable the plugin's systemd units, remove its
nftables tables, root files, sudoers rule, wrappers, desktop overrides, plugin
drop-ins, launcher and icon, and scrub `omarchy-iprotate` from
`~/.config/omarchy/shell.json`. Running Chrome and other bypassed processes are
migrated out of `chromebypass.slice` instead of being killed. Cloudflare WARP
and `nftables` stay installed, WARP registration stays intact, and clipboard
history is not touched.

A plain `--uninstall` keeps `chrome-bypass`, `excluded-apps`,
`excluded-plugins` and `history.log*` in `~/.local/state/omarchy-iprotate`.
`--purge` deletes that directory. Removing `/etc/sudoers.d/omarchy-iprotate`
requires interactive `sudo`, so run uninstall and purge from a terminal.

If updating fails because WARP's IPv4 block prevents GitHub access, turn WARP
off from the panel first and retry.

## Usage

Click the planet in the Omarchy bar to open the panel:

- **New IP** rotates the WARP egress IP while WARP stays on.
- **Power** turns WARP on or off and applies or removes the IPv4 block.
- **Network** shows the current egress address with a copy button, IPv4-block
  state, last rotation time and rotation history.
- **App exclusions** lists excluded apps and plugins, or searches all installed
  apps and eligible plugins. Toggle a row to exclude or include it in hot.
  Chrome appears as a special row backed by the Chrome bypass.

Panel animations respect Omarchy's reduced-motion setting. Exclusion changes
take effect immediately and do not start a rotation. Existing processes are
migrated into or out of `chromebypass.slice`; Chromium-family browsers restart
their network service process so open windows use the new route.

## Command line

The helper path is `~/.config/omarchy/plugins/omarchy-iprotate/helper/omarchy-iprotate`.
Each command below is complete and can be copied as-is.

Rotate the WARP egress IP:

```bash
~/.config/omarchy/plugins/omarchy-iprotate/helper/omarchy-iprotate
```

Rotate without applying the IPv4 block for this run:

```bash
~/.config/omarchy/plugins/omarchy-iprotate/helper/omarchy-iprotate --v4
```

Show human-readable status:

```bash
~/.config/omarchy/plugins/omarchy-iprotate/helper/omarchy-iprotate --status
```

Show JSON status:

```bash
~/.config/omarchy/plugins/omarchy-iprotate/helper/omarchy-iprotate --status --json
```

Show JSON status without egress probes:

```bash
~/.config/omarchy/plugins/omarchy-iprotate/helper/omarchy-iprotate --status --json --fast
```

Turn WARP on without rotating:

```bash
~/.config/omarchy/plugins/omarchy-iprotate/helper/omarchy-iprotate --on
```

Turn WARP off and remove the IPv4 block:

```bash
~/.config/omarchy/plugins/omarchy-iprotate/helper/omarchy-iprotate --off
```

List apps and plugins:

```bash
~/.config/omarchy/plugins/omarchy-iprotate/helper/omarchy-iprotate --list-apps --json
```

Exclude Chrome from WARP:

```bash
~/.config/omarchy/plugins/omarchy-iprotate/helper/omarchy-iprotate --exclude-chrome
```

Include Chrome in WARP:

```bash
~/.config/omarchy/plugins/omarchy-iprotate/helper/omarchy-iprotate --include-chrome
```

Exclude an app (replace `<app.desktop>` with its desktop ID):

```bash
~/.config/omarchy/plugins/omarchy-iprotate/helper/omarchy-iprotate --exclude-app <app.desktop>
```

Include an app (replace `<app.desktop>` with its desktop ID):

```bash
~/.config/omarchy/plugins/omarchy-iprotate/helper/omarchy-iprotate --include-app <app.desktop>
```

Exclude a plugin (replace `<plugin-id>` with its plugin ID):

```bash
~/.config/omarchy/plugins/omarchy-iprotate/helper/omarchy-iprotate --exclude-plugin <plugin-id>
```

Include a plugin (replace `<plugin-id>` with its plugin ID):

```bash
~/.config/omarchy/plugins/omarchy-iprotate/helper/omarchy-iprotate --include-plugin <plugin-id>
```

Show full usage and all options:

```bash
~/.config/omarchy/plugins/omarchy-iprotate/helper/omarchy-iprotate --help
```

## How it works

- **Rotation:** ensures `warp-svc` is running and WARP is registered, sets the
  tunnel MTU (default `1280`), applies the IPv4 block only when IPv6 is
  healthy, probes the current egress address, and reconnects with fast polling.
  A new egress must be valid for its address family, differ from the previous
  address, and not reuse a recently seen IPv6 prefix. If reconnects fail it
  rotates tunnel keys, then attempts a guarded re-registration with cooldown
  and rate-limit handling. Managed accounts are never re-registered, and a lock
  prevents concurrent rotations.
- **IPv4 block:** nftables table `ip warpv4block`, loaded by `warpv6.service`.
  The watchdog removes the block if IPv6 fails and records `/run/warpv6-down`.
  Use `--v4` or `FORCE_V6=0` if IPv6 is unavailable.
- **System files:** nftables files in `/etc/nftables.d`, units
  `warpv6.service`, `warpv6-watchdog.service`, `chromebypass.service` and
  `chromebypass-watch.service`, root binary
  `/usr/local/lib/omarchy-iprotate/iprotate`, Chrome wrapper
  `/usr/local/bin/chrome-warp-bypass`, marker `/run/warpv6-down`, and sudoers
  rule `/etc/sudoers.d/omarchy-iprotate`.
- **Exclusions:** app launches use desktop overrides and wrappers, plugins use
  systemd user drop-ins, and Chrome uses its wrapper, `inet chrome_bypass`
  table, units and watcher. All bypassed processes run in `chromebypass.slice`
  while WARP stays connected.
- **State:** saved preferences, history and transient files live in
  `~/.local/state/omarchy-iprotate`.

## Troubleshooting

- **GitHub or IPv4-only sites fail while WARP is on:** the IPv4 block is active
  by design. Turn WARP off in the panel before updating, or rotate with `--v4`
  when IPv6 is unavailable.
- **Setup, uninstall or purge asks for a password:** removing the sudoers file is
  intentionally not passwordless. Run from an interactive terminal.
- **Rotation fails or repeats a range:** ipRotate retries, rotates tunnel keys,
  then attempts one guarded re-registration. Managed and organizational WARP
  accounts skip re-registration.
- **Chrome still uses WARP after exclusion:** close and reopen Chrome through
  the wrapped launcher so its network service picks up the bypass.
- **A plugin cannot be excluded:** only plugins with discoverable systemd user
  units or executable paths can be moved into the bypass slice.
- **`omarchy plugin remove` fails:** uninstall falls back to manual removal,
  rescans and scrubs `shell.json`. Restart the shell if it keeps a stale plugin
  entry.

## Development

Build the release backend:

```bash
PATH="$HOME/.cargo/bin:$PATH" cargo build --manifest-path "$HOME/.config/omarchy/plugins/omarchy-iprotate/rust/Cargo.toml" --release --locked
```

Check installer syntax:

```bash
bash -n "$HOME/.config/omarchy/plugins/omarchy-iprotate/install.sh"
```

The backend is a single Rust binary using only `libc` and `serde_json`. QML
files are loaded directly from the plugin directory by `omarchy-shell`, and
`install.sh` copies the built binary into `helper/omarchy-iprotate`.

## License

GPL-3.0.
