#!/usr/bin/env bash
# Install, update or remove ipRotate for Omarchy and its app-launcher entry.
#
#   curl -fsSL https://raw.githubusercontent.com/ikermiranda98/omarchy-iprotate/main/install.sh | bash
#   ./install.sh              install/update and add the launcher entry
#   ./install.sh --uninstall  remove the plugin, launcher, system integration and overrides
#   ./install.sh --purge      remove everything, including saved state and history
#   ./install.sh --yes        do not ask before uninstalling
#
# Safe to run again: a git-managed plugin is updated, the .desktop file and
# icon are rewritten, and the bar widget is enabled when needed.

set -euo pipefail

REPO_URL="${IPROTATE_REPO:-https://github.com/ikermiranda98/omarchy-iprotate.git}"
PLUGIN_ID="omarchy-iprotate"
CONFIG_HOME="${XDG_CONFIG_HOME:-$HOME/.config}"
DATA_HOME="${XDG_DATA_HOME:-$HOME/.local/share}"
TARGET="$CONFIG_HOME/omarchy/plugins/$PLUGIN_ID"
STATE_DIR="${XDG_STATE_HOME:-$HOME/.local/state}/omarchy-iprotate"
UNINSTALL=0
PURGE=0
ASSUME_YES=0
FRESH_INSTALL=0

for arg in "$@"; do
  case "$arg" in
    --uninstall|remove) UNINSTALL=1 ;;
    --purge) UNINSTALL=1; PURGE=1 ;;
    --yes|-y) ASSUME_YES=1 ;;
    --help|-h)
      sed -n '2,11p' "$0" | sed 's/^# \{0,1\}//'
      exit 0
      ;;
    *) printf 'install.sh: unknown option %s\n' "$arg" >&2; exit 2 ;;
  esac
done

say() { printf '  %s\n' "$*"; }
fail() { printf 'install.sh: %s\n' "$*" >&2; exit 1; }

command -v omarchy >/dev/null 2>&1 ||
  fail "Omarchy is required (the omarchy command was not found)."
command -v jq >/dev/null 2>&1 || fail "jq is required."
command -v git >/dev/null 2>&1 || fail "git is required."

find_cargo() {
  if [[ -n "${CARGO:-}" && -x "$CARGO" ]]; then
    printf '%s\n' "$CARGO"
    return 0
  fi
  if command -v cargo >/dev/null 2>&1; then
    command -v cargo
    return 0
  fi
  local c
  for c in "${CARGO_HOME:-$HOME/.cargo}/bin/cargo" "$HOME/.cargo/bin/cargo" /usr/bin/cargo; do
    if [[ -x "$c" ]]; then
      printf '%s\n' "$c"
      return 0
    fi
  done
  return 1
}

build_helper() {
  local cargo="$1" cargo_dir
  [[ -f "$TARGET/rust/Cargo.toml" ]] ||
    fail "Rust backend source not found at $TARGET/rust"
  cargo_dir="$(dirname "$cargo")"
  say "Building Rust backend..."
  if ! (cd "$TARGET/rust" && PATH="$cargo_dir:$PATH" "$cargo" build --release --locked); then
    fail "could not build the Rust backend (check cargo and network)"
  fi
  install -d "$TARGET/helper"
  install -m 0755 "$TARGET/rust/target/release/omarchy-iprotate" "$TARGET/helper/omarchy-iprotate"
}

CARGO_BIN=""
if (( ! UNINSTALL )); then
  CARGO_BIN="$(find_cargo || true)"
  if [[ -z "$CARGO_BIN" ]]; then
    fail "cargo is required to build the Rust backend; install the rust package or rustup"
  fi
fi

is_iprotate() {
  [[ -f "$1/manifest.json" ]] &&
    jq -e --arg id "$PLUGIN_ID" '.id == $id' "$1/manifest.json" >/dev/null 2>&1
}

