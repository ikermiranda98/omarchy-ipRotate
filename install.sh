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

find_cargo() {
  local c
  if [[ -n "${CARGO:-}" && -x "$CARGO" ]] && "$CARGO" --version >/dev/null 2>&1; then
    printf '%s\n' "$CARGO"
    return 0
  fi
  if c="$(command -v cargo 2>/dev/null)" && [[ -x "$c" ]] &&
     "$c" --version >/dev/null 2>&1; then
    printf '%s\n' "$c"
    return 0
  fi
  for c in "${CARGO_HOME:-$HOME/.cargo}/bin/cargo" "$HOME/.cargo/bin/cargo" /usr/bin/cargo; do
    if [[ -x "$c" ]] && "$c" --version >/dev/null 2>&1; then
      printf '%s\n' "$c"
      return 0
    fi
  done
  return 1
}

find_rustc() {
  local c
  if [[ -n "${RUSTC:-}" && -x "$RUSTC" ]] && "$RUSTC" --version >/dev/null 2>&1; then
    printf '%s\n' "$RUSTC"
    return 0
  fi
  if c="$(command -v rustc 2>/dev/null)" && [[ -x "$c" ]] &&
     "$c" --version >/dev/null 2>&1; then
    printf '%s\n' "$c"
    return 0
  fi
  for c in "${CARGO_HOME:-$HOME/.cargo}/bin/rustc" "$HOME/.cargo/bin/rustc" /usr/bin/rustc; do
    if [[ -x "$c" ]] && "$c" --version >/dev/null 2>&1; then
      printf '%s\n' "$c"
      return 0
    fi
  done
  return 1
}

run_sudo() {
  if [[ -t 0 ]]; then
    sudo "$@"
  elif (exec </dev/tty) 2>/dev/null; then
    sudo "$@" </dev/tty
  else
    sudo -n "$@"
  fi
}

