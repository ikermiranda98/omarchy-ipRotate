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
#   omarchy-rotate.sh              prepara, comprueba y rota (pregunta por Chrome)
#   omarchy-rotate.sh --status     resumen y diagnóstico (no cambia nada)
#   omarchy-rotate.sh --off        apaga WARP y retira el bloqueo IPv4 (la
#                                  preferencia de Chrome se conserva)
#   omarchy-rotate.sh --force      ignora el enfriamiento entre rotaciones
#   omarchy-rotate.sh --v4         no bloquea IPv4 (si el v6 no te funciona)
#   omarchy-rotate.sh --if-limited solo rota si opencode registró el límite de
#                                  cuota después de la última rotación
#   omarchy-rotate.sh --exclude-chrome | --chrome-out
#                                  excluye Chrome de WARP/rotación en caliente y
#                                  sale sin rotar
#   omarchy-rotate.sh --include-chrome | --chrome-in
#                                  devuelve Chrome a WARP en caliente y sale sin
#                                  rotar
#   omarchy-rotate.sh --quiet      sin salida por pantalla
#   omarchy-rotate.sh --install-sudoers
#                                  permite rotar sin contraseña (solo los comandos
#                                  que usa el script); --remove-sudoers lo quita.
#                                  No hace falta: la primera vez que lo ejecutas
#                                  en una terminal se instala solo.
#
# En una terminal, cada ejecución de la rotación pregunta si excluir Chrome del
# túnel WARP, con el estado guardado como opción por defecto. Si cambias la
# respuesta, aplica el cambio en caliente (sin reconectar ni rotar WARP) y sale
# sin rotar. Con --quiet o sin terminal usa el estado guardado.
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

# Exclusión de Chrome: su lanzador lo mantiene en chromebypass.slice (bajo
# user@UID.service). La tabla nft chrome_bypass marca solo ese cgroup con el
# fwmark anti-loop de WARP, enmascara la salida por la interfaz normal y un
# servicio vigila que las reglas de permiso sigan en la tabla de WARP (que se
# regenera al conectar). Al quitarla, Chrome vuelve al túnel sin reconectar.
CHROME_SLICE="chromebypass.slice"
CHROME_SLICE_PATH="user.slice/user-$(id -u).slice/user@$(id -u).service/$CHROME_SLICE"
CHROME_NFT_TABLE="chrome_bypass"
CHROME_NFT_FILE="${WARP_CHROME_NFT_FILE:-/etc/nftables.d/chromebypass.nft}"
CHROME_BYPASS_UNIT="chromebypass.service"
CHROME_WATCH_UNIT="chromebypass-watch.service"
CHROME_WATCH_BIN="${WARP_CHROME_WATCH_BIN:-/usr/local/lib/warp-rotate/chromebypass-watch.sh}"
CHROME_WRAPPER="${WARP_CHROME_WRAPPER:-/usr/local/bin/chrome-warp-bypass}"
CHROME_REAL="/usr/bin/google-chrome-stable"
CHROME_MARK="0x100cf"
CHROME_STATE_FILE="$STATE_DIR/chrome-bypass"
CHROME_DESKTOP_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
CHROME_PREWARM_DROPIN="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/omarchy-browser-prewarm.service.d/10-chrome-warp-bypass.conf"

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
        --exclude-chrome | --chrome-out) MODE="chrome-on" ;;
        --include-chrome | --chrome-in) MODE="chrome-off" ;;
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
    meta mark $CHROME_MARK accept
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

# ------------------------------------------- exclusión de Chrome (cgroup + nft)

chrome_nft_content() {
    cat <<NFT
table inet $CHROME_NFT_TABLE {
  chain out {
    type route hook output priority -150; policy accept;
    socket cgroupv2 level 4 "$CHROME_SLICE_PATH" ct mark set $CHROME_MARK meta mark set $CHROME_MARK
  }
  chain post {
    type nat hook postrouting priority srcnat; policy accept;
    meta mark $CHROME_MARK ip saddr 172.16.0.2 masquerade
  }
}
NFT
}