plugin_listed() {
  omarchy plugin list --json 2>/dev/null |
    jq -e --arg id "$PLUGIN_ID" 'any(.[]; .id == $id)' >/dev/null 2>&1
}

plugin_enabled() {
  omarchy plugin list --json 2>/dev/null |
    jq -e --arg id "$PLUGIN_ID" 'any(.[]; .id == $id and .enabled == true)' >/dev/null 2>&1
}

remove_entry() {
  rm -f "$DATA_HOME/applications/$PLUGIN_ID.desktop" \
        "$DATA_HOME/icons/hicolor/scalable/apps/$PLUGIN_ID.svg"
}

refresh_desktop() {
  command -v update-desktop-database >/dev/null 2>&1 &&
    update-desktop-database "$DATA_HOME/applications" >/dev/null 2>&1 || true
  command -v gtk-update-icon-cache >/dev/null 2>&1 &&
    gtk-update-icon-cache -q -t -f "$DATA_HOME/icons/hicolor" >/dev/null 2>&1 || true
}

if (( UNINSTALL )); then
  if (( ! ASSUME_YES )); then
    if [[ -t 0 ]]; then
      if (( PURGE )); then
        printf 'Remove ipRotate, its system integration and all saved state/history? [y/N] '
      else
        printf 'Remove ipRotate, its system integration and launcher (keep saved state)? [y/N] '
      fi
      read -r answer || answer=""
      [[ "$answer" =~ ^[Yy]$ ]] || { say "Cancelled."; exit 0; }
    else
      fail "refusing to uninstall without confirmation; pass --yes"
    fi
  fi
  HELPER="$TARGET/helper/omarchy-iprotate"
  OLD_HELPER="$TARGET/helper/omarchy-iprotate.sh"
  if [[ -x "$HELPER" ]]; then
    say "Removing system files, nftables rules, services and app overrides"
    if ! "$HELPER" --cleanup; then
      say "warning: the system integration could not be removed completely (sudo needed)"
    fi
  elif [[ -f "$OLD_HELPER" ]]; then
    say "Removing system files, nftables rules, services and app overrides"
    if ! bash "$OLD_HELPER" --cleanup; then
      say "warning: the system integration could not be removed completely (sudo needed)"
    fi
  else
    say "warning: $HELPER not found; skipping system integration cleanup"
  fi
  if plugin_listed; then
    say "Removing $PLUGIN_ID"
    omarchy plugin remove "$PLUGIN_ID" --yes || true
  elif [[ -e "$TARGET" ]]; then
    rm -rf "$TARGET"
    omarchy-shell shell rescanPlugins >/dev/null 2>&1 || true
  fi
  remove_entry
  refresh_desktop
  if (( PURGE )); then
    rm -rf "$STATE_DIR"
    say "Removed completely, including saved state and history."
  else
    say "Removed. Saved preferences/history in ~/.local/state/omarchy-iprotate were kept (use --purge to delete them)."
  fi
  exit 0
fi

if [[ -e "$TARGET" ]]; then
  is_iprotate "$TARGET" ||
    fail "$TARGET exists but is not the ipRotate plugin; move it away first."
  if [[ -d "$TARGET/.git" ]]; then
    say "Updating $PLUGIN_ID from $REPO_URL"
    if update_output="$(omarchy plugin update "$PLUGIN_ID" --yes 2>&1)"; then
      [[ -n "$update_output" ]] && printf '%s\n' "$update_output"
    else
      [[ -n "$update_output" ]] && printf '%s\n' "$update_output" >&2
      say "warning: could not update $PLUGIN_ID (network unavailable or local changes); keeping the installed copy"
      if command -v warp-cli >/dev/null 2>&1 && systemctl is-active --quiet warp-svc 2>/dev/null; then
        say "  If WARP is on, its IPv4 block can prevent reaching GitHub. Turn WARP off in ipRotate and try again."
      fi
    fi
  else
    say "Replacing legacy non-git install with a git-managed plugin"
    backup_root=$(mktemp -d "${TMPDIR:-/tmp}/omarchy-iprotate.legacy.XXXXXX")
    legacy_backup="$backup_root/plugin"
    mv "$TARGET" "$legacy_backup"
    if ! omarchy plugin add "$REPO_URL" --enable --yes; then
      mv "$legacy_backup" "$TARGET"
      rm -rf "$backup_root"
      fail "could not add $PLUGIN_ID from $REPO_URL"
    fi
    rm -rf "$backup_root"
  fi
