# ipRotate for Omarchy

An Omarchy bar widget and native Rust backend for Cloudflare WARP. It shows
WARP status and egress addresses, forces IPv6 egress, rotates the WARP IP,
switches WARP power, and excludes apps, browsers and Omarchy plugins from WARP
without restarting the desktop.

Built with **Rust** (backend), **QML** (Omarchy bar widget) and **Shell**
(installer bootstrap).

## Releases

- **v1.1.1 (current) — Rust optimization.** In-process daemon status/apps,
  grouped `systemctl` queries and native Rust install/uninstall/purge. Locally
  measured vs Bash/Python: daemon startup 725.86 → 88.51 ms (8.2×), fast refresh
  1004.91 → 84.82 ms (11.85×), CLI status 1066.90 → 114.72 ms (9.3×) and
  `--list-apps` 716.74 → 16.09 ms (44.5×). Against the previous Rust build:
  session wall −15.3% and external spawns 110 → 58.
- **v1.1.0** — Rust rewrite with automatic dependency installation, IPv6 egress
  enforcement, hot app/plugin/Chrome exclusions and complete uninstall/purge.
- **v1.0.0** — Original shell-script release.

## Features

- Rotates the WARP egress IP with reconnect retries, tunnel key rotation and a
  guarded re-registration fallback.
- Blocks IPv4 on the WARP tunnel so egress uses IPv6, with a watchdog that lifts
  the block if IPv6 fails.
- Turns WARP on and off and shows egress address, IPv4-block state, last
  rotation and history.
- Excludes apps, Omarchy plugins and Chrome in hot through `chromebypass.slice`,
  moving running processes without closing them.

## Install

Requires Omarchy on Arch Linux, an interactive terminal and internet access. Run
this single command; it checks and installs every missing package, builds the
Rust backend and prepares the system integration (asks for `sudo` once):

```bash
bash -c 'if ! command -v curl >/dev/null 2>&1; then sudo pacman -S --needed --noconfirm -- curl || exit 1; fi; curl -fsSL https://raw.githubusercontent.com/ikermiranda98/omarchy-iprotate/main/install.sh | bash'
```

The installer handles `jq`, `git`, `curl`, `rust`, `base-devel`, `nftables`,
`iproute2`, `gum` and Cloudflare WARP (`cloudflare-warp-bin`). To update, rerun
the same command.

## Use

Click the planet in the Omarchy bar:

- **New IP** rotates the WARP egress IP while WARP stays on.
- **Power** turns WARP on or off and applies or removes the IPv4 block.
- **Network** shows the current egress address, IPv4-block state, last rotation
  and rotation history.
- **App exclusions** toggles apps and plugins in hot; Chrome has its own bypass.

Exclusion changes take effect immediately without rotating. Running processes
are moved into or out of `chromebypass.slice` instead of being closed.

## Uninstall

Run from an interactive terminal; it asks for confirmation and removes
everything, including saved preferences and history:

```bash
~/.config/omarchy/plugins/omarchy-iprotate/install.sh --purge
```

It stops and disables the plugin's systemd units, removes its nftables tables,
root files, sudoers rule, wrappers, desktop overrides, drop-ins, launcher, icon
and `shell.json` references. Cloudflare WARP and `nftables` stay installed, WARP
registration stays intact, and clipboard history is not touched. Running Chrome
and other bypassed processes are migrated out of `chromebypass.slice` instead of
being killed.

## Notes

- If GitHub fails while WARP is on, IPv4 is blocked by design; turn WARP off in
  the panel, update, then turn it back on.
- If setup or removal asks for a password, run from an interactive terminal.
- State and history live in `~/.local/state/omarchy-iprotate`.

## License

GPL-3.0.