chrome_watch_content() {
    cat <<'WATCH'
#!/usr/bin/env bash
# Generado por omarchy-rotate.sh. Mantiene las reglas de permiso de Chrome en
# la tabla nft de WARP, que warp-svc borra y vuelve a crear al conectar o
# recargar su firewall. Solo toca reglas con nuestros comentarios.
set -u
PATH=/usr/bin:/bin

NFT_TABLE="chrome_bypass"
WARP_TABLE="cloudflare-warp"
MARK="0x100cf"
OUT_COMMENT="chrome-bypass-output"
IN_COMMENT="chrome-bypass-input"

has_table() { /usr/bin/nft list table inet "$1" >/dev/null 2>&1; }

rule_handles() {
    local chain="$1" comment="$2"
    /usr/bin/nft -a list chain inet "$WARP_TABLE" "$chain" 2>/dev/null |
        /usr/bin/sed -n "s/.*comment \"$comment\" # handle \([0-9][0-9]*\).*/\1/p"
}

del_rule_set() {
    local chain="$1" comment="$2" h
    while IFS= read -r h; do
        [[ -n "$h" ]] || continue
        /usr/bin/nft delete rule inet "$WARP_TABLE" "$chain" handle "$h" 2>/dev/null || true
    done < <(rule_handles "$chain" "$comment")
}

del_rules() {
    has_table "$WARP_TABLE" || return 0
    del_rule_set output "$OUT_COMMENT"
    del_rule_set input "$IN_COMMENT"
}

ensure_one_rule() {
    local chain="$1" comment="$2"
    shift 2
    local -a handles=() h
    local i
    mapfile -t handles < <(rule_handles "$chain" "$comment")
    if ((${#handles[@]} == 0)); then
        /usr/bin/nft insert rule inet "$WARP_TABLE" "$chain" "$@" accept \
            comment "\"$comment\"" 2>/dev/null || true
        return 0
    fi
    for ((i = 1; i < ${#handles[@]}; i++)); do
        h="${handles[i]}"
        [[ -n "$h" ]] || continue
        /usr/bin/nft delete rule inet "$WARP_TABLE" "$chain" handle "$h" 2>/dev/null || true
    done
}

rules_ok() {
    local out
    out="$(/usr/bin/nft -a list table inet "$WARP_TABLE" 2>/dev/null)" || return 1
    [[ "$out" == *"comment \"$OUT_COMMENT\""* && "$out" == *"comment \"$IN_COMMENT\""* ]]
}

sync_rules() {
    if ! has_table "$NFT_TABLE"; then
        del_rules
        return 0
    fi
    rules_ok && return 0
    if ! has_table "$WARP_TABLE"; then
        del_rules
        return 0
    fi
    ensure_one_rule output "$OUT_COMMENT" meta mark "$MARK"
    ensure_one_rule input "$IN_COMMENT" ct mark "$MARK"
}

watch_loop() {
    while :; do
        sync_rules
        sleep 1
    done
}

case "${1:-watch}" in
    sync) sync_rules ;;
    cleanup) del_rules ;;
    watch) watch_loop ;;
    *) printf 'uso: %s [sync|cleanup|watch]\n' "$0" >&2; exit 2 ;;
esac
WATCH
}

chrome_nft_unit_content() {
    cat <<UNIT
[Unit]
Description=Exclude Chrome from WARP (route chromebypass.slice via main)
Wants=$CHROME_WATCH_UNIT
After=nftables.service network-pre.target
Before=network.target

[Service]
Type=oneshot
RemainAfterExit=yes
ExecStartPre=/bin/sh -c '/usr/bin/nft list table inet $CHROME_NFT_TABLE >/dev/null 2>&1 && /usr/bin/nft delete table inet $CHROME_NFT_TABLE || true'
ExecStart=/usr/bin/nft -f $CHROME_NFT_FILE
ExecStartPost=$CHROME_WATCH_BIN sync
ExecStop=/bin/sh -c '/usr/bin/nft list table inet $CHROME_NFT_TABLE >/dev/null 2>&1 && /usr/bin/nft delete table inet $CHROME_NFT_TABLE || true'
ExecStopPost=$CHROME_WATCH_BIN cleanup

[Install]
WantedBy=multi-user.target
UNIT
}

chrome_watch_unit_content() {
    cat <<UNIT
[Unit]
Description=Keep Chrome bypass allows in WARP nft table
PartOf=$CHROME_BYPASS_UNIT
After=$CHROME_BYPASS_UNIT

[Service]
Type=simple
ExecStart=$CHROME_WATCH_BIN watch
ExecStopPost=$CHROME_WATCH_BIN cleanup
Restart=always
RestartSec=2
UNIT
}

chrome_wrapper_content() {
    cat <<'WRAP'
#!/bin/sh
# Generado por omarchy-rotate.sh. Mantiene Chrome dentro de chromebypass.slice
# reservando el nombre de la scope que Chrome intenta crear al arrancar para
# que systemd no se lo lleve a app.slice. La exclusión se activa o desactiva
# solo con la tabla nft chrome_bypass; este lanzador no cambia.
exec /usr/bin/systemd-run --user --scope --quiet --collect \
  --slice=chromebypass.slice \
  --unit="app-com.google.Chrome-$$" \
  -- /usr/bin/google-chrome-stable "$@"
WRAP
}

chrome_prewarm_dropin_content() {
    cat <<DROPIN
[Service]
ExecStart=
ExecStart=$CHROME_WRAPPER --no-startup-window --keep-alive-for-test
DROPIN
}

chrome_desktop_content() {
    sed -E "s#^Exec=/usr/bin/google-chrome-stable( |\$)#Exec=$CHROME_WRAPPER\\1#" "$1"
}

write_user_file() {
    local path="$1" content="$2" tmp rc=0
    same_content "$path" "$content" && return 0
    mkdir -p "$(dirname "$path")" || return 1
    tmp="$(mktemp "${path}.XXXXXX")" || return 1
    printf '%s\n' "$content" >"$tmp" || rc=1
    if ((rc == 0)); then chmod 644 "$tmp" 2>/dev/null || rc=1; fi
    if ((rc == 0)); then mv -f "$tmp" "$path" 2>/dev/null || rc=1; fi
    if ((rc != 0)); then rm -f "$tmp"; return 1; fi
    USER_FILE_CHANGED=1
    return 0
}

USER_FILE_CHANGED=0
PUT_CHANGED=0
ensure_chrome_launcher() {
    [[ -x "$CHROME_REAL" ]] || return 0
    local ok=0 old_ufc="$USER_FILE_CHANGED" src name dst content dropin
    USER_FILE_CHANGED=0
    if ! same_content "$CHROME_WRAPPER" "$(chrome_wrapper_content)"; then
        if ! put_file "$CHROME_WRAPPER" 755 "$(chrome_wrapper_content)"; then
            say "aviso: no pude instalar el lanzador $CHROME_WRAPPER"
            ok=1
        fi
    fi
    for name in google-chrome.desktop com.google.Chrome.desktop; do
        src="/usr/share/applications/$name"
        [[ -f "$src" ]] || continue
        dst="$CHROME_DESKTOP_DIR/$name"
        if ! content="$(chrome_desktop_content "$src")"; then
            say "aviso: no pude leer $src"
            ok=1
            continue
        fi
        write_user_file "$dst" "$content" || { say "aviso: no pude escribir $dst"; ok=1; }
    done
    dropin="$(chrome_prewarm_dropin_content)"
    write_user_file "$CHROME_PREWARM_DROPIN" "$dropin" || { say "aviso: no pude escribir $CHROME_PREWARM_DROPIN"; ok=1; }
    if ((USER_FILE_CHANGED)); then
        systemctl --user daemon-reload >/dev/null 2>&1 || true
    fi
    USER_FILE_CHANGED="$old_ufc"
    return "$ok"
}

chrome_policy_files_ok() {
    same_content "$CHROME_NFT_FILE" "$(chrome_nft_content)" || return 1
    same_content "$UNIT_DIR/$CHROME_BYPASS_UNIT" "$(chrome_nft_unit_content)" || return 1
    same_content "$CHROME_WATCH_BIN" "$(chrome_watch_content)" || return 1
    same_content "$UNIT_DIR/$CHROME_WATCH_UNIT" "$(chrome_watch_unit_content)" || return 1
}

# Archivos del sistema que toca el lanzador de Chrome. Los .desktop y el
# drop-in de prewarm son del usuario y no necesitan sudo.
chrome_system_files_ok() {
    same_content "$CHROME_WRAPPER" "$(chrome_wrapper_content)" || return 1
    chrome_policy_files_ok || return 1
    if [[ -e "$NFT_FILE" || -e "$UNIT_DIR/$NFT_UNIT" ]]; then
        same_content "$NFT_FILE" "$(nft_content)" || return 1
        same_content "$UNIT_DIR/$NFT_UNIT" "$(nft_unit_content)" || return 1
    fi
}

# La regla del bloqueo IPv4 ya instalada deja pasar el mark de Chrome (si no,
# Chrome marcado hacia la interfaz normal quedaría rechazado por warpv4block).
ensure_v4block_chrome_accept() {
    [[ -e "$NFT_FILE" || -e "$UNIT_DIR/$NFT_UNIT" ]] || return 0
    local changed=0 old="$PUT_CHANGED"
    PUT_CHANGED=0
    if [[ ! -e "$NFT_FILE" ]] || ! same_content "$NFT_FILE" "$(nft_content)"; then
        put_file "$NFT_FILE" 644 "$(nft_content)" || { PUT_CHANGED="$old"; return 1; }
        changed=1
    fi
    if [[ ! -e "$UNIT_DIR/$NFT_UNIT" ]] || ! same_content "$UNIT_DIR/$NFT_UNIT" "$(nft_unit_content)"; then
        put_file "$UNIT_DIR/$NFT_UNIT" 644 "$(nft_unit_content)" || { PUT_CHANGED="$old"; return 1; }
        changed=1
    fi
    if ((changed)); then
        sudo_run systemctl daemon-reload >/dev/null 2>&1 || true
        if unit_up "$NFT_UNIT"; then
            sudo_run systemctl restart "$NFT_UNIT" >/dev/null 2>&1 || {
                PUT_CHANGED="$old"
                return 1
            }
        fi
    fi
    PUT_CHANGED="$old"
    return 0
}

CHROME_POLICY_CHANGED=0
ensure_chrome_policy_files() {
    CHROME_POLICY_CHANGED=0
    chrome_policy_files_ok && return 0
    CHROME_POLICY_CHANGED=1
    local old="$PUT_CHANGED"
    PUT_CHANGED=0
    if ! put_file "$CHROME_NFT_FILE" 644 "$(chrome_nft_content)"; then
        say "aviso: no pude escribir $CHROME_NFT_FILE"
        PUT_CHANGED="$old"
        return 1
    fi
    if ! put_file "$UNIT_DIR/$CHROME_BYPASS_UNIT" 644 "$(chrome_nft_unit_content)"; then
        say "aviso: no pude instalar $CHROME_BYPASS_UNIT"
        PUT_CHANGED="$old"
        return 1
    fi
    if ! put_file "$CHROME_WATCH_BIN" 755 "$(chrome_watch_content)"; then
        say "aviso: no pude instalar $CHROME_WATCH_BIN"
        PUT_CHANGED="$old"
        return 1
    fi
    if ! put_file "$UNIT_DIR/$CHROME_WATCH_UNIT" 644 "$(chrome_watch_unit_content)"; then
        say "aviso: no pude instalar $CHROME_WATCH_UNIT"
        PUT_CHANGED="$old"
        return 1
    fi
    if ((PUT_CHANGED)); then
        sudo_run systemctl daemon-reload >/dev/null 2>&1 || true
    fi
    PUT_CHANGED="$old"
    return 0
}

# 0 = tabla presente, 1 = ausente, 2 = desconocido (sin sudo).
nft_chrome_table_state() {
    command -v nft >/dev/null 2>&1 || return 1
    nft list table inet "$CHROME_NFT_TABLE" >/dev/null 2>&1 && return 0
    [[ "$(id -u)" == "0" ]] && return 1
    if sudo_can nft list table inet "$CHROME_NFT_TABLE"; then
        sudo -n nft list table inet "$CHROME_NFT_TABLE" >/dev/null 2>&1 && return 0
        return 1
    fi
    return 2
}

chrome_table_active() {
    local st=0
    nft_chrome_table_state || st=$?
    if ((st == 0)); then return 0; fi
    if ((st == 1)); then return 1; fi
    systemctl is-active --quiet "$CHROME_BYPASS_UNIT" 2>/dev/null
}

chrome_state_saved() {
    local s=""
    if [[ -r "$CHROME_STATE_FILE" ]]; then
        s="$(tr -d '[:space:]' <"$CHROME_STATE_FILE" 2>/dev/null || true)"
    fi
    if [[ "$s" == "on" || "$s" == "off" ]]; then
        printf '%s\n' "$s"
    else
        printf 'off\n'
    fi
}

chrome_state_save() {
    mkdir -p "$STATE_DIR" 2>/dev/null || true
    printf '%s\n' "$1" >"$CHROME_STATE_FILE" 2>/dev/null || true
}

chrome_desired_state() {
    if [[ -f "$CHROME_STATE_FILE" ]]; then
        chrome_state_saved
    elif chrome_table_active; then
        printf 'on\n'
    else
        printf 'off\n'
    fi
}

# Procesos del binario de Chrome (salvo crashpad) que no están en la slice.
chrome_pids_outside_slice() {
    local p exe cg
    for p in /proc/[0-9]*; do
        p="${p#/proc/}"
        exe="$(readlink "/proc/$p/exe" 2>/dev/null || true)"
        [[ "$exe" == /opt/google/chrome/chrome ]] || continue
        cg="$(sed -n 's/^0:://p' "/proc/$p/cgroup" 2>/dev/null || true)"
        [[ -n "$cg" ]] || continue
        [[ "$cg" == *"/$CHROME_SLICE/"* ]] && continue
        printf '%s\t%s\n' "$p" "$cg"
    done
}

chrome_network_pids() {
    local p cmd
    for p in /proc/[0-9]*; do
        p="${p#/proc/}"
        cmd="$(cat "/proc/$p/cmdline" 2>/dev/null | tr '\0' ' ' || true)"
        [[ "$cmd" == *"/opt/google/chrome/chrome "* ]] || continue
        [[ "$cmd" == *"--type=utility"* && "$cmd" == *"--utility-sub-type=network.mojom.NetworkService"* ]] || continue
        printf '%s\n' "$p"
    done
}

restart_chrome_network() {
    local pids=() p i alive
    mapfile -t pids < <(chrome_network_pids)
    ((${#pids[@]})) || return 0
    kill -TERM "${pids[@]}" 2>/dev/null || true
    for ((i = 0; i < 20; i++)); do
        alive=0
        for p in "${pids[@]}"; do kill -0 "$p" 2>/dev/null && alive=1; done
        ((alive == 0)) && return 0
        sleep 0.1
    done
    for p in "${pids[@]}"; do kill -KILL "$p" 2>/dev/null || true; done
    return 0
}

verify_chrome_slice() {
    local bad p cg
    bad="$(chrome_pids_outside_slice || true)"
    [[ -n "$bad" ]] || return 0
    say "aviso: hay procesos de Chrome fuera de $CHROME_SLICE:"
    while IFS=$'\t' read -r p cg; do
        [[ -n "$p" ]] || continue
        say "  pid $p en ${cg##*/}"
    done <<<"$bad"
    return 1
}

# Mueve Chrome ya abierto (scope app-com.google.Chrome-<pid> en app.slice) a
# una scope propia bajo chromebypass.slice, sin reconectar WARP. La scope
# quedaría viva con tail hasta que salga el proceso principal de Chrome.
CHROME_MIGRATED=0
migrate_existing_chrome() {
    [[ -x "$CHROME_REAL" ]] || return 0
    local p exe cg base cgprocs newcg newprocs unit pid i attempt moved
    local -A group_seen=() group_main=()
    for p in /proc/[0-9]*; do
        p="${p#/proc/}"
        exe="$(readlink "/proc/$p/exe" 2>/dev/null || true)"
        [[ "$exe" == /opt/google/chrome/chrome ]] || continue
        cg="$(sed -n 's/^0:://p' "/proc/$p/cgroup" 2>/dev/null || true)"
        [[ -n "$cg" ]] || continue
        [[ "$cg" == *"/$CHROME_SLICE/"* ]] && continue
        base="${cg##*/}"
        [[ "$base" =~ ^app-com\.google\.Chrome-([0-9]+)\.scope$ ]] || continue
        if [[ -z "${group_seen[$cg]:-}" ]]; then
            group_seen[$cg]=1
            group_main[$cg]="${BASH_REMATCH[1]}"
        fi
    done
    ((${#group_seen[@]})) || return 0
    for cg in "${!group_seen[@]}"; do
        pid="${group_main[$cg]}"
        [[ -r "/proc/$pid/cgroup" ]] || continue
        unit="chrome-bypass-${pid}-$$"
        systemd-run --user --scope --quiet --collect \
            --slice="$CHROME_SLICE" --unit="$unit" \
            -- /usr/bin/tail --pid="$pid" -f /dev/null 9>&- >/dev/null 2>&1 &
        newcg=""
        for ((i = 0; i < 30; i++)); do
            newcg="$(systemctl --user show "$unit.scope" -p ControlGroup --value 2>/dev/null || true)"
            [[ -n "$newcg" ]] && break
            sleep 0.1
        done
        if [[ -z "$newcg" ]]; then
            say "aviso: no pude crear scope para migrar Chrome (pid $pid)"
            systemctl --user reset-failed "$unit.scope" >/dev/null 2>&1 || true
            continue
        fi
        newprocs="/sys/fs/cgroup$newcg/cgroup.procs"
        if [[ ! -w "$newprocs" ]]; then
            say "aviso: no puedo migrar Chrome a $newcg"
            continue
        fi
        cgprocs="/sys/fs/cgroup$cg/cgroup.procs"
        moved=0
        for ((attempt = 0; attempt < 4; attempt++)); do
            [[ -r "$cgprocs" ]] || break
            local -a pids=()
            mapfile -t pids < <(cat "$cgprocs" 2>/dev/null || true)
            ((${#pids[@]})) || break
            if [[ -e "/proc/$pid" ]] && printf '%s\n' "$pid" >"$newprocs" 2>/dev/null; then
                moved=1
            fi
            for p in "${pids[@]}"; do
                [[ "$p" == "$pid" ]] && continue
                [[ -e "/proc/$p" ]] || continue
                if printf '%s\n' "$p" >"$newprocs" 2>/dev/null; then
                    moved=1
                fi
            done
            ((moved == 1)) || break
            sleep 0.1
        done
        if ((moved == 0)); then
            systemctl --user stop "$unit.scope" >/dev/null 2>&1 || true
            continue
        fi
        CHROME_MIGRATED=1
    done
    return 0
}

chrome_bypass_on() {
    [[ -x "$CHROME_REAL" ]] || { say "Chrome no está instalado ($CHROME_REAL); nada que excluir"; return 0; }
    command -v nft >/dev/null 2>&1 || { say "error: falta nftables; no puedo excluir Chrome"; return 1; }
    local was=0 need_apply=0 saved st=0
    saved="$(chrome_state_saved)"
    chrome_table_active && was=1 || true
    ensure_chrome_launcher || { say "error: no pude instalar el lanzador de Chrome"; return 1; }
    ensure_chrome_policy_files || return 1
    ensure_v4block_chrome_accept || { say "error: no pude actualizar el bloqueo IPv4 para Chrome"; return 1; }
    if ((was == 0 || CHROME_POLICY_CHANGED == 1)); then need_apply=1; fi
    systemctl is-enabled --quiet "$CHROME_BYPASS_UNIT" 2>/dev/null || need_apply=1
    systemctl is-active --quiet "$CHROME_BYPASS_UNIT" 2>/dev/null || need_apply=1
    systemctl is-active --quiet "$CHROME_WATCH_UNIT" 2>/dev/null || need_apply=1
    if ((need_apply)); then
        sudo_run systemctl enable "$CHROME_BYPASS_UNIT" >/dev/null 2>&1 || { say "error: no pude habilitar $CHROME_BYPASS_UNIT"; return 1; }
        sudo_run systemctl restart "$CHROME_BYPASS_UNIT" >/dev/null 2>&1 || { say "error: no pude cargar la tabla nft de Chrome"; return 1; }
    fi
    nft_chrome_table_state || st=$?
    if ((st == 1)); then say "error: la tabla nft $CHROME_NFT_TABLE no se cargó"; return 1; fi
    if ! systemctl is-active --quiet "$CHROME_BYPASS_UNIT" 2>/dev/null; then
        say "error: $CHROME_BYPASS_UNIT no quedó activo"
        return 1
    fi
    CHROME_MIGRATED=0
    migrate_existing_chrome
    if ((need_apply == 1 || CHROME_MIGRATED == 1)); then
        restart_chrome_network
        sleep 0.3
        if [[ -n "$(chrome_pids_outside_slice || true)" ]]; then
            migrate_existing_chrome
        fi
    fi
    if ! verify_chrome_slice; then
        if [[ "$saved" != "on" ]]; then
            chrome_state_save on
            log_event "chrome-bypass" "on"
        fi
        return 1
    fi
    if [[ "$saved" != "on" ]]; then
        chrome_state_save on
        log_event "chrome-bypass" "on"
    fi
    return 0
}

chrome_bypass_off() {
    local was=0 disabled=0 saved st=0
    saved="$(chrome_state_saved)"
    chrome_table_active && was=1 || true
    if systemctl is-active --quiet "$CHROME_BYPASS_UNIT" 2>/dev/null || systemctl is-enabled --quiet "$CHROME_BYPASS_UNIT" 2>/dev/null; then
        sudo_run systemctl disable --now "$CHROME_BYPASS_UNIT" >/dev/null 2>&1 || true
        disabled=1
    fi
    nft_chrome_table_state || st=$?
    if ((st == 0)); then
        sudo_run nft delete table inet "$CHROME_NFT_TABLE" >/dev/null 2>&1 || true
    fi
    if systemctl is-active --quiet "$CHROME_BYPASS_UNIT" 2>/dev/null ||
        systemctl is-enabled --quiet "$CHROME_BYPASS_UNIT" 2>/dev/null ||
        systemctl is-active --quiet "$CHROME_WATCH_UNIT" 2>/dev/null; then
        say "error: $CHROME_BYPASS_UNIT sigue activo o habilitado; no pude retirar la exclusión"
        return 1
    fi
    st=0
    nft_chrome_table_state || st=$?
    if ((st == 0)); then
        say "error: no pude retirar la tabla nft $CHROME_NFT_TABLE"
        return 1
    fi
    if ((was == 1 || disabled == 1)); then
        restart_chrome_network
        sleep 0.2
    fi
    if [[ "$saved" != "off" || "$was" == "1" || "$disabled" == "1" ]]; then
        chrome_state_save off
        log_event "chrome-bypass" "off"
    fi
    return 0
}

apply_chrome_state() {
    case "$1" in
        on) chrome_bypass_on ;;
        off) chrome_bypass_off ;;
        *) die "estado de exclusión de Chrome inválido: $1" ;;
    esac
}

# Pregunta en terminal si excluir Chrome. Deja la respuesta en CHROME_WANT.
# Devuelve 1 si se cancela (Ctrl+C / EOF), para no tocar nada.
chrome_ask_state() {
    local default="$1" rc=0 ans
    CHROME_WANT="$default"
    if command -v gum >/dev/null 2>&1; then
        local opts=(--affirmative "Sí" --negative "No")
        if [[ "$default" == "on" ]]; then opts+=(--default); else opts+=(--default=false); fi
        gum confirm "${opts[@]}" \
            "¿Excluir Chrome de WARP? (Sí = Chrome sale por la conexión normal, sin rotar su IP)" || rc=$?
        case "$rc" in
            0) CHROME_WANT="on" ;;
            1) CHROME_WANT="off" ;;
            *) return 1 ;;
        esac
        return 0
    fi
    while :; do
        if [[ "$default" == "on" ]]; then
            read -r -p "¿Excluir Chrome de WARP? [S/n] " ans || return 1
            ans="${ans:-s}"
        else
            read -r -p "¿Excluir Chrome de WARP? [s/N] " ans || return 1
            ans="${ans:-n}"
        fi
        case "${ans,,}" in
            s | si | sí | y | yes) CHROME_WANT="on"; return 0 ;;
            n | no) CHROME_WANT="off"; return 0 ;;
            *) printf 'Responde sí o no.\n' >&2 ;;
        esac
    done
}

CHROME_TOGGLE_ONLY=0
CHROME_WANT="off"
chrome_choose_state_for_run() {
    local effective
    CHROME_TOGGLE_ONLY=0
    effective="$(chrome_desired_state)"
    CHROME_WANT="$effective"
    [[ "$QUIET" != "1" && -t 0 ]] || return 0
    chrome_ask_state "$effective" || return 1
    if [[ "$CHROME_WANT" != "$effective" ]]; then
        CHROME_TOGGLE_ONLY=1
    fi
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
        "/usr/bin/systemctl enable $CHROME_BYPASS_UNIT"
        "/usr/bin/systemctl restart $CHROME_BYPASS_UNIT"
        "/usr/bin/systemctl disable --now $CHROME_BYPASS_UNIT"
        "/usr/bin/nft list table ip $NFT_TABLE"
        "/usr/bin/nft delete table ip $NFT_TABLE"
        "/usr/bin/nft list table inet $CHROME_NFT_TABLE"
        "/usr/bin/nft delete table inet $CHROME_NFT_TABLE"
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
    local want="${CHROME_WANT:-$(chrome_state_saved)}" need_files=0
    case "$MODE" in
        off | chrome-off)
            need_files=0
            ;;
        chrome-on)
            chrome_system_files_ok || need_files=1
            ;;
        rotate)
            if ((CHROME_TOGGLE_ONLY)); then
                if [[ "$want" == "on" ]]; then chrome_system_files_ok || need_files=1; fi
            else
                if [[ "$FORCE_V6" == "1" ]]; then policy_files_ok || need_files=1; fi
                if [[ "$want" == "on" ]]; then chrome_system_files_ok || need_files=1; fi
            fi
            ;;
        *) need_files=1 ;;
    esac
    # Con la regla de --install-sudoers no hace falta contraseña, salvo para
    # instalar o actualizar archivos del sistema o si la regla está desfasada.
    if ((NEED_RULE == 0 && need_files == 0)) && sudo_can nft list table ip "$NFT_TABLE"; then
        return 0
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
    cst=0
    nft_chrome_table_state || cst=$?
    case "$cst" in
        0) ctab=activo ;;
        1) ctab=ausente ;;
        *) ctab="desconocido (sin sudo)" ;;
    esac
    if systemctl is-enabled --quiet "$CHROME_BYPASS_UNIT" 2>/dev/null; then cunit=habilitado; else cunit=deshabilitado; fi
    if systemctl is-active --quiet "$CHROME_BYPASS_UNIT" 2>/dev/null; then cunit="$cunit/activo"; else cunit="$cunit/inactivo"; fi
    if systemctl is-active --quiet "$CHROME_WATCH_UNIT" 2>/dev/null; then cwatch=activo; else cwatch=parado; fi
    if [[ -x "$CHROME_WRAPPER" ]]; then cwrap=instalado; else cwrap=ausente; fi
    ch_out=0
    while IFS=$'\t' read -r cp ccg; do
        if [[ -n "$cp" ]]; then ch_out=$((ch_out + 1)); fi
    done < <(chrome_pids_outside_slice)
    say "servicio:     $svc"
    say "estado:       $st"
    say "bloqueo v4:   $blq"
    say "watchdog:     $wd"
    say "v6 caído:     $([[ -e "$DOWN_FLAG" ]] && echo "sí (bloqueo retirado)" || echo no)"
    say "chrome:       preferencia=$(chrome_state_saved), tabla=$ctab, unidad=$cunit, vigilancia=$cwatch, lanzador=$cwrap, fuera de slice=$ch_out"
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