else
  say "Installing $PLUGIN_ID from $REPO_URL"
  omarchy plugin add "$REPO_URL" --enable --yes
  FRESH_INSTALL=1
fi

if ! plugin_enabled; then
  say "Enabling $PLUGIN_ID"
  omarchy plugin enable "$PLUGIN_ID" --section right
fi

if (( FRESH_INSTALL )); then
  # First install starts with every app, including Chrome, inside WARP.
  # Write explicit empty preferences without overwriting legacy user choices.
  mkdir -p "$STATE_DIR"
  [[ -e "$STATE_DIR/chrome-bypass" ]] || printf 'off\n' >"$STATE_DIR/chrome-bypass"
  [[ -e "$STATE_DIR/excluded-apps" ]] || : >"$STATE_DIR/excluded-apps"
fi

build_helper "$CARGO_BIN"

# The launcher entry is only a shortcut: it sends the same IPC call the bar
# widget already exposes. ipRotate itself stays a bar widget, not a second process.
install -d "$DATA_HOME/applications" "$DATA_HOME/icons/hicolor/scalable/apps"
install -m 0644 "$TARGET/packaging/$PLUGIN_ID.desktop" \
  "$DATA_HOME/applications/$PLUGIN_ID.desktop"
install -m 0644 "$TARGET/packaging/$PLUGIN_ID.svg" \
  "$DATA_HOME/icons/hicolor/scalable/apps/$PLUGIN_ID.svg"
refresh_desktop

system_prepared() {
  local sysbin=/usr/local/lib/omarchy-iprotate/iprotate
  [[ -x "$sysbin" &&
     -e /etc/nftables.d/warpv6.nft &&
     -x "$TARGET/helper/omarchy-iprotate" ]] &&
    cmp -s "$sysbin" "$TARGET/helper/omarchy-iprotate"
}

run_automatic_setup() {
  local helper="$TARGET/helper/omarchy-iprotate"
  if [[ "${IPROTATE_NO_SETUP:-0}" == "1" || ! -x "$helper" ]]; then
    say "One-time setup (from a terminal, asks for sudo once) before using New IP from the panel:"
    say "  \"$helper\" --setup"
    return 0
  fi
  if [[ -t 0 ]]; then
    say "Preparing system integration (asks for sudo once)..."
    if "$helper" --setup; then
      say "System integration ready: New IP and exclusions work from the panel."
    else
      say "warning: automatic setup could not finish; run it again in a terminal:"
      say "  \"$helper\" --setup"
    fi
  elif (exec </dev/tty) 2>/dev/null; then
    say "Preparing system integration (asks for sudo once)..."
    if "$helper" --setup </dev/tty; then
      say "System integration ready: New IP and exclusions work from the panel."
    else
      say "warning: automatic setup could not finish; run it again in a terminal:"
      say "  \"$helper\" --setup"
    fi
  else
    say "No terminal available for the one-time setup. Run once in a terminal:"
    say "  \"$helper\" --setup"
  fi
}

VERSION=$(jq -r '.version // "unknown"' "$TARGET/manifest.json")
say "Installed ipRotate $VERSION. Look for ipRotate in the app launcher, or run:"
say "  omarchy-shell $PLUGIN_ID toggle"
if (( FRESH_INSTALL )) || ! system_prepared; then
  run_automatic_setup
fi
