#!/usr/bin/env bash
# omarchy-rotate — rota la IP de salida de WARP. Sin argumentos hace todo.
#
# Pensado para Omarchy (Arch + Hyprland), pero vale en cualquier Arch.
# Se ejecuta como tu usuario (pedirá sudo), nunca como root.
#
# WARP conserva el egress IPv4 del colo y cambia el IPv6 al reconectar, así que
# el script bloquea IPv4 en el túnel con nftables para forzar IPv6, que es lo
# único que renueva la cuota. El bloqueo es persistente y lo vigila un watchdog
# que lo retira si el túnel pierde IPv6. Si el v6 no está disponible, cae solo a
# IPv4 en vez de dejarte sin red.
#
# Uso:
#   omarchy-rotate.sh              prepara, comprueba y rota
#   omarchy-rotate.sh --status     resumen y diagnóstico (no cambia nada)
#   omarchy-rotate.sh --off        apaga WARP y retira el bloqueo
#   omarchy-rotate.sh --force      ignora el enfriamiento entre rotaciones
#   omarchy-rotate.sh --v4         no bloquea IPv4 (si el v6 no te funciona)
#   omarchy-rotate.sh --if-limited solo rota si opencode registró el límite de
#                                  cuota después de la última rotación
#   omarchy-rotate.sh --quiet      sin salida por pantalla
#   omarchy-rotate.sh --install-sudoers
#                                  permite rotar sin contraseña (solo los comandos
#                                  que usa el script); --remove-sudoers lo quita.
#                                  No hace falta: la primera vez que lo ejecutas
#                                  en una terminal se instala solo.
#
# Ajustes por variable de entorno (raramente necesarios):
#   COOLDOWN=300        segundos mínimos entre rotaciones
#   DEEP_COOLDOWN=900   segundos mínimos entre re-registros
#   TRIES=8             reconexiones por nivel
#   TIMEOUT=25          segundos máximos esperando "Connected"
#   WARP_MTU=1280       MTU del túnel
#   NOTIFY=0            sin avisos de escritorio
#   AUTO_SUDOERS=0      no instalar sola la regla sudo sin contraseña
#   KILL_SOCKETS=0      no cortar las conexiones de opencode al rotar
#   KILL_ALL=1          si opencode no tiene conexiones abiertas, cortar todas
#                       las HTTPS (:443) del equipo (navegador incluido)
#   POST_ROTATE_CMD=    comando a ejecutar tras rotar
#
# Sale con 0 si rota (o si está en enfriamiento / no hace falta) y con 1 si falla.

set -euo pipefail

TRIES="${TRIES:-8}"
KEY_TRIES="${KEY_TRIES:-3}"
WAIT="${WAIT:-2}"
TIMEOUT="${TIMEOUT:-25}"
CLI_TIMEOUT="${CLI_TIMEOUT:-20}"
RETRY_BACKOFF="${RETRY_BACKOFF:-2}"
COOLDOWN="${COOLDOWN:-300}"
DEEP_COOLDOWN="${DEEP_COOLDOWN:-900}"
REUSE_TTL="${REUSE_TTL:-86400}"
RATE_LIMIT_COOLDOWN="${RATE_LIMIT_COOLDOWN:-3600}"
V6_CHECKS="${V6_CHECKS:-3}"
WARP_MTU="${WARP_MTU:-1280}"
TRACE="${TRACE:-https://www.cloudflare.com/cdn-cgi/trace}"
TRACE_FALLBACK="${TRACE_FALLBACK:-1}"
TRACE_TIMEOUT="${TRACE_TIMEOUT:-6}"
NOTIFY="${NOTIFY:-1}"
FORCE="${FORCE:-0}"
FORCE_V6="${FORCE_V6:-1}"
QUIET="${QUIET:-0}"
KILL_SOCKETS="${KILL_SOCKETS:-${WARP_ROTATE_KILL_SOCKETS:-1}}"
AUTO_SUDOERS="${AUTO_SUDOERS:-1}"
KILL_ALL="${KILL_ALL:-${WARP_ROTATE_KILL_ALL:-0}}"
POST_ROTATE_CMD="${POST_ROTATE_CMD:-}"
# Ojo: no metas el valor por defecto dentro de "${VAR:-...}": bash 5.3 trata el
# apóstrofo de "today's" como comilla y el script entero deja de parsear.
DEFAULT_LIMIT_PATTERN="FreeUsageLimit|FreeTierError|Free usage exceeded|free usage limit|used today's free"
LIMIT_PATTERN="${LIMIT_PATTERN:-$DEFAULT_LIMIT_PATTERN}"

WARP_IF="${WARP_IF:-}"
REG_FILE="${WARP_REG_FILE:-/var/lib/cloudflare-warp/reg.json}"
NFT_TABLE="warpv4block"
NFT_FILE="${WARP_NFT_FILE:-/etc/nftables.d/warpv6.nft}"
UNIT_DIR="${WARP_UNIT_DIR:-/etc/systemd/system}"
NFT_UNIT="warpv6.service"
WATCHDOG_UNIT="warpv6-watchdog.service"
WATCHDOG_BIN="${WARP_WATCHDOG_BIN:-/usr/local/lib/warp-rotate/v6-watchdog.sh}"
DOWN_FLAG="${WARP_DOWN_FLAG:-/run/warpv6-down}"
STATE_DIR="${XDG_STATE_HOME:-$HOME/.local/state}/warp-rotate"
HISTORY="$STATE_DIR/history.log"
MARKER="$STATE_DIR/in-progress"
PREFIX_FILE="$STATE_DIR/used-prefixes"
LAST_FILE="$STATE_DIR/last-rotate"
RULE_SUM_FILE="$STATE_DIR/sudoers.sum"
RULE_OFF_FILE="$STATE_DIR/sudoers-off"
LOCKFILE="${XDG_RUNTIME_DIR:-/tmp}/warp-rotate.lock"
OPENCODE_LOG_DIR="${OPENCODE_LOG_DIR:-$HOME/.local/share/opencode/log}"
OPENCODE_PLUGIN_DIR="${OPENCODE_PLUGIN_DIR:-$HOME/.config/opencode/plugin}"
SUDOERS_FILE="${WARP_SUDOERS_FILE:-/etc/sudoers.d/warp-rotate}"

say() { [[ "$QUIET" == "1" ]] && return 0; printf '%s\n' "$*"; }
die() { printf 'error: %s\n' "$*" >&2; exit 1; }

w() { timeout "$CLI_TIMEOUT" warp-cli --accept-tos "$@"; }

