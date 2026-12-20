#!/usr/bin/env bash
# Install, update or remove ipRotate for Omarchy and its app-launcher entry.
#
#   curl -fsSL https://raw.githubusercontent.com/ikermiranda98/omarchy-ipRotate/main/install.sh | bash
#   ./install.sh              install/update and add the launcher entry
#   ./install.sh --uninstall  remove the plugin, entry and icon
#   ./install.sh --yes        do not ask before uninstalling
#
# Safe to run again: a git-managed plugin is updated, the .desktop file and
# icon are rewritten, the bar widget is enabled when needed, and the old
# standalone ~/.local/bin/omarchy-rotate.sh is removed.

set -euo pipefail

REPO_URL="${IPROTATE_REPO:-https://github.com/ikermiranda98/omarchy-ipRotate.git}"
PLUGIN_ID="omarchy-rotate"
CONFIG_HOME="${XDG_CONFIG_HOME:-$HOME/.config}"
DATA_HOME="${XDG_DATA_HOME:-$HOME/.local/share}"
BIN_DIR="${XDG_BIN_HOME:-$HOME/.local/bin}"
TARGET="$CONFIG_HOME/omarchy/plugins/$PLUGIN_ID"
STATE_DIR="${XDG_STATE_HOME:-$HOME/.local/state}/warp-rotate"
LEGACY_SCRIPT="$BIN_DIR/omarchy-rotate.sh"
UNINSTALL=0
ASSUME_YES=0
FRESH_INSTALL=0

for arg in "$@"; do
  case "$arg" in
    --uninstall|remove) UNINSTALL=1 ;;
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
command -v python3 >/dev/null 2>&1 || fail "python3 is required."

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

update_legacy_references() {
  local opencode_plugin="$CONFIG_HOME/opencode/plugin/warp-rotate.ts"
  if [[ -f "$opencode_plugin" ]] && grep -Fq "$LEGACY_SCRIPT" "$opencode_plugin"; then
    sed -i "s|$LEGACY_SCRIPT|$TARGET/helper/omarchy-rotate.sh|g" "$opencode_plugin" || true
  fi
}

if (( UNINSTALL )); then
  if (( ! ASSUME_YES )); then
    if [[ -t 0 ]]; then
      printf 'Remove ipRotate, its launcher entry and its icon? [y/N] '
      read -r answer || answer=""
      [[ "$answer" =~ ^[Yy]$ ]] || { say "Cancelled."; exit 0; }
    else
      fail "refusing to uninstall without confirmation; pass --yes"
    fi
  fi
  if plugin_listed; then
    say "Removing $PLUGIN_ID"
    omarchy plugin remove "$PLUGIN_ID" --yes || true
  elif [[ -e "$TARGET" ]]; then
    rm -rf "$TARGET"
    omarchy-shell shell rescanPlugins >/dev/null 2>&1 || true
  fi
  rm -f "$LEGACY_SCRIPT"
  remove_entry
  refresh_desktop
  say "Removed. Your WARP state and exclusions in ~/.local/state/warp-rotate were kept."
  exit 0
fi

if [[ -e "$TARGET" ]]; then
  is_iprotate "$TARGET" ||
    fail "$TARGET exists but is not the ipRotate plugin; move it away first."
  if [[ -d "$TARGET/.git" ]]; then
    say "Updating $PLUGIN_ID from $REPO_URL"
    if ! omarchy plugin update "$PLUGIN_ID" --yes; then
      say "warning: could not update (local changes?); keeping the installed copy"
    fi
  else
    say "Replacing legacy non-git install with a git-managed plugin"
    backup_root=$(mktemp -d "${TMPDIR:-/tmp}/omarchy-rotate.legacy.XXXXXX")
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

if [[ -e "$LEGACY_SCRIPT" ]]; then
  update_legacy_references
  rm -f "$LEGACY_SCRIPT"
  say "Removed old standalone $LEGACY_SCRIPT (the engine now lives inside the plugin)"
fi

# The launcher entry is only a shortcut: it sends the same IPC call the bar
# widget already exposes. ipRotate itself stays a bar widget, not a second process.
install -d "$DATA_HOME/applications" "$DATA_HOME/icons/hicolor/scalable/apps"
install -m 0644 "$TARGET/packaging/$PLUGIN_ID.desktop" \
  "$DATA_HOME/applications/$PLUGIN_ID.desktop"
install -m 0644 "$TARGET/packaging/$PLUGIN_ID.svg" \
  "$DATA_HOME/icons/hicolor/scalable/apps/$PLUGIN_ID.svg"
refresh_desktop

VERSION=$(jq -r '.version // "unknown"' "$TARGET/manifest.json")
say "Installed ipRotate $VERSION. Look for ipRotate in the app launcher, or run:"
say "  omarchy-shell $PLUGIN_ID toggle"
