#!/usr/bin/env bash
# Install, update or remove ipRotate for Omarchy.
#
#   curl -fsSL https://raw.githubusercontent.com/ikermiranda98/omarchy-ipRotate/main/install.sh | bash
#   ./install.sh              install or update the plugin
#   ./install.sh --uninstall  remove the plugin (keeps WARP state and exclusions)
#   ./install.sh --yes        do not ask before uninstalling
#
# Safe to run again: a git-managed plugin is updated, the bar widget is enabled
# when needed, and the old standalone ~/.local/bin/omarchy-rotate.sh is removed.

set -euo pipefail

REPO_URL="${IPROTATE_REPO:-https://github.com/ikermiranda98/omarchy-ipRotate.git}"
PLUGIN_ID="omarchy-rotate"
CONFIG_HOME="${XDG_CONFIG_HOME:-$HOME/.config}"
BIN_DIR="${XDG_BIN_HOME:-$HOME/.local/bin}"
TARGET="$CONFIG_HOME/omarchy/plugins/$PLUGIN_ID"
LEGACY_SCRIPT="$BIN_DIR/omarchy-rotate.sh"
UNINSTALL=0
ASSUME_YES=0

for arg in "$@"; do
  case "$arg" in
    --uninstall|remove) UNINSTALL=1 ;;
    --yes|-y) ASSUME_YES=1 ;;
    --help|-h)
      sed -n '2,10p' "$0" | sed 's/^# \{0,1\}//'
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

update_legacy_references() {
  local opencode_plugin="$CONFIG_HOME/opencode/plugin/warp-rotate.ts"
  if [[ -f "$opencode_plugin" ]] && grep -Fq "$LEGACY_SCRIPT" "$opencode_plugin"; then
    sed -i "s|$LEGACY_SCRIPT|$TARGET/helper/omarchy-rotate.sh|g" "$opencode_plugin" || true
  fi
}

if (( UNINSTALL )); then
  if (( ! ASSUME_YES )); then
    if [[ -t 0 ]]; then
      printf 'Remove ipRotate from Omarchy? [y/N] '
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
fi

if ! plugin_enabled; then
  say "Enabling $PLUGIN_ID"
  omarchy plugin enable "$PLUGIN_ID" --section right
fi

if [[ -e "$LEGACY_SCRIPT" ]]; then
  update_legacy_references
  rm -f "$LEGACY_SCRIPT"
  say "Removed old standalone $LEGACY_SCRIPT (the engine now lives inside the plugin)"
fi

VERSION=$(jq -r '.version // "unknown"' "$TARGET/manifest.json")
say "Installed ipRotate $VERSION. Open the panel with:"
say "  omarchy-shell $PLUGIN_ID toggle"