# ¿Se puede ejecutar este comando con sudo sin contraseña? Pregunta por el
# comando concreto (sudo -l), así vale tanto con la contraseña en caché como
# con la regla limitada que instala --install-sudoers.
#
# Ojo: sudo -l puede responder sin contraseña aunque el comando sí la pida
# (con listpw=any basta cualquier entrada NOPASSWD, p. ej. la de asdcontrol), así
# que además se exige que el binario aparezca en una entrada NOPASSWD.
sudo_can() {
    [[ "$(id -u)" == "0" ]] && return 0
    sudo -n true 2>/dev/null && return 0
    sudo -n -l "$@" >/dev/null 2>&1 || return 1
    local bin want
    bin="$(command -v "$1" 2>/dev/null)" || return 1
    want="$bin${2:+ ${*:2}}"
    # Los argumentos con caracteres que sudoers escapa no se pueden comparar
    # tal cual: en ese caso basta con el binario.
    [[ "$want" == *[\\,:=\(\)\*\[]* ]] && want="$bin"
    sudo -n -l 2>/dev/null | grep -F 'NOPASSWD' | grep -qF -- "$want"
}

# Ejecuta con privilegios. Nunca repite el comando: si sudo ya está
# autorizado lo usa sin preguntar; si no, solo pregunta cuando hay terminal.
sudo_run() {
    [[ "$(id -u)" == "0" ]] && { "$@"; return $?; }
    # Con terminal, sudo solo pregunta si de verdad hace falta.
    [[ -t 0 ]] && { sudo "$@"; return $?; }
    sudo_can "$@" || return 1
    sudo -n "$@"
}

valid_ip6() { [[ "${1:-}" == *:* ]] && [[ "${1:-}" =~ ^[0-9a-fA-F:.]+$ ]]; }

log_event() {
    mkdir -p "$STATE_DIR" 2>/dev/null || true
    local size
    size="$(stat -c%s "$HISTORY" 2>/dev/null || echo 0)"
    if [[ "$size" =~ ^[0-9]+$ ]] && ((size > 1048576)); then
        mv -f "$HISTORY" "$HISTORY.1" 2>/dev/null || true
    fi
    printf '[%s] %s %s\n' "$(date '+%F %T')" "$1" "${2:-}" >>"$HISTORY" 2>/dev/null || true
}

notify_failure() {
    [[ "$NOTIFY" == "1" ]] || return 0
    command -v notify-send >/dev/null 2>&1 || return 0
    notify-send -a warp-rotate "warp-rotate" "${1:-no se pudo rotar}" >/dev/null 2>&1 || true
}

usage() {
    awk 'NR == 1 { next } /^#/ { sub(/^# ?/, ""); print; next } { exit }' "$0"
    exit 0
}

# ------------------------------------------------------------- argumentos

MODE="rotate"
IF_LIMITED=0
ARGS=("$@")
for a in "$@"; do
    case "$a" in
        --status) MODE="status" ;;
        --off) MODE="off" ;;
        --force) FORCE=1 ;;
        --v4) FORCE_V6=0 ;;
        --if-limited) IF_LIMITED=1 ;;
        --install-sudoers) MODE="install-sudoers" ;;
        --remove-sudoers) MODE="remove-sudoers" ;;
        --quiet | -q) QUIET=1 ;;
        -h | --help) usage ;;
        *) die "opción desconocida: $a (usa --help)" ;;
    esac
done

