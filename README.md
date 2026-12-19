# omarchy-rotate

Rotador de IP de salida de **Cloudflare WARP** para **Omarchy / Arch Linux**, con exclusión selectiva de **Google Chrome** en caliente.

WARP conserva el egress IPv4 del colo y cambia el IPv6 al reconectar. Este script bloquea IPv4 dentro del túnel con `nftables` para forzar IPv6, rota la IP y verifica el cambio real de egress. Si IPv6 no está disponible, cae solo a IPv4 para no dejar el equipo sin red.

## Características

- Rotación real de la IP IPv6 de WARP, comprobando la IP antes y después.
- Bloqueo IPv4 persistente en el túnel para forzar IPv6, con watchdog que lo retira si el túnel pierde IPv6.
- Enfriamiento entre rotaciones (`COOLDOWN`) y enfriamiento profundo entre re-registros.
- Diagnóstico con `--status`.
- Integración con **opencode**: plugin que ejecuta `--quiet --force --if-limited` cuando la sesión queda inactiva y el log muestra un límite de cuota.
- **Exclusión de Chrome** de WARP mediante `cgroup v2` + `nftables`, aplicable en caliente:
  - Chrome sale por la conexión normal (no por WARP).
  - El resto del sistema y opencode siguen saliendo por WARP IPv6.
  - Activar o desactivar la exclusión no reconecta ni rota WARP.
  - Un servicio vigía mantiene las reglas necesarias en la tabla `cloudflare-warp` aunque WARP reconecte o recree su tabla.
- Pregunta al rotar si excluir Chrome, con la última preferencia como opción por defecto.
- Regla de `sudoers` restringida a los comandos exactos que usa el script.

## Requisitos

- Arch Linux u Omarchy.
- `bash`, `systemd`, `nftables`, `curl`, `sudo` y Cloudflare WARP (`warp-cli` / `warp-svc`).
- Opcional: `gum` para el prompt de confirmación, `notify-send` para avisos de error.
- Opcional: Google Chrome para la exclusión de Chrome.

Ejecuta siempre el script como usuario normal, **nunca como root**. El script pide `sudo` solo para las operaciones que lo necesitan.

## Uso

```bash
# Rotación normal (en terminal pregunta por Chrome)
./omarchy-rotate.sh

# Estado y diagnóstico (no cambia nada)
./omarchy-rotate.sh --status

# Forzar rotación ignorando el enfriamiento
./omarchy-rotate.sh --force

# Rotar solo si opencode registró límite de cuota
./omarchy-rotate.sh --if-limited

# No bloquear IPv4 en el túnel
./omarchy-rotate.sh --v4

# Apagar WARP y retirar el bloqueo IPv4 (la preferencia de Chrome se conserva)
./omarchy-rotate.sh --off

# Sin salida ni preguntas: usa la preferencia guardada
./omarchy-rotate.sh --quiet
```

### Chrome

```bash
# Excluir Chrome de WARP en caliente (sin rotar)
./omarchy-rotate.sh --chrome-out
./omarchy-rotate.sh --exclude-chrome   # alias

# Incluir Chrome en WARP en caliente (sin rotar)
./omarchy-rotate.sh --chrome-in
./omarchy-rotate.sh --include-chrome   # alias

# Excluir Chrome y luego rotar WARP
./omarchy-rotate.sh --chrome-out
./omarchy-rotate.sh --force

# Incluir Chrome y luego rotar WARP
./omarchy-rotate.sh --chrome-in
./omarchy-rotate.sh --force
```

Estados:

- `preferencia=on` en `--status`: Chrome **excluido** de WARP (conexión normal).
- `preferencia=off`: Chrome **incluido** en WARP (usa el túnel y rota con él).

Al rotar en una terminal se pregunta:

> ¿Excluir Chrome de WARP? (Sí = Chrome sale por la conexión normal, sin rotar su IP)

- **Sí**: Chrome queda fuera de WARP.
- **No**: Chrome queda dentro de WARP.
- La opción por defecto es la preferencia guardada.
- Si respondes lo mismo que ya estaba guardado, continúa y rota.
- Si cambias la respuesta, aplica el cambio en caliente y sale sin rotar; vuelve a ejecutar para rotar con el nuevo estado.
- `Ctrl+C` cancela sin cambiar nada (código 130).
- Con `--quiet` o sin terminal no pregunta: usa la preferencia guardada.

Al activar la exclusión con Chrome abierto, sus procesos se migran a `chromebypass.slice` sin cerrar Chrome y solo se reinicia su `NetworkService`. Las nuevas ventanas abiertas desde el menú de aplicaciones nacen en esa slice mediante `/usr/local/bin/chrome-warp-bypass`.

### Sudo sin contraseña

```bash
./omarchy-rotate.sh --install-sudoers
./omarchy-rotate.sh --remove-sudoers
```

La primera ejecución en una terminal instala automáticamente la regla si no existe. La regla solo permite los comandos exactos que usa el script; no concede `sudo` general.

