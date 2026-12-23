# ipRotate for Omarchy

An Omarchy bar widget for Cloudflare WARP: connection status, egress address,
IPv4 block, IP rotation, power, and hot exclusion of apps, browsers and
Omarchy plugins.

## Requirements

- Omarchy (`omarchy`, `omarchy-shell`)
- `bash`, `curl` (or `wget`), `jq`, `git`
- Rust toolchain (`cargo`/`rustc`) to build the backend
- `sudo` for the one-time setup

The backend is a single Rust binary; Python is not needed at runtime.

Check missing tools:

```bash
for c in curl bash jq git cargo omarchy; do
  command -v "$c" >/dev/null || echo "missing: $c"
done
```

Install missing ones on Arch:

```bash
sudo pacman -S --needed curl jq git rust
```

## Install

Run from an interactive terminal:

```bash
curl -fsSL https://raw.githubusercontent.com/ikermiranda98/omarchy-iprotate/main/install.sh | bash
```

The installer adds the git-managed plugin, builds the Rust backend, enables
the bar widget and launcher entry, and runs the one-time setup. It asks for
your `sudo` password once and installs missing `nftables` and Cloudflare WARP
packages if needed. If Rust was installed with rustup, the installer also finds
`~/.cargo/bin/cargo`; keep WARP off while building if crates need downloading.

Without `curl`:

```bash
bash <(wget -qO- https://raw.githubusercontent.com/ikermiranda98/omarchy-iprotate/main/install.sh)
```

## Use

Click the planet in the bar or the **ipRotate** launcher entry. From the panel:

- **New IP** gets a new WARP egress IP while WARP is on.
- The power icon toggles WARP off (removing the IPv4 block) and back on.
- Search to exclude or include apps, browsers and plugins in hot.
- Open **Network** for the egress address, IPv4 block, last rotation and history.

## Update or Remove

```bash
~/.config/omarchy/plugins/omarchy-iprotate/install.sh              # update
~/.config/omarchy/plugins/omarchy-iprotate/install.sh --uninstall  # keep preferences
~/.config/omarchy/plugins/omarchy-iprotate/install.sh --purge      # remove everything
```

## License

GPL-3.0.