# Los ajustes numéricos se validan antes de usarlos: en bash, un valor raro
# dentro de (( )) da errores crípticos o incluso ejecuta código.
validate_config() {
    local v val
    for v in TRIES KEY_TRIES TIMEOUT CLI_TIMEOUT TRACE_TIMEOUT V6_CHECKS WARP_MTU; do
        val="${!v}"
        [[ "$val" =~ ^[0-9]+$ ]] && ((10#$val > 0)) || die "$v debe ser un entero mayor que 0 (vale '$val')"
        printf -v "$v" '%d' "$((10#$val))"
    done
    for v in WAIT RETRY_BACKOFF COOLDOWN DEEP_COOLDOWN REUSE_TTL RATE_LIMIT_COOLDOWN; do
        val="${!v}"
        [[ "$val" =~ ^[0-9]+$ ]] || die "$v debe ser un entero mayor o igual que 0 (vale '$val')"
        printf -v "$v" '%d' "$((10#$val))"
    done
    for v in NOTIFY FORCE FORCE_V6 QUIET TRACE_FALLBACK KILL_SOCKETS KILL_ALL AUTO_SUDOERS; do
        [[ "${!v}" == "0" || "${!v}" == "1" ]] || die "$v debe ser 0 o 1 (vale '${!v}')"
    done
    ((WARP_MTU >= 1280 && WARP_MTU <= 1500)) || die "WARP_MTU debe estar entre 1280 y 1500 (vale '$WARP_MTU')"
    [[ "$WARP_IF" =~ ^[A-Za-z0-9_.-]*$ ]] || die "WARP_IF debe ser un nombre de interfaz válido (vale '$WARP_IF')"
}
validate_config

if [[ "$FORCE_V6" == "1" ]]; then EGRESS_FAMILY=6; else EGRESS_FAMILY=4; fi

# ------------------------------------------------------------------ arranque

LEFT_DISCONNECTED=0
MARKER_DIRTY=0
cleanup() {
    local rc=$?
    trap - EXIT
    if [[ "$LEFT_DISCONNECTED" == "1" ]]; then
        say "reconectando WARP antes de salir..."
        w connect >/dev/null 2>&1 || true
    fi
    [[ "$MARKER_DIRTY" == "1" ]] && rm -f "$MARKER" 2>/dev/null
    # Si nos abrimos en una terminal propia, no la cierres sin dejar leer.
    if [[ "${WARP_ROTATE_IN_TERM:-0}" == "1" && -t 0 ]]; then
        read -r -p "Pulsa Enter para cerrar..." _ || true
    fi
    exit "$rc"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

need_arch() {
    [[ -f /etc/arch-release ]] || die "esto es para Arch/Omarchy"
    command -v pacman >/dev/null 2>&1 || die "no encuentro pacman"
    command -v sudo >/dev/null 2>&1 || die "no encuentro sudo"
    [[ $EUID -ne 0 ]] || die "ejecútalo como tu usuario, no como root"
}

detect_iface() {
    [[ -n "$WARP_IF" ]] && return 0
    WARP_IF="$(ip -o link show 2>/dev/null | awk -F': ' 'tolower($2) ~ /cloudflarewarp/ {print $2; exit}')" || true
    [[ -n "$WARP_IF" ]] || WARP_IF="CloudflareWARP"
}

acquire_lock() {
    command -v flock >/dev/null 2>&1 || return 0
    mkdir -p "$(dirname "$LOCKFILE")" 2>/dev/null || true
    exec 9>"$LOCKFILE" || return 0
    flock -n 9 || die "ya hay otra instancia en marcha"
}

# Lanzado desde un atajo de teclado (sin terminal) se abre en una, para poder
# escribir la contraseña de sudo y ver el resultado.
want_terminal_reexec() {
    [[ -t 0 && -t 1 ]] && return 1
    [[ -z "${WAYLAND_DISPLAY:-}${DISPLAY:-}" ]] && return 1
    [[ "${WARP_ROTATE_NO_TTY:-0}" == "1" ]] && return 1
    [[ "$MODE" == "status" || "$QUIET" == "1" ]] && return 1
    return 0
}

if want_terminal_reexec; then
    self="$(readlink -f "$0")"
    for term in foot alacritty ghostty kitty xterm; do
        command -v "$term" >/dev/null 2>&1 || continue
        if [[ "$term" == "kitty" ]]; then
            exec kitty env WARP_ROTATE_IN_TERM=1 bash "$self" "${ARGS[@]}"
        fi
        exec "$term" -e env WARP_ROTATE_IN_TERM=1 bash "$self" "${ARGS[@]}"
    done
    die "no encontré un emulador de terminal"
fi

# ------------------------------------------------------------ instalación

ensure_packages() {
    command -v curl >/dev/null 2>&1 || sudo pacman -S --needed --noconfirm curl || die "no pude instalar curl"
    if [[ "$FORCE_V6" == "1" ]]; then
        command -v nft >/dev/null 2>&1 || sudo pacman -S --needed --noconfirm nftables || die "no pude instalar nftables"
    fi
    command -v warp-cli >/dev/null 2>&1 && return 0
    say "instalando Cloudflare WARP..."
    if ! command -v git >/dev/null 2>&1 || ! command -v makepkg >/dev/null 2>&1; then
        sudo pacman -S --needed --noconfirm base-devel git || die "no pude instalar base-devel/git"
    fi
    if command -v yay >/dev/null 2>&1; then
        yay -S --needed --noconfirm --answerclean None --answerdiff None cloudflare-warp-bin || die "yay no pudo instalar WARP"
    elif command -v paru >/dev/null 2>&1; then
        paru -S --needed --noconfirm cloudflare-warp-bin || die "paru no pudo instalar WARP"
    else
        local tmp; tmp="$(mktemp -d)"
        git clone --depth=1 https://aur.archlinux.org/yay-bin.git "$tmp/yay-bin" || die "no pude clonar yay-bin"
        (cd "$tmp/yay-bin" && makepkg -si --noconfirm) || die "no pude instalar yay-bin"
        rm -rf "$tmp"
        yay -S --needed --noconfirm --answerclean None --answerdiff None cloudflare-warp-bin || die "yay no pudo instalar WARP"
    fi
    command -v warp-cli >/dev/null 2>&1 || die "no encuentro warp-cli tras instalar"
}

wait_service() {
    local i
    for ((i = 0; i < 15; i++)); do
        systemctl is-active --quiet warp-svc 2>/dev/null && return 0
        sleep 1
    done
    return 1
}

ensure_service() {
    if ! systemctl is-active --quiet warp-svc 2>/dev/null; then
        say "arrancando warp-svc..."
        sudo_run systemctl start warp-svc || die "no pude arrancar warp-svc (hace falta sudo)"
    fi
    wait_service || die "warp-svc no arranca: sudo systemctl status warp-svc"
}

ensure_registration() {
    local out i
    # Recién arrancado, warp-svc tarda unos segundos en abrir su socket.
    for ((i = 0; i < 15; i++)); do
        out="$(w registration show 2>&1 || true)"
        grep -qiE 'unable to connect|daemon' <<<"$out" || break
        sleep 1
    done
    grep -qiE 'unable to connect|daemon' <<<"$out" && die "no puedo hablar con warp-svc"
    if grep -qiE 'missing|not registered|no registration|terms of service|accept-tos' <<<"$out"; then
        say "registrando el dispositivo..."
        w registration new >/dev/null 2>&1 || die "no pude registrar el dispositivo en WARP"
    fi
}

# ------------------------------------------------- bloqueo IPv4 (nftables)

nft_content() {
    cat <<NFT
table ip $NFT_TABLE {
  chain out {
    type filter hook output priority 0; policy accept;
    meta l4proto { tcp, udp } th dport 53 accept
    oifname "$WARP_IF" reject
  }
}
NFT
}

nft_unit_content() {
    cat <<UNIT
[Unit]
Description=Reject IPv4 egress on the WARP tunnel (force IPv6)
After=nftables.service network-pre.target
Before=network.target

[Service]
Type=oneshot
RemainAfterExit=yes
ExecStartPre=/bin/sh -c '/usr/bin/nft list table ip $NFT_TABLE >/dev/null 2>&1 && /usr/bin/nft delete table ip $NFT_TABLE || true'
ExecStart=/usr/bin/nft -f $NFT_FILE
ExecStop=/bin/sh -c '/usr/bin/nft list table ip $NFT_TABLE >/dev/null 2>&1 && /usr/bin/nft delete table ip $NFT_TABLE || true'

[Install]
WantedBy=multi-user.target
UNIT
}

# El watchdog decide por el estado real (tabla cargada o no, marca en /run),
# no por variables internas: así no se queda desfasado si el script vuelve a
# poner el bloqueo por su cuenta.
watchdog_content() {
    cat <<WD
#!/usr/bin/env bash
# Generado por warp-rotate: retira el bloqueo IPv4 del túnel si se cae el
# IPv6 (para no dejarte sin red) y lo vuelve a poner cuando vuelve.
set -u
TABLE=$(printf '%q' "$NFT_TABLE")
FILE=$(printf '%q' "$NFT_FILE")
FLAG=$(printf '%q' "$DOWN_FLAG")
INTERVAL="\${WD_INTERVAL:-20}"
ITERATIONS="\${WD_ITERATIONS:-0}"

v6_up() {
    local u
    for u in https://www.cloudflare.com/cdn-cgi/trace 'https://[2606:4700:4700::1111]/cdn-cgi/trace'; do
        curl -6 -fs --connect-timeout 4 --max-time 6 -o /dev/null "\$u" && return 0
    done
    return 1
}
has_table() { nft list table ip "\$TABLE" >/dev/null 2>&1; }

fails=0
n=0
while :; do
    if v6_up; then
        fails=0
        if [[ -e "\$FLAG" ]] && { has_table || nft -f "\$FILE" >/dev/null 2>&1; }; then
            rm -f "\$FLAG"
            logger -t warp-rotate "v6 recuperado: bloqueo v4 reaplicado" 2>/dev/null || true
        fi
    else
        fails=\$((fails + 1))
        if ((fails >= 3)) && has_table && nft delete table ip "\$TABLE" >/dev/null 2>&1; then
            touch "\$FLAG"
            logger -t warp-rotate "v6 caído: bloqueo v4 retirado" 2>/dev/null || true
        fi
    fi
    n=\$((n + 1))
    if ((ITERATIONS > 0 && n >= ITERATIONS)); then exit 0; fi
    sleep "\$INTERVAL"
done
WD
}

watchdog_unit_content() {
    cat <<UNIT
[Unit]
Description=Watchdog: retira el bloqueo IPv4 si el tunel pierde IPv6
After=warp-svc.service
StartLimitIntervalSec=0

[Service]
Type=simple
ExecStart=$WATCHDOG_BIN
Restart=always
RestartSec=10

[Install]
WantedBy=multi-user.target
UNIT
}

same_content() { [[ -f "$1" ]] && [[ "$(cat "$1" 2>/dev/null)" == "$2" ]]; }

# Escribe un archivo del sistema solo si su contenido cambia.
put_file() {
    local path="$1" mode="$2" content="$3" tmp rc=0
    same_content "$path" "$content" && return 0
    PUT_CHANGED=1
    tmp="$(mktemp)"
    printf '%s\n' "$content" >"$tmp"
    if sudo_run mkdir -p "$(dirname "$path")" && sudo_run install -m "$mode" "$tmp" "$path"; then rc=0; else rc=1; fi
    rm -f "$tmp"
    return "$rc"
}

# nft list necesita root: como usuario siempre "falla" aunque la tabla exista.
# 0 = existe, 1 = no existe, 2 = no se puede saber (sin sudo sin contraseña).
nft_table_state() {
    command -v nft >/dev/null 2>&1 || return 1
    nft list table ip "$NFT_TABLE" >/dev/null 2>&1 && return 0
    [[ "$(id -u)" == "0" ]] && return 1
    if sudo_can nft list table ip "$NFT_TABLE"; then
        sudo -n nft list table ip "$NFT_TABLE" >/dev/null 2>&1 && return 0
        return 1
    fi
    return 2
}

unit_up() { systemctl is-enabled --quiet "$1" 2>/dev/null && systemctl is-active --quiet "$1" 2>/dev/null; }

policy_files_ok() {
    same_content "$NFT_FILE" "$(nft_content)" || return 1
    same_content "$UNIT_DIR/$NFT_UNIT" "$(nft_unit_content)" || return 1
    same_content "$WATCHDOG_BIN" "$(watchdog_content)" || return 1
    same_content "$UNIT_DIR/$WATCHDOG_UNIT" "$(watchdog_unit_content)" || return 1
}

policy_ok() {
    policy_files_ok || return 1
    unit_up "$NFT_UNIT" || return 1
    unit_up "$WATCHDOG_UNIT" || return 1
    # Solo se llama con el IPv6 funcionando: si el watchdog retiró el bloqueo,
    # hay que volver a ponerlo ya.
    [[ -e "$DOWN_FLAG" ]] && return 1
    local st=0
    nft_table_state || st=$?
    ((st != 1))
}

policy_present() {
    [[ -e "$NFT_FILE" || -e "$UNIT_DIR/$NFT_UNIT" || -e "$UNIT_DIR/$WATCHDOG_UNIT" ]] && return 0
    local st=0
    nft_table_state || st=$?
    ((st == 0))
}

ensure_policy() {
    command -v nft >/dev/null 2>&1 || { say "aviso: falta nft; no puedo forzar IPv6"; return 1; }
    detect_iface
    policy_ok && return 0
    say "aplicando el bloqueo IPv4 del túnel (fuerza IPv6)..."
    PUT_CHANGED=0
    put_file "$NFT_FILE" 644 "$(nft_content)" || { say "aviso: no pude escribir $NFT_FILE (¿sudo?)"; return 1; }
    put_file "$UNIT_DIR/$NFT_UNIT" 644 "$(nft_unit_content)" || { say "aviso: no pude instalar $NFT_UNIT"; return 1; }
    put_file "$WATCHDOG_BIN" 755 "$(watchdog_content)" || { say "aviso: no pude instalar el watchdog"; return 1; }
    put_file "$UNIT_DIR/$WATCHDOG_UNIT" 644 "$(watchdog_unit_content)" || { say "aviso: no pude instalar $WATCHDOG_UNIT"; return 1; }
    # Solo hace falta (y solo pide permisos) si algo cambió de verdad: con la
    # regla sudo sin contraseña, reload y enable no están permitidos.
    ((PUT_CHANGED)) && { sudo_run systemctl daemon-reload >/dev/null 2>&1 || true; }
    if ! systemctl is-enabled --quiet "$NFT_UNIT" 2>/dev/null || ! systemctl is-enabled --quiet "$WATCHDOG_UNIT" 2>/dev/null; then
        sudo_run systemctl enable "$NFT_UNIT" "$WATCHDOG_UNIT" >/dev/null 2>&1 || say "aviso: no pude habilitar las unidades"
    fi
    if ! sudo_run systemctl restart "$NFT_UNIT" >/dev/null 2>&1; then
        say "aviso: no pude cargar la regla nftables"
        return 1
    fi
    sudo_run rm -f "$DOWN_FLAG" >/dev/null 2>&1 || true
    sudo_run systemctl restart "$WATCHDOG_UNIT" >/dev/null 2>&1 || say "aviso: no pude arrancar el watchdog"
    return 0
}

remove_policy() {
    policy_present || [[ -e "$DOWN_FLAG" ]] || return 0
    sudo_run systemctl disable --now "$WATCHDOG_UNIT" >/dev/null 2>&1 || true
    sudo_run systemctl disable --now "$NFT_UNIT" >/dev/null 2>&1 || true
    sudo_run nft delete table ip "$NFT_TABLE" >/dev/null 2>&1 || true
    sudo_run rm -f "$DOWN_FLAG" >/dev/null 2>&1 || true
    return 0
}

install_plugin() {
    [[ -d "$OPENCODE_PLUGIN_DIR" ]] || return 0
    # Respeta que el usuario lo haya desactivado renombrándolo a .disabled.
    [[ -e "$OPENCODE_PLUGIN_DIR/warp-rotate.ts.disabled" ]] && return 0
    local self target content
    self="$(readlink -f "$0")"
    target="$OPENCODE_PLUGIN_DIR/warp-rotate.ts"
    content="$(cat <<PLUG
// Generado por warp-rotate. Al quedar la sesión inactiva, rota solo si el log
// muestra el error de cuota posterior a la última rotación.
// Renombra este archivo a warp-rotate.ts.disabled para desactivarlo.
const BIN = process.env.WARP_ROTATE_BIN ?? ${self@Q}
let last = 0

export const WarpRotatePlugin = async ({ \$ }) => {
  return {
    event: async ({ event }) => {
      if (event.type !== "session.idle") return
      const now = Date.now()
      if (now - last < 60000) return
      last = now
      try {
        await \$\`\${BIN} --quiet --force --if-limited\`.quiet()
      } catch {}
    },
  }
}
PLUG
)"
    same_content "$target" "$content" && return 0
    printf '%s\n' "$content" >"$target"
}

# ------------------------------------------------------------- sudoers

# Escapa un argumento para sudoers (",", ":", "=" y "\\" son especiales).
sudoers_arg() { sed 's/[\\,:=]/\\&/g' <<<"$*"; }

# Regla que deja ejecutar sin contraseña SOLO los comandos exactos que usa una
# rotación. No incluye escribir archivos en /etc (instalar o actualizar el
# bloqueo): eso equivale a root completo y sigue pidiendo contraseña.
sudoers_cmds() {
    SUDOERS_CMDS=(
        "/usr/bin/systemctl start warp-svc"
        "/usr/bin/systemctl restart warp-svc"
        "/usr/bin/systemctl stop warp-svc"
        "/usr/bin/systemctl restart $NFT_UNIT"
        "/usr/bin/systemctl restart $WATCHDOG_UNIT"
        "/usr/bin/systemctl enable $NFT_UNIT $WATCHDOG_UNIT"
        "/usr/bin/systemctl disable --now $NFT_UNIT"
        "/usr/bin/systemctl disable --now $WATCHDOG_UNIT"
        "/usr/bin/nft list table ip $NFT_TABLE"
        "/usr/bin/nft delete table ip $NFT_TABLE"
        "/usr/bin/rm -f $DOWN_FLAG"
        "/usr/bin/ip link set dev $WARP_IF mtu $WARP_MTU"
        "/usr/bin/ss -K -t state established ( dport = :443 )"
        "/usr/bin/ss -K -t ( sport = :[0-9]* )"
        "/usr/bin/cp -a $REG_FILE $STATE_DIR/reg.json.bak"
    )
}

sudoers_content() {
    local user cmds=() c
    user="$(id -un)"
    sudoers_cmds
    cmds=("${SUDOERS_CMDS[@]}")
    printf '# Generado por omarchy-rotate --install-sudoers. Deja a %s ejecutar sin\n' "$user"
    printf '# contraseña solo los comandos que usa omarchy-rotate.sh al rotar.\n'
    printf '# Para quitarlo: omarchy-rotate.sh --remove-sudoers\n'
    printf 'Cmnd_Alias WARP_ROTATE = \\\n'
    local i n=${#cmds[@]}
    for ((i = 0; i < n; i++)); do
        c="$(sudoers_arg "${cmds[i]}")"
        if ((i < n - 1)); then printf '    %s, \\\n' "$c"; else printf '    %s\n' "$c"; fi
    done
    printf '%s ALL=(root) NOPASSWD: WARP_ROTATE\n' "$user"
}

rule_sum() { sudoers_content | md5sum | cut -d' ' -f1; }

# ¿Está instalada y al día la regla? Se mira en las entradas NOPASSWD que lista
# sudo -l, que no dependen de tener la contraseña en caché (así no hace falta
# olvidarla con sudo -k). Si sudo -l pide contraseña es que no hay ninguna
# entrada NOPASSWD, así que la regla tampoco está. Los comandos con caracteres
# que sudoers escapa (los de ss) no se comparan: basta con el resto para saber
# si la regla instalada es la de esta versión del script.
rule_works() {
    local c list
    [[ "$(id -u)" == "0" ]] && return 0
    list="$(sudo -n -l 2>/dev/null | grep -F 'NOPASSWD')" || return 1
    sudoers_cmds
    for c in "${SUDOERS_CMDS[@]}"; do
        [[ "$c" == *[\\,:=\(\)\*\[]* ]] && continue
        grep -qF -- "$c" <<<"$list" || return 1
    done
}

# Cada vez que se ejecuta en una terminal comprueba si la regla sudo está
# instalada y al día; si no, la instala al final (con la contraseña que ya se
# pidió). No se fía de un resultado guardado: si la regla desaparece o cambia la
# lista de comandos, se reinstala sola en la siguiente rotación.
NEED_RULE=0
check_rule() {
    [[ "$AUTO_SUDOERS" == "1" && "$(id -u)" != "0" && -t 0 ]] || return 0
    [[ -e "$RULE_OFF_FILE" ]] && return 0
    command -v visudo >/dev/null 2>&1 || return 0
    mkdir -p "$STATE_DIR" 2>/dev/null || true
    if rule_works; then
        rule_sum >"$RULE_SUM_FILE" 2>/dev/null || true
    else
        NEED_RULE=1
    fi
}

finish_rule() {
    ((NEED_RULE)) || return 0
    NEED_RULE=0
    say "dejando configurado sudo para que las próximas rotaciones no pidan contraseña..."
    (install_sudoers) || say "aviso: no pude instalar la regla; prueba: $0 --install-sudoers"
}

install_sudoers() {
    command -v visudo >/dev/null 2>&1 || die "no encuentro visudo"
    local tmp
    tmp="$(mktemp)"
    sudoers_content >"$tmp"
    if ! visudo -cqf "$tmp" >/dev/null 2>&1; then
        rm -f "$tmp"
        die "la regla generada no es válida; no instalo nada"
    fi
    say "instalando $SUDOERS_FILE (pide tu contraseña una vez):"
    if ! sudo install -m 0440 -o root -g root "$tmp" "$SUDOERS_FILE"; then
        rm -f "$tmp"
        die "no pude instalar la regla"
    fi
    rm -f "$tmp"
    # Si por lo que sea sudoers queda roto, se retira al momento para no
    # dejarte sin sudo.
    if ! sudo visudo -cq >/dev/null 2>&1; then
        sudo rm -f "$SUDOERS_FILE" || true
        die "sudoers no validaba con la regla; la he retirado"
    fi
    sudo -k 2>/dev/null || true
    if rule_works; then
        rule_sum >"$RULE_SUM_FILE" 2>/dev/null || true
        rm -f "$RULE_OFF_FILE" 2>/dev/null || true
        say "listo: omarchy-rotate ya no pide contraseña al rotar"
    else
        say "aviso: regla instalada pero sudo no la aplica; ¿falta '@includedir /etc/sudoers.d' en /etc/sudoers?"
    fi
}

# ------------------------------------------------------------------- red

# Justo tras conectar, la interfaz tarda un momento en aparecer o en tener su
# MTU definitivo: espera un poco antes de decidir que hay que cambiarlo (si no,
# pedía sudo sin necesidad a mitad de la rotación).
set_mtu() {
    detect_iface
    local i mtu=""
    for ((i = 0; i < 5; i++)); do
        mtu="$(cat "/sys/class/net/$WARP_IF/mtu" 2>/dev/null || true)"
        [[ "$mtu" == "$WARP_MTU" ]] && return 0
        sleep 1
    done
    [[ -n "$mtu" ]] || return 0
    sudo_run ip link set dev "$WARP_IF" mtu "$WARP_MTU" >/dev/null 2>&1 || true
}

# Pide la contraseña de sudo una sola vez, al principio, para que no se quede
# esperando a mitad de la rotación (y caduque) ni la pida varias veces.
sudo_prime() {
    [[ "$(id -u)" == "0" ]] && return 0
    sudo -n true 2>/dev/null && return 0
    # Con la regla de --install-sudoers no hace falta contraseña, salvo para
    # instalar o actualizar los archivos del bloqueo (eso no lo cubre la regla).
    if sudo_can nft list table ip "$NFT_TABLE"; then
        [[ "$MODE" == "off" || "$FORCE_V6" == "0" ]] && return 0
        policy_files_ok && return 0
    fi
    [[ -t 0 ]] || return 0
    say "omarchy-rotate necesita sudo (bloqueo IPv4, MTU y cortar conexiones viejas):"
    sudo -v || say "aviso: sin sudo; sigo con lo que se pueda hacer sin él"
}

# Devuelve el trace de Cloudflare por la familia pedida (4, 6 o vacío). Si el
# DNS falla, prueba con la IP literal de 1.1.1.1.
fetch_trace() {
    local fam="${1:-}" famopt=() urls=("$TRACE") url out
    [[ -n "$fam" ]] && famopt=("-$fam")
    if [[ "$TRACE_FALLBACK" == "1" ]]; then
        case "$fam" in
            4) urls+=("https://1.1.1.1/cdn-cgi/trace") ;;
            6) urls+=("https://[2606:4700:4700::1111]/cdn-cgi/trace") ;;
        esac
    fi
    for url in "${urls[@]}"; do
        out="$(curl "${famopt[@]}" -fsS --connect-timeout 4 --max-time "$TRACE_TIMEOUT" "$url?ts=$(date +%s%N)" 2>/dev/null || true)"
        if grep -q '^ip=' <<<"$out"; then
            printf '%s\n' "$out"
            return 0
        fi
    done
    return 0
}

trace_field() { sed -n "s/^$1=//p" <<<"${2:-}" | head -n1 | tr -d '\r'; }
egress_ip() { trace_field ip "$(fetch_trace "$EGRESS_FAMILY")"; }

# El IPv6 a veces tarda unos segundos en estar disponible tras conectar.
v6_ok() {
    local i
    for ((i = 1; i <= V6_CHECKS; i++)); do
        valid_ip6 "$(trace_field ip "$(fetch_trace 6)")" && return 0
        ((i < V6_CHECKS)) && sleep 2
    done
    return 1
}

warp_state() {
    local s
    s="$(w -j status 2>/dev/null | sed -n 's/.*"status"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' | head -n1)" || true
    [[ -n "$s" ]] || s="$(w status 2>/dev/null)" || true
    # El JSON devuelve "Connected"/"Disconnected" con mayúscula: normalizar
    # siempre, no solo en el fallback de texto.
    s="${s,,}"
    case "$s" in
        *disconnect*) echo disconnected ;;
        *connected*) echo connected ;;
        *) echo unknown ;; # connecting, sin daemon, etc.
    esac
}

wait_state() {
    local want="$1" limit="$2" i
    for ((i = 0; i < limit; i++)); do
        [[ "$(warp_state)" == "$want" ]] && return 0
        sleep 1
    done
    return 1
}

reconnect() {
    local out
    LEFT_DISCONNECTED=1
    w disconnect >/dev/null 2>&1 || true
    wait_state disconnected 10 || true
    if ! out="$(w connect 2>&1)"; then
        say "  connect falló: $(tr '\n' ' ' <<<"$out")"
        return 1
    fi
    if ! wait_state connected "$TIMEOUT"; then
        say "  no llegó a Connected en ${TIMEOUT}s"
        return 1
    fi
    set_mtu
    LEFT_DISCONNECTED=0
    return 0
}

restart_daemon() {
    sudo_run systemctl restart warp-svc >/dev/null 2>&1 || return 1
    wait_service
}

# Corta las conexiones abiertas para que las apps vuelvan a conectar con la IP
# nueva (si no, siguen con la sesión vieja).
kill_client_sockets() {
    [[ "$KILL_SOCKETS" == "1" ]] || return 0
    command -v ss >/dev/null 2>&1 || return 0
    local ports=() p
    while read -r p; do [[ "$p" =~ ^[0-9]+$ ]] && ports+=("$p"); done \
        < <(ss -tnp 2>/dev/null | awk '/opencode/ {n = split($4, a, ":"); print a[n]}' | sort -u)
    if ((${#ports[@]} == 0)); then
        if [[ "$KILL_ALL" == "1" ]]; then
            sudo_run ss -K -t state established '( dport = :443 )' >/dev/null 2>&1 || true
            say "  cortadas las conexiones HTTPS abiertas"
        fi
        return 0
    fi
    for p in "${ports[@]}"; do
        sudo_run ss -K -t "( sport = :$p )" >/dev/null 2>&1 || true
    done
    say "  cortados ${#ports[@]} sockets de opencode"
}

# --------------------------------------------------------------- memoria

prefix_of() { cut -d: -f1-4 <<<"${1:-}"; }

prefix_prune() {
    [[ -f "$PREFIX_FILE" ]] || return 0
    local cut; cut=$(($(date +%s) - REUSE_TTL))
    if awk -F'\t' -v c="$cut" '($1 + 0) >= c' "$PREFIX_FILE" >"$PREFIX_FILE.tmp" 2>/dev/null; then
        mv -f "$PREFIX_FILE.tmp" "$PREFIX_FILE" 2>/dev/null || true
    fi
    rm -f "$PREFIX_FILE.tmp" 2>/dev/null || true
}

prefix_seen() {
    local p; p="$(prefix_of "$1")"
    [[ -n "$p" ]] || return 1
    awk -F'\t' -v p="$p" '$2 == p { f = 1 } END { exit !f }' "$PREFIX_FILE" 2>/dev/null
}

prefix_record() {
    local p; p="$(prefix_of "$1")"
    [[ -n "$p" ]] || return 0
    mkdir -p "$STATE_DIR" 2>/dev/null || true
    printf '%s\t%s\n' "$(date +%s)" "$p" >>"$PREFIX_FILE" 2>/dev/null || true
}

last_rotate() {
    local last; last="$(cat "$LAST_FILE" 2>/dev/null || echo 0)"
    [[ "$last" =~ ^[0-9]+$ ]] || last=0
    echo "$last"
}

cooldown_ok() {
    [[ "$FORCE" == "1" ]] && return 0
    ((COOLDOWN > 0)) || return 0
    local last now
    last="$(last_rotate)"
    now="$(date +%s)"
    if ((now - last < COOLDOWN)); then
        say "ya rotaste hace poco; faltan $(((COOLDOWN - (now - last) + 59) / 60)) min (--force para saltar)"
        return 1
    fi
    return 0
}

# 0 = hay un error de cuota posterior a la última rotación, 1 = no lo hay
# (o es antiguo), 2 = no hay logs de opencode.
probe_limited() {
    local files=() f since
    for f in "$OPENCODE_LOG_DIR"/*.log; do [[ -f "$f" ]] && files+=("$f"); done
    ((${#files[@]})) || return 2
    since="$(date -u -d "@$(last_rotate)" +%Y-%m-%dT%H:%M:%S)"
    for f in "${files[@]}"; do
        tail -n 400 "$f" 2>/dev/null | awk -v s="$since" -v pat="$LIMIT_PATTERN" '
            tolower($0) ~ tolower(pat) {
                if (match($0, /timestamp=[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}/)) {
                    if (substr($0, RSTART + 10, 19) > s) f = 1
                } else f = 1
            }
            END { exit !f }' && return 0
    done
    return 1
}

# --------------------------------------------------------------- rotación

OLD_EG=""
LAST_EG=""
REUSED=0
LEVEL=0

reconnect_tries() {
    local tries="$1" i fails=0 out eg won
    for ((i = 1; i <= tries; i++)); do
        say "  intento $i/$tries"
        if reconnect; then
            sleep "$WAIT"
            out="$(fetch_trace "$EGRESS_FAMILY")"
            won="$(trace_field warp "$out")"
            eg="$(trace_field ip "$out")"
            if [[ "$won" != "on" && "$won" != "plus" ]] || [[ -z "$eg" ]]; then
                say "    el túnel aún no responde bien; reintento"
                fails=$((fails + 1))
            elif [[ "$EGRESS_FAMILY" == "6" ]] && ! valid_ip6 "$eg"; then
                say "    la salida aún no es IPv6; reintento"
                fails=$((fails + 1))
            elif [[ "$eg" == "$OLD_EG" ]]; then
                say "    misma IP que antes; reintento (normal)"
            elif prefix_seen "$eg"; then
                REUSED=1
                LAST_EG="$eg"
                say "    IP de un rango ya usado hoy ($(prefix_of "$eg")); busco otra (normal)"
            else
                REUSED=0
                LAST_EG="$eg"
                prefix_record "$eg"
                say "  egress nuevo: $eg"
                kill_client_sockets
                return 0
            fi
        else
            fails=$((fails + 1))
        fi
        if ((fails >= 2 && i < tries)); then
            say "    dos fallos; reinicio el daemon"
            if restart_daemon; then reconnect || true; fi
            fails=0
        fi
        if ((i < tries)); then sleep "$RETRY_BACKOFF"; fi
    done
    if ((REUSED)) && [[ -n "$LAST_EG" && "$LAST_EG" != "$OLD_EG" ]]; then
        say "  acepto el prefijo reutilizado $LAST_EG"
        prefix_record "$LAST_EG"
        kill_client_sockets
        return 0
    fi
    return 1
}

deep_ok() {
    local last until now
    last="$(cat "$STATE_DIR/last-deep" 2>/dev/null || echo 0)"
    [[ "$last" =~ ^[0-9]+$ ]] || last=0
    until="$(cat "$STATE_DIR/rate-limited-until" 2>/dev/null || echo 0)"
    [[ "$until" =~ ^[0-9]+$ ]] || until=0
    now="$(date +%s)"
    if ((now < until)); then
        say "  Cloudflare limitó los re-registros; espera $(((until - now + 59) / 60)) min"
        return 1
    fi
    if ((now - last < DEEP_COOLDOWN)); then
        say "  re-registro en enfriamiento; faltan $(((DEEP_COOLDOWN - (now - last) + 59) / 60)) min"
        return 1
    fi
    return 0
}

deep() {
    local reg out account license
    reg="$(w -j registration show 2>/dev/null || true)"
    account="$(sed -n 's/.*"type"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' <<<"$reg" | head -n1)"
    license="$(sed -n 's/.*"license"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' <<<"$reg" | head -n1)"
    if grep -q '"managed"[[:space:]]*:[[:space:]]*true' <<<"$reg"; then
        say "  dispositivo gestionado por una organización; no lo re-registro"
        return 1
    fi
    case "${account,,}" in
        team* | managed* | zero* | enterprise*)
            say "  cuenta $account; no re-registro"
            return 1
            ;;
    esac
    deep_ok || return 1
    mkdir -p "$STATE_DIR" 2>/dev/null || true
    say "  re-registrando..."
    if ! out="$(w registration new 2>&1)"; then
        if grep -qiE '429|rate[ -]?limit|too many' <<<"$out"; then
            echo $(($(date +%s) + RATE_LIMIT_COOLDOWN)) >"$STATE_DIR/rate-limited-until"
            say "  re-registros limitados por Cloudflare"
            return 1
        fi
        if ! grep -qiE 'old registration|already registered|still around' <<<"$out"; then
            say "  no pude registrar: $(tr '\n' ' ' <<<"$out")"
            return 1
        fi
        sudo_run cp -a "$REG_FILE" "$STATE_DIR/reg.json.bak" >/dev/null 2>&1 || true
        if ! w registration delete >/dev/null 2>&1; then
            restart_daemon || true
            w registration delete >/dev/null 2>&1 || { say "  no pude borrar el registro viejo"; return 1; }
        fi
        if ! out="$(w registration new 2>&1)"; then
            say "  el registro nuevo falló; restauro el anterior"
            if grep -qiE '429|rate[ -]?limit|too many' <<<"$out"; then
                echo $(($(date +%s) + RATE_LIMIT_COOLDOWN)) >"$STATE_DIR/rate-limited-until"
            fi
            if [[ -f "$STATE_DIR/reg.json.bak" ]]; then
                sudo_run systemctl stop warp-svc >/dev/null 2>&1 || true
                sudo_run cp -a "$STATE_DIR/reg.json.bak" "$REG_FILE" >/dev/null 2>&1 || true
                sudo_run systemctl start warp-svc >/dev/null 2>&1 || true
                wait_service || true
            fi
            return 1
        fi
    fi
    date +%s >"$STATE_DIR/last-deep" 2>/dev/null || true
    if [[ -n "$license" ]]; then
        w registration license "$license" >/dev/null 2>&1 || say "  aviso: no pude reaplicar la licencia"
    fi
    w mode warp >/dev/null 2>&1 || true
    return 0
}

rotate() {
    mkdir -p "$STATE_DIR" 2>/dev/null || true
    printf '%s\t%s\n' "$(date +%s)" "$$" >"$MARKER" 2>/dev/null || true
    MARKER_DIRTY=1
    prefix_prune

    OLD_EG="$(egress_ip)"
    if [[ -z "$OLD_EG" ]]; then
        say "no hay salida a internet por IPv$EGRESS_FAMILY; comprueba la conexión"
        return 1
    fi
    prefix_record "$OLD_EG"
    say "egress actual: $OLD_EG"

    if reconnect_tries "$TRIES"; then LEVEL=1; return 0; fi

    say "rotando claves del túnel..."
    if w tunnel rotate-keys >/dev/null 2>&1; then
        reconnect || true
        if reconnect_tries "$KEY_TRIES"; then LEVEL=2; return 0; fi
    else
        say "  rotate-keys falló"
    fi

    say "último recurso: re-registro"
    if deep; then
        reconnect || true
        if reconnect_tries "$TRIES"; then LEVEL=3; return 0; fi
    fi
    return 1
}

# ------------------------------------------------------------------ modos

need_arch

if [[ "$MODE" == "status" ]]; then
    detect_iface
    probe=0
    probe_limited || probe=$?
    if systemctl is-active --quiet warp-svc 2>/dev/null; then svc=activo; else svc=parado; fi
    st="$(warp_state)"
    case "$st" in connected) st=conectado ;; disconnected) st=desconectado ;; *) st=desconocido ;; esac
    eg4="$(trace_field ip "$(fetch_trace 4)")"
    eg6="$(trace_field ip "$(fetch_trace 6)")"
    bst=0
    nft_table_state || bst=$?
    case "$bst" in
        0) blq=activo ;;
        1) blq=ausente ;;
        *) if [[ -z "$eg4" && -n "$eg6" ]]; then blq="activo (deducido: v4 no sale)"; else blq="desconocido (sin sudo)"; fi ;;
    esac
    if unit_up "$WATCHDOG_UNIT"; then wd=activo; else wd=parado; fi
    if policy_present && ! same_content "$NFT_FILE" "$(nft_content)"; then blq="$blq, regla desactualizada"; fi
    say "servicio:     $svc"
    say "estado:       $st"
    say "bloqueo v4:   $blq"
    say "watchdog:     $wd"
    say "v6 caído:     $([[ -e "$DOWN_FLAG" ]] && echo "sí (bloqueo retirado)" || echo no)"
    say "mtu:          $(cat "/sys/class/net/$WARP_IF/mtu" 2>/dev/null || echo "?")"
    say "egress v6:    ${eg6:-ninguno}"
    say "egress v4:    ${eg4:-ninguno}"
    case "$probe" in
        0) say "cuota:        límite detectado después de la última rotación" ;;
        1) say "cuota:        sin límite pendiente" ;;
        *) say "cuota:        sin logs de opencode" ;;
    esac
    say "última ok:    $(grep -E '\] ok ' "$HISTORY" 2>/dev/null | tail -n1 || true)"
    say "último fallo: $(grep -E '\] fail' "$HISTORY" 2>/dev/null | tail -n1 || true)"
    exit 0
fi

acquire_lock
detect_iface

if [[ "$MODE" == "install-sudoers" ]]; then install_sudoers; exit 0; fi
if [[ "$MODE" == "remove-sudoers" ]]; then
    # /etc/sudoers.d solo lo puede leer root: hay que mirar con sudo.
    mkdir -p "$STATE_DIR" 2>/dev/null || true
    touch "$RULE_OFF_FILE" 2>/dev/null || true
    rm -f "$RULE_SUM_FILE" 2>/dev/null || true
    if ! sudo test -e "$SUDOERS_FILE"; then
        say "no hay regla instalada (no se volverá a instalar sola)"
        exit 0
    fi
    sudo rm -f "$SUDOERS_FILE" || die "no pude borrar $SUDOERS_FILE"
    say "regla borrada: omarchy-rotate vuelve a pedir contraseña (no se volverá a instalar sola)"
    exit 0
fi

if [[ "$MODE" == "off" ]]; then
    command -v warp-cli >/dev/null 2>&1 || die "WARP no está instalado"
    sudo_prime
    say "apagando WARP y retirando el bloqueo..."
    w disconnect >/dev/null 2>&1 || true
    remove_policy
    sudo_run systemctl stop warp-svc >/dev/null 2>&1 || say "aviso: no pude parar warp-svc"
    log_event "off" ""
    say "listo: WARP apagado y sin bloqueo"
    exit 0
fi

# --- rotate
if ((IF_LIMITED)); then
    lim=0
    probe_limited || lim=$?
    if ((lim != 0)); then
        say "sin límite de cuota pendiente; no roto"
        exit 0
    fi
    say "el log muestra el límite de cuota"
fi
cooldown_ok || exit 0

check_rule
sudo_prime
ensure_packages
ensure_service
ensure_registration
w mode warp >/dev/null 2>&1 || true
install_plugin || true

if [[ -f "$MARKER" ]]; then
    say "recuperando una rotación interrumpida..."
    rm -f "$MARKER"
fi
[[ "$(warp_state)" == "connected" ]] || reconnect || die "no pude conectar WARP"
set_mtu

if [[ "$FORCE_V6" == "1" ]]; then
    if v6_ok; then
        ensure_policy || say "aviso: sigo sin el bloqueo IPv4; las apps pueden salir por IPv4"
    else
        say "sin egress IPv6; sigo por IPv4"
        remove_policy
        FORCE_V6=0
        EGRESS_FAMILY=4
    fi
else
    remove_policy
fi

if ((!IF_LIMITED)) && probe_limited; then say "el log muestra el límite de cuota"; fi

if rotate; then
    rm -f "$MARKER"
    MARKER_DIRTY=0
    date +%s >"$LAST_FILE" 2>/dev/null || true
    log_event "ok nivel=$LEVEL" "eg=$OLD_EG->$LAST_EG"
    say "rotado (nivel $LEVEL): $OLD_EG -> $LAST_EG"
    if [[ -n "$POST_ROTATE_CMD" ]]; then
        eval "$POST_ROTATE_CMD" || say "aviso: POST_ROTATE_CMD falló"
    fi
    finish_rule
    exit 0
fi

log_event "fail" "eg=$OLD_EG"
notify_failure "no se pudo rotar; mira: $HISTORY"
say "no se pudo rotar; mira: $HISTORY"
finish_rule
exit 1
