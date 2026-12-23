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
UNINSTALL=0
PURGE=0
ASSUME_YES=0
FRESH_INSTALL=0

for arg in "$@"; do
  case "$arg" in
    --install) ;;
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

HELPER="$TARGET/helper/omarchy-iprotate"
helper_supports() {
  [[ -x "$HELPER" ]] || return 1
  local out
  out="$("$HELPER" --help 2>/dev/null)" || return 1
  [[ " $out " == *[[:space:]]"$1"[[:space:]]* ]]
}

if (( UNINSTALL )); then
  MODE_FLAG=--uninstall
  (( PURGE )) && MODE_FLAG=--purge
else
  MODE_FLAG=--install
fi

# Normal path: the Rust helper owns the installer, uninstaller and purge.
if helper_supports "$MODE_FLAG"; then
  helper_args=("$MODE_FLAG")
  (( ASSUME_YES )) && helper_args+=(--yes)
  exec "$HELPER" "${helper_args[@]}"
fi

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
  local pkg cargo rustc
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

is_iprotate() {
  [[ -f "$1/manifest.json" ]] &&
    jq -e --arg id "$PLUGIN_ID" '.id == $id' "$1/manifest.json" >/dev/null 2>&1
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
  install -m 0755 "$TARGET/rust/target/release/omarchy-iprotate" "$HELPER"
}

# Without a helper (or with an outdated one), rebuild it from the installed
# source so uninstall/purge still goes through the Rust implementation.
if (( UNINSTALL )); then
  if [[ -f "$TARGET/rust/Cargo.toml" ]] && CARGO_BIN="$(find_cargo || true)"; then
    if [[ -n "$CARGO_BIN" ]]; then
      build_helper "$CARGO_BIN"
      if helper_supports "$MODE_FLAG"; then
        helper_args=("$MODE_FLAG")
        (( ASSUME_YES )) && helper_args+=(--yes)
        exec "$HELPER" "${helper_args[@]}"
      fi
    fi
  fi
  fail "the ipRotate helper is missing or outdated; reinstall ipRotate and retry $MODE_FLAG"
fi

# Fresh curl | bash bootstrap: install dependencies, fetch the plugin, build
# the helper and delegate the remaining install work to the Rust helper.
command -v omarchy-shell >/dev/null 2>&1 ||
  fail "Omarchy Shell is required (the omarchy-shell command was not found)."
ensure_install_dependencies
command -v jq >/dev/null 2>&1 || fail "jq is required."
command -v git >/dev/null 2>&1 || fail "git is required."
CARGO_BIN="$(find_cargo || true)"
[[ -n "$CARGO_BIN" ]] ||
  fail "cargo is required to build the Rust backend; install the rust package or rustup"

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
  if ! omarchy plugin add "$REPO_URL" --enable --yes; then
    fail "could not add $PLUGIN_ID from $REPO_URL"
  fi
  FRESH_INSTALL=1
fi

build_helper "$CARGO_BIN"

if helper_supports --install; then
  export IPROTATE_BOOTSTRAPPED=1
  export IPROTATE_FRESH_INSTALL="$FRESH_INSTALL"
  helper_args=(--install)
  (( ASSUME_YES )) && helper_args+=(--yes)
  exec "$HELPER" "${helper_args[@]}"
fi

fail "the ipRotate helper does not support --install; reinstall ipRotate and try again"
