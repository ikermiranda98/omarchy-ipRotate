# ipRotate for Omarchy

An Omarchy bar widget for Cloudflare WARP: connection status, egress address,
IPv4 block, IP rotation, power, and hot exclusion of apps, browsers and
Omarchy plugins.

## Requirements

- Omarchy (`omarchy`, `omarchy-shell`)
- `bash`, `curl` (or `wget`), `jq`, `git`, `python3`
- `sudo` for the one-time setup

Check missing tools:

```bash
for c in curl bash jq git python3 omarchy; do
  command -v "$c" >/dev/null || echo "missing: $c"
done
```

Install missing ones on Arch:

```bash
sudo pacman -S --needed curl jq git python3
```

## Install

Run from an interactive terminal:

```bash
curl -fsSL https://raw.githubusercontent.com/ikermiranda98/omarchy-iprotate/main/install.sh | bash
```

The installer adds the git-managed plugin, enables the bar widget and launcher
entry, and runs the one-time setup. It asks for your `sudo` password once and
installs missing `nftables` and Cloudflare WARP packages if needed.

Without `curl`:

```bash
bash <(wget -qO- https://raw.githubusercontent.com/ikermiranda98/omarchy-iprotate/main/install.sh)
```

## Use

Click the planet in the bar or the **ipRotate** launcher entry. From the panel:

- **New IP** gets a new WARP egress IP while WARP is on.
- **Turn off** stops WARP and removes the IPv4 block; **Turn on** brings WARP back.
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