## Variables de entorno

```bash
COOLDOWN=300        # segundos mínimos entre rotaciones
DEEP_COOLDOWN=900   # segundos mínimos entre re-registros
TRIES=8             # reconexiones por nivel
TIMEOUT=25          # segundos máximos esperando "Connected"
WARP_MTU=1280       # MTU del túnel (1280-1500)
NOTIFY=0            # desactiva notificaciones de error
AUTO_SUDOERS=0      # no instalar la regla sudo automáticamente
KILL_SOCKETS=0      # no cortar las conexiones de opencode al rotar
KILL_ALL=1          # cortar todas las HTTPS (:443) si opencode no tiene conexiones
POST_ROTATE_CMD=    # comando a ejecutar tras rotar
```

Ejemplo:

```bash
COOLDOWN=60 ./omarchy-rotate.sh --quiet
```

## Cómo funciona

### Rotación de WARP

- Bloquea IPv4 en la interfaz del túnel (`table ip warpv4block`), permitiendo DNS y el tráfico marcado por Chrome.
- Vigila con un watchdog que el túnel conserve IPv6; si lo pierde, retira el bloqueo para evitar quedarse sin red.
- Fuerza reconexiones de WARP por niveles y comprueba que la IP IPv6 de salida cambió realmente.
- Guarda estado e historial en `~/.local/state/warp-rotate/`.

### Exclusión de Chrome

- Chrome se lanza dentro de `chromebypass.slice` mediante un wrapper de `systemd-run`.
- Una tabla `nftables` (`inet chrome_bypass`) marca los paquetes de esa slice y hace `masquerade` para que salgan por la conexión normal.
- Si la exclusión está activa, una tabla `ip warpv4block` acepta el tráfico marcado antes de rechazar IPv4 en el túnel.
- El servicio `chromebypass-watch.service` mantiene las reglas de aceptación en la tabla `inet cloudflare-warp` que WARP borra y recrea al conectar o recargar su firewall.
- Al desactivar la exclusión se retira la tabla y se limpian las reglas; Chrome vuelve a usar WARP con la IP actual sin reconectar.

## Archivos instalados

Sistema:

- `/etc/nftables.d/warpv6.nft`
- `/etc/nftables.d/chromebypass.nft`
- `/etc/systemd/system/warpv6.service`
- `/etc/systemd/system/warpv6-watchdog.service`
- `/etc/systemd/system/chromebypass.service`
- `/etc/systemd/system/chromebypass-watch.service`
- `/usr/local/lib/warp-rotate/v6-watchdog.sh`
- `/usr/local/lib/warp-rotate/chromebypass-watch.sh`
- `/usr/local/bin/chrome-warp-bypass`
- `/etc/sudoers.d/warp-rotate`

Usuario:

- `~/.local/state/warp-rotate/` (estado, preferencia de Chrome, historial)
- `~/.local/share/applications/google-chrome.desktop`
- `~/.local/share/applications/com.google.Chrome.desktop`
- `~/.config/systemd/user/omarchy-browser-prewarm.service.d/10-chrome-warp-bypass.conf`
- `~/.config/opencode/plugin/warp-rotate.ts` (si existe el directorio de plugins de opencode)

No modifica archivos dentro de `/usr/share/omarchy/`.

## Verificación

```bash
warp-cli --accept-tos status
./omarchy-rotate.sh --status

# IP de salida de WARP (debe ser IPv6 2a09:bac... con warp=on)
curl -6 -fsS --max-time 8 https://www.cloudflare.com/cdn-cgi/trace | grep -E '^(ip|warp)='

# Ruta de Chrome con exclusión activa (conexión normal, warp=off)
systemd-run --user --scope --quiet --collect --slice=chromebypass.slice -- \
  curl -4 -fsS --max-time 8 https://www.cloudflare.com/cdn-cgi/trace | grep -E '^(ip|warp)='

# Ruta de Chrome con exclusión desactivada (WARP, warp=on)
systemd-run --user --scope --quiet --collect --slice=chromebypass.slice -- \
  curl -6 -fsS --max-time 8 https://www.cloudflare.com/cdn-cgi/trace | grep -E '^(ip|warp)='
```

## Notas y limitaciones

- Mientras el bloqueo IPv4 está activo, las aplicaciones fuera de la exclusión de Chrome que solo usen IPv4 pueden fallar; usa `--v4` si necesitas desactivar el bloqueo.
- En equipos sin IPv6 global en la conexión normal, Chrome dentro de su slice usa IPv4 (la ruta normal); es lo esperado cuando está excluido.
- Si Chrome se inicia ejecutando directamente el binario y queda fuera de la slice, `--status` mostrará `fuera de slice` distinto de 0; ejecuta de nuevo `--chrome-out` o ábrelo desde el menú de aplicaciones.
- El script está pensado para Omarchy/Arch; no está probado en otras distribuciones.