if [[ "$MODE" == "chrome-on" || "$MODE" == "chrome-off" ]]; then
    if [[ "$MODE" == "chrome-on" ]]; then CHROME_WANT="on"; else CHROME_WANT="off"; fi
    check_rule
    sudo_prime
    ensure_packages
    apply_chrome_state "$CHROME_WANT" || die "no pude aplicar el cambio de exclusión de Chrome"
    finish_rule
    if [[ "$CHROME_WANT" == "on" ]]; then
        say "listo: Chrome excluido de WARP (sale por la conexión normal, sin rotar)"
    else
        say "listo: Chrome incluido en WARP (sin rotar)"
    fi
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
    say "listo: WARP apagado y sin bloqueo IPv4 (la preferencia de Chrome no cambia)"
    exit 0
fi

# --- rotate
if ! chrome_choose_state_for_run; then
    say "cancelado; no cambio nada"
    exit 130
fi
if ((CHROME_TOGGLE_ONLY)); then
    check_rule
    sudo_prime
    ensure_packages
    apply_chrome_state "$CHROME_WANT" || die "no pude aplicar el cambio de exclusión de Chrome"
    finish_rule
    if [[ "$CHROME_WANT" == "on" ]]; then
        say "listo: Chrome excluido de WARP (sin rotar)"
    else
        say "listo: Chrome incluido en WARP (sin rotar)"
    fi
    exit 0
fi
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
apply_chrome_state "$CHROME_WANT" || die "no pude aplicar el estado de exclusión de Chrome"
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
