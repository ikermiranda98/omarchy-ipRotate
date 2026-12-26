# ipRotate for Omarchy

An Omarchy bar widget and native Rust backend for Cloudflare WARP. It shows
WARP status and egress addresses, forces IPv6 egress, rotates the WARP IP,
switches WARP power, and excludes apps, browsers and Omarchy plugins from WARP
without restarting the desktop.

Built with **Rust** (backend), **QML** (Omarchy bar widget) and **Shell**
(installer bootstrap).

## Releases

- **v1.2.2 (current) — WARP-off site connections, self-healing exclusions and
  setup notices.** Listed Chrome sites use the normal connection while WARP is
  switched off, in every switch position; with WARP on they still fail closed
  instead of using the normal address. The Chrome exclusion watcher reacts to
  nftables changes, restoring excluded apps' access as soon as WARP rewrites
  its firewall instead of waiting for the next poll. Excluding apps, plugins,
  Chrome and sites keeps working after an update while the system copy is from
  the previous version; the panel reports failed changes and offers a button
  to finish setup in a terminal. Uninstalled apps and plugins drop out of the
  excluded list without leaving launchers behind; launchers rewritten by their
  app are excluded again and the newest one is kept when included. Process
  detection matches only the program run, not arguments; the sudo rule drops
  unused `ss -K` permissions and failing to turn WARP off is reported as an
  error. When Chrome is the only excluded app, it now appears in the excluded
  list in the panel; the fix replaces fragile `chromeRow.visible` checks with a
  dedicated `chromeListed` property that stays true while Chrome is present.
  ipRotate now lives only in the bar: the entry older versions added to
  the app launcher is no longer installed, and updating removes it.
- **v1.2.1 — WebRTC leak fix and smoother rotation.** Stops listed
  Chrome sites from opening direct WebRTC connections, waits for the new
  address or WARP coming up during rotation instead of failing, keeps
  connections opened with the new address from being closed at rotation end,
  and removes the placeholder `tail` processes left behind by hot exclusion
  switches. WebRTC calls inside listed sites may not work.
- **v1.2.0 — Status card and per-site Chrome routing.** New panel
  with a compact status card, copyable egress address, round New IP control and
  matching animated planet; searchable app and plugin exclusions. Chrome gains
  a three-mode switch (all, only listed sites, none) with a site list; listed
  domains use WARP through a loopback SOCKS5 proxy and managed PAC policy, with
  per-site icons downloaded through WARP. Adds middle-click New IP, lost and
  no-address states, and updated English/Spanish strings.
- **v1.1.1 — Rust optimization.** In-process daemon status/apps,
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
- Turns WARP on and off and shows the current egress address and last rotation
  in the status card.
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

The planet in the Omarchy bar is green with WARP connected, grey when it is off
and red only when something failed. A satellite runs along its ring while the IP
changes. A middle click asks for a new IP; any other click opens the panel:

- The **status card** shows whether WARP is on, the current address (click to
  copy it) and when it last changed. Its switch turns WARP on or off and applies
  or removes the IPv4 block.
- The **round arrow** next to the address asks for a new IP while WARP stays on.
- **Find an app to exclude** keeps apps and plugins out of WARP in hot.
- **Google Chrome**, once excluded, has a switch with three positions: all of
  Chrome rotates (not excluded), only your sites rotate, or nothing in Chrome
  rotates. In the middle one the row folds open to paste links: those domains
  and their subdomains use WARP and the rest of the same Chrome profile uses the
  normal connection. The list is kept in the other two. Each site's icon is
  downloaded from the site itself, through WARP.

Listed sites go through a loopback SOCKS5 proxy (`omarchy-iprotate-sites.service`,
a user service) that only accepts listed domains. While WARP is on it only leaves
through WARP, so they fail to load rather than use the normal address. With WARP
switched off they use the normal connection, like the rest of Chrome. Chrome is
pointed at it by the managed policy
`/etc/opt/chrome/policies/managed/omarchy-iprotate-sites.json`. IPv4-only sites
need the IPv4 block lifted.

WebRTC ignores proxies and could show a listed site your normal address, so the
same Chrome rule stops it from opening direct connections there. Calls inside a
listed site may not work; the rest of Chrome is not affected.

A page requested while the IP is changing waits up to 20 seconds for the new one
instead of failing. It never falls back to the normal connection while WARP is on.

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