ensure_install_dependencies() {
  local c pkg cargo rustc
  local -a pkgs=()
  local -A seen=()

  add_pkg() {
    pkg="$1"
    [[ -n "$pkg" ]] || return 0
    if [[ -z "${seen[$pkg]+x}" ]]; then
      seen[$pkg]=1
      pkgs+=("$pkg")
    fi
  }

  say "Checking required packages..."
  command -v jq >/dev/null 2>&1 || add_pkg jq
  command -v git >/dev/null 2>&1 || add_pkg git
  command -v curl >/dev/null 2>&1 || add_pkg curl
  command -v nft >/dev/null 2>&1 || add_pkg nftables
  if ! command -v ip >/dev/null 2>&1 || ! command -v ss >/dev/null 2>&1; then
    add_pkg iproute2
  fi
  if ! command -v cc >/dev/null 2>&1 && ! command -v gcc >/dev/null 2>&1; then
    add_pkg base-devel
  fi
  command -v make >/dev/null 2>&1 || add_pkg base-devel
  command -v gum >/dev/null 2>&1 || add_pkg gum
  cargo="$(find_cargo || true)"
  rustc="$(find_rustc || true)"
  if [[ -z "$cargo" || -z "$rustc" ]]; then
    add_pkg rust
  fi

  if (( ${#pkgs[@]} > 0 )); then
    command -v pacman >/dev/null 2>&1 ||
      fail "pacman is required to install missing packages: ${pkgs[*]}"
    command -v sudo >/dev/null 2>&1 ||
      fail "sudo is required to install missing packages: ${pkgs[*]}"
    say "Installing missing packages: ${pkgs[*]}"
    run_sudo pacman -S --needed --noconfirm -- "${pkgs[@]}" ||
      fail "could not install missing packages: ${pkgs[*]}"
    hash -r 2>/dev/null || true
    cargo="$(find_cargo || true)"
    rustc="$(find_rustc || true)"
  else
    say "Required packages are already installed."
  fi

  for c in jq git curl nft ip ss gum; do
    command -v "$c" >/dev/null 2>&1 ||
      fail "required command '$c' is missing after dependency setup"
  done
  if ! command -v cc >/dev/null 2>&1 && ! command -v gcc >/dev/null 2>&1; then
    fail "a C compiler is required to build the Rust backend"
  fi
  command -v make >/dev/null 2>&1 ||
    fail "make is required to build Rust dependencies"
  [[ -n "$cargo" ]] || fail "cargo is required to build the Rust backend"
  [[ -n "$rustc" ]] || fail "rustc is required to build the Rust backend"
}

if (( ! UNINSTALL )); then
  command -v omarchy-shell >/dev/null 2>&1 ||
    fail "Omarchy Shell is required (the omarchy-shell command was not found)."
  ensure_install_dependencies
fi

command -v jq >/dev/null 2>&1 || fail "jq is required."
command -v git >/dev/null 2>&1 || fail "git is required."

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

scrub_shell_config() {
  local cfg="$CONFIG_HOME/omarchy/shell.json" tmp rc=0
  [[ -f "$cfg" ]] || return 0
  command -v jq >/dev/null 2>&1 || return 1
  tmp=$(mktemp "${cfg}.XXXXXX") || return 1
  if jq --arg id "$PLUGIN_ID" '
    def is_ours:
      if type == "object" then ((.id // "") == $id)
      elif type == "string" then . == $id
      else false end;
    def drop_id: map(select(is_ours | not));
    if (.bar? | type) == "object" then
      (if .bar.id == $id then del(.bar.id) else . end)
      | if (.bar.layout? | type) == "object" then
          .bar.layout |= with_entries(
            if (.value | type) == "array" then .value |= drop_id else . end
          )
        else . end
    else . end
    | if (.plugins? | type) == "array" then .plugins |= drop_id else . end
    | if (.disabled? | type) == "array" then .disabled |= drop_id else . end
    | if (.disabledPlugins? | type) == "array" then
        .disabledPlugins |= drop_id
        | if (.disabledPlugins | length) == 0 then del(.disabledPlugins) else . end
      else . end
  ' "$cfg" >"$tmp" 2>/dev/null; then
    if cmp -s "$cfg" "$tmp"; then
      rm -f "$tmp"
    else
      chmod --reference="$cfg" "$tmp" 2>/dev/null || true
      if ! mv -f "$tmp" "$cfg"; then
        rm -f "$tmp"
        rc=1
      fi
    fi
  else
    rm -f "$tmp"
    rc=1
  fi
  return "$rc"
}

cleanup_restored_files() {
  local prewarm="$CONFIG_HOME/systemd/user/omarchy-browser-prewarm.service.d/10-chrome-warp-bypass.conf"
  local apps="$DATA_HOME/applications"
  local backup="$STATE_DIR/desktop-backup"
  local marker="# Managed by omarchy-iprotate: plugin bypass"
  local f id rc=0

  rm -rf -- "$DATA_HOME/omarchy-iprotate" || rc=1
  [[ -e "$DATA_HOME/omarchy-iprotate" || -L "$DATA_HOME/omarchy-iprotate" ]] && rc=1

  if [[ -e "$prewarm" || -L "$prewarm" ]]; then
    rm -f -- "$prewarm" || rc=1
    [[ -e "$prewarm" || -L "$prewarm" ]] && rc=1
  fi
  rmdir "$(dirname "$prewarm")" 2>/dev/null || true

  if [[ -d "$CONFIG_HOME/systemd/user" ]]; then
    while IFS= read -r -d '' f; do
      if grep -qF -- "$marker" "$f" 2>/dev/null; then
        rm -f -- "$f" || rc=1
        [[ -e "$f" ]] && rc=1
        rmdir "$(dirname "$f")" 2>/dev/null || true
      fi
    done < <(find "$CONFIG_HOME/systemd/user" -mindepth 2 -maxdepth 2 \
      -type f -name '10-iprotate-bypass.conf' -print0 2>/dev/null)
  fi

  if [[ -d "$backup" ]]; then
    for f in "$backup"/*.orig; do
      [[ -e "$f" ]] || continue
      id=${f##*/}
      id=${id%.orig}
      if [[ -n "$id" ]] && install -d "$apps" 2>/dev/null &&
         cp -f -- "$f" "$apps/$id" 2>/dev/null &&
         [[ -e "$apps/$id" ]]; then
        rm -f -- "$f" || rc=1
      else
        rc=1
      fi
    done
    for f in "$backup"/*.none; do
      [[ -e "$f" ]] || continue
      id=${f##*/}
      id=${id%.none}
      if [[ -n "$id" ]]; then
        if [[ -e "$apps/$id" || -L "$apps/$id" ]]; then
          rm -f -- "$apps/$id" || rc=1
        fi
        if [[ ! -e "$apps/$id" && ! -L "$apps/$id" ]]; then
          rm -f -- "$f" || rc=1
        else
          rc=1
        fi
      else
        rc=1
      fi
    done
    rmdir "$backup" 2>/dev/null || true
    [[ -e "$backup" ]] && rc=1
  fi

  if [[ -d "$apps" ]]; then
    while IFS= read -r -d '' f; do
      if head -n 1 -- "$f" 2>/dev/null | grep -qF -- '# Managed by omarchy-iprotate:'; then
        rm -f -- "$f" || rc=1
        [[ -e "$f" ]] && rc=1
      fi
    done < <(find "$apps" -maxdepth 1 -type f -name '*.desktop' -print0 2>/dev/null)
  fi

  if command -v systemctl >/dev/null 2>&1; then
    systemctl --user daemon-reload >/dev/null 2>&1 || true
  fi
  return "$rc"
}

kill_helper_daemon() {
  local want="$TARGET/helper/omarchy-iprotate" d
  local -a pids=() args=()
  _find_helper_daemons() {
    pids=()
    for d in /proc/[0-9]*; do
      [[ -r "$d/cmdline" ]] || continue
      args=()
      mapfile -d '' -t args < "$d/cmdline" 2>/dev/null || true
      if [[ ${#args[@]} -eq 2 && ${args[0]:-} == "$want" && ${args[1]:-} == "--daemon" ]]; then
        pids+=("${d#/proc/}")
      fi
    done
  }
  for ((i = 0; i < 40; i++)); do
    _find_helper_daemons
    (( ${#pids[@]} == 0 )) && return 0
    for pid in "${pids[@]}"; do
      kill "$pid" 2>/dev/null || true
    done
    sleep 0.05
  done
  _find_helper_daemons
  for pid in "${pids[@]}"; do
    kill -9 "$pid" 2>/dev/null || true
  done
  sleep 0.05
  _find_helper_daemons
  (( ${#pids[@]} == 0 ))
}

run_cleanup() {
  local helper="$1"
  if [[ -t 0 ]]; then
    "$helper" --cleanup
  elif (exec </dev/tty) 2>/dev/null; then
    "$helper" --cleanup </dev/tty
  else
    "$helper" --cleanup
  fi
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

  failed=0
  HELPER="$TARGET/helper/omarchy-iprotate"
  if [[ -x "$HELPER" ]]; then
    say "Removing system files, nftables rules, services and app overrides"
    if ! run_cleanup "$HELPER"; then
      say "warning: the system integration could not be removed completely (sudo needed)"
      failed=1
    fi
  else
    say "warning: $HELPER not found; skipping system integration cleanup"
    failed=1
  fi
  if ! cleanup_restored_files; then
    say "warning: some user files or overrides could not be restored/removed"
    failed=1
  fi

  remove_failed=0
  if plugin_listed || [[ -e "$TARGET" || -L "$TARGET" ]]; then
    if plugin_listed && [[ -e "$TARGET" || -L "$TARGET" ]]; then
      say "Removing $PLUGIN_ID"
      if ! omarchy plugin remove "$PLUGIN_ID" --yes; then
        say "warning: omarchy plugin remove failed; removing $TARGET manually"
        remove_failed=1
      fi
    else
      remove_failed=1
    fi
    if (( remove_failed )); then
      omarchy-shell shell setPluginEnabled "$PLUGIN_ID" false >/dev/null 2>&1 || true
      rm -rf -- "$TARGET"
      if [[ -e "$TARGET" || -L "$TARGET" ]]; then
        fail "could not remove $TARGET"
      fi
      omarchy-shell shell rescanPlugins >/dev/null 2>&1 || true
    fi
  fi
  if [[ -e "$TARGET" || -L "$TARGET" ]]; then
    omarchy-shell shell setPluginEnabled "$PLUGIN_ID" false >/dev/null 2>&1 || true
    rm -rf -- "$TARGET"
    if [[ -e "$TARGET" || -L "$TARGET" ]]; then
      fail "could not remove $TARGET"
    fi
    omarchy-shell shell rescanPlugins >/dev/null 2>&1 || true
  fi
  if ! scrub_shell_config; then
    say "warning: could not scrub $PLUGIN_ID from shell.json"
    failed=1
  fi
  omarchy-shell shell rescanPlugins >/dev/null 2>&1 || true
  if plugin_listed; then
    say "warning: $PLUGIN_ID is still listed by omarchy-shell; restart the shell to refresh"
  fi
  if ! kill_helper_daemon; then
    say "warning: a leftover helper daemon is still running"
    failed=1
  fi

  remove_entry
  refresh_desktop
  if [[ -e "$DATA_HOME/applications/$PLUGIN_ID.desktop" ||
        -e "$DATA_HOME/icons/hicolor/scalable/apps/$PLUGIN_ID.svg" ]]; then
    say "warning: launcher or icon could not be removed"
    failed=1
  fi

  if (( PURGE )); then
    rm -rf -- "$STATE_DIR"
    if [[ -e "$STATE_DIR" ]]; then
      say "warning: could not remove $STATE_DIR"
      failed=1
    fi
    if (( failed == 0 )); then
      say "Removed completely, including saved state and history."
    else
      say "Removed with warnings; review the messages above."
    fi
  else
    if (( failed == 0 )); then
      say "Removed. Saved preferences/history in ~/.local/state/omarchy-iprotate were kept (use --purge to delete them)."
    else
      say "Removed with warnings; saved preferences/history in ~/.local/state/omarchy-iprotate were kept."
    fi
  fi
  exit "$failed"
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
    cmp -s "$sysbin" "$TARGET/helper/omarchy-iprotate" &&
    command -v warp-cli >/dev/null 2>&1 &&
    command -v nft >/dev/null 2>&1 &&
    command -v ip >/dev/null 2>&1 &&
    command -v ss >/dev/null 2>&1 &&
    command -v curl >/dev/null 2>&1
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
