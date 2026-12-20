# omarchy-ipRotate

> Repositorio: `omarchy-ipRotate`. El identificador interno del plugin (`omarchy-rotate`), el script (`omarchy-rotate.sh`) y las rutas instaladas se mantienen para conservar la compatibilidad.

Rotador de IP de salida de **Cloudflare WARP** para **Omarchy / Arch Linux**, con exclusión selectiva en caliente de **Google Chrome** y de **cualquier aplicación** del menú, y con un **widget nativo para la barra de Omarchy**.

WARP conserva el egress IPv4 del colo y cambia el IPv6 al reconectar. Este script bloquea IPv4 dentro del túnel con `nftables` para forzar IPv6, rota la IP y verifica el cambio real de egress. Si IPv6 no está disponible, cae solo a IPv4 para no dejar el equipo sin red.

## Características

- Rotación real de la IP IPv6 de WARP, comprobando la IP antes y después.
- Bloqueo IPv4 persistente en el túnel para forzar IPv6, con watchdog que lo retira si el túnel pierde IPv6.
- Enfriamiento entre rotaciones (`COOLDOWN`) y enfriamiento profundo entre re-registros.
- Diagnóstico con `--status` y salida JSON para integraciones (`--status --json`, `--list-apps --json`).
- **Widget de barra de Omarchy (`ipRotate`)**: estado de WARP, botón para rotar, encender/apagar WARP y lista buscable con interruptores para excluir o incluir cualquier aplicación en caliente. Sin comandos de terminal para el uso diario.
- **Exclusión de apps** de WARP mediante `cgroup v2` + `nftables`, aplicable en caliente:
  - Cada app excluida sale por la conexión normal (no por WARP).
  - El resto del sistema y opencode siguen saliendo por WARP IPv6.
  - Activar o desactivar la exclusión no reconecta ni rota WARP.
  - Funciona también con apps ya abiertas: sus procesos se migran a la slice de bypass sin cerrarlas.
  - Un servicio vigía mantiene las reglas necesarias en la tabla `cloudflare-warp` aunque WARP reconecte o recree su tabla.
- Pregunta al rotar si excluir Chrome, con la última preferencia como opción por defecto.
- Regla de `sudoers` restringida a los comandos exactos que usa el script.

## Requisitos

- Arch Linux u Omarchy.
- `bash`, `python3`, `systemd`, `nftables`, `curl`, `sudo` y Cloudflare WARP (`warp-cli` / `warp-svc`).
- Opcional: `gum` para el prompt de confirmación, `notify-send` para avisos de error, `jq` para `install.sh`.
- Opcional: Google Chrome para la exclusión de Chrome.

Ejecuta siempre el script como usuario normal, **nunca como root**. El script pide `sudo` solo para las operaciones que lo necesitan.

## Instalación

### Widget de Omarchy

Desde el repositorio:

```bash
./install.sh
```

El instalador:

- Copia `omarchy-rotate.sh` en `~/.local/bin/omarchy-rotate.sh`.
- Copia el plugin (widget + helper) en `~/.config/omarchy/plugins/omarchy-rotate/`.
- Si el shell de Omarchy está en marcha, lo redescubre y coloca el widget en la sección derecha de la barra solo si no está ya puesto; si ya lo moviste o quitaste, respeta tu posición.

Volver a ejecutar `./install.sh` actualiza el script y el widget sin tocar tus preferencias. No modifica archivos dentro de `/usr/share/omarchy/`.

Uso del widget:

- En la barra aparece el icono de planeta de **ipRotate**; cuando hay apps excluidas y WARP está conectado, el número se muestra en pequeño en la esquina inferior derecha del icono, respetando los márgenes de la barra. Si WARP no está conectado, el icono cambia a planeta desconectado y se muestra en color urgente.
- Al hacer clic se abre el panel **ipRotate**:
  - cabecera en una sola fila: icono, nombre con estado, botón de rotar (solo icono) y botón de apagar (solo icono, visible cuando WARP está encendido), más el estado del bloqueo IPv4 y la dirección de salida actual;
  - el botón de rotar enciende WARP si estaba apagado y rota la IP al momento;
  - buscador y lista de aplicaciones con interruptores, con las apps excluidas primero y el resto en orden alfabético: activadas quedan fuera de WARP; los cambios se aplican en caliente, también a apps abiertas. El buscador recibe el foco al abrir el panel, muestra el cursor de escritura y permite filtrar escribiendo; con `↑`/`↓` se elige una coincidencia, `Enter` activa o desactiva la app seleccionada y `Esc` limpia la búsqueda (un segundo `Esc` cierra el panel).
  - el estado y la lista se actualizan automáticamente al abrir el panel y tras cada acción (no hay botón de refrescar).
- También se puede abrir/cerrar desde IPC: `omarchy-shell omarchy-rotate open|close|toggle|refresh|rotate`.

### Script en terminal

Si solo quieres el script, ejecútalo directamente o cópialo a mano:

```bash
chmod +x ./omarchy-rotate.sh
```

## Uso

```bash
# Rotación normal (en terminal pregunta por Chrome)
./omarchy-rotate.sh

# Estado y diagnóstico (no cambia nada)
./omarchy-rotate.sh --status

# Estado legible por máquinas (el widget usa --fast para refrescos locales)
./omarchy-rotate.sh --status --json
./omarchy-rotate.sh --status --fast --json

# Forzar rotación ignorando el enfriamiento
./omarchy-rotate.sh --force

# Rotar solo si opencode registró límite de cuota
./omarchy-rotate.sh --if-limited

# No bloquear IPv4 en el túnel
./omarchy-rotate.sh --v4

# Encender WARP y volver a poner el bloqueo IPv4 (sin rotar)
./omarchy-rotate.sh --on

# Apagar WARP y retirar el bloqueo IPv4 (la preferencia de exclusiones se conserva)
./omarchy-rotate.sh --off

# Sin salida ni preguntas: usa la preferencia guardada
./omarchy-rotate.sh --quiet
```

### Apps fuera de WARP

Cualquier aplicación visible del menú se puede excluir o incluir en caliente, incluidas `google-chrome.desktop` y `com.google.Chrome.desktop`:

```bash
# Lista apps visibles y si están excluidas
./omarchy-rotate.sh --list-apps
./omarchy-rotate.sh --list-apps --json

# Excluir una app de WARP (sale por la conexión normal, sin rotar)
./omarchy-rotate.sh --exclude-app org.telegram.desktop
./omarchy-rotate.sh --exclude-app folio.desktop

# Devolverla a WARP (sin rotar)
./omarchy-rotate.sh --include-app folio.desktop

# Alternar según su estado actual
./omarchy-rotate.sh --toggle-app org.telegram.desktop
```

- El estado de apps genéricas se guarda en `~/.local/state/warp-rotate/excluded-apps`; Chrome conserva su preferencia propia (`chrome-bypass`, `on`/`off`).
- Al excluir una app se escribe un override de su `.desktop` en `~/.local/share/applications/` (con la marca `# Managed by omarchy-rotate: warp-bypass`) que la lanza mediante `~/.local/share/warp-rotate/warp-bypass-launch` dentro de `chromebypass.slice`. Tu `.desktop` original se guarda completo en `~/.local/state/warp-rotate/desktop-backup/` y se restaura al incluir la app (si el `.desktop` solo existía en el sistema, se elimina el override).
- Si la app está abierta, sus procesos (y los hijos) se mueven a la slice de bypass o de vuelta a la slice normal sin cerrarla.
- La infraestructura de red (`chromebypass.slice`, tabla `inet chrome_bypass`, servicios `chromebypass.service` / `chromebypass-watch.service`) es compartida: se enciende si Chrome o cualquier app están excluidos y se apaga solo cuando no queda ninguna exclusión.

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
- Con `--quiet`, desde el widget o sin terminal no pregunta: usa la preferencia guardada.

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
OMARCHY_ROTATE_SCRIPT=/ruta/omarchy-rotate.sh  # script que usa el helper del widget
```

Ejemplo:

```bash
COOLDOWN=60 ./omarchy-rotate.sh --quiet
```

## Cómo funciona

### Rotación de WARP

- Bloquea IPv4 en la interfaz del túnel (`table ip warpv4block`), permitiendo DNS y el tráfico marcado por las apps excluidas.
- Vigila con un watchdog que el túnel conserve IPv6; si lo pierde, retira el bloqueo para evitar quedarse sin red.
- Fuerza reconexiones de WARP por niveles y comprueba que la IP IPv6 de salida cambió realmente.
- Guarda estado e historial en `~/.local/state/warp-rotate/`.

### Exclusión de apps (Chrome y genéricas)

- Cada app excluida se lanza dentro de `chromebypass.slice` mediante un wrapper de `systemd-run`; las apps genéricas usan un override de su `.desktop` y Chrome su lanzador propio.
- Una tabla `nftables` (`inet chrome_bypass`) marca los paquetes de esa slice y hace `masquerade` para que salgan por la conexión normal.
- Si la exclusión está activa, una tabla `ip warpv4block` acepta el tráfico marcado antes de rechazar IPv4 en el túnel.
- El servicio `chromebypass-watch.service` mantiene las reglas de aceptación en la tabla `inet cloudflare-warp` que WARP borra y recrea al conectar o recargar su firewall.
- Al desactivar la última exclusión se retiran las tablas y se limpian las reglas; las apps vuelven a usar WARP con la IP actual sin reconectar.

### Widget de Omarchy

- `~/.config/omarchy/plugins/omarchy-rotate/` contiene un `manifest.json` (`bar-widget`), `BarWidget.qml`, `Backend.qml`, `Controls.qml`, el helper Python `helper/rotate_helper.py` y traducciones `i18n/en.json` / `i18n/es.json`.
- El helper es un proceso Python persistente que habla JSON por líneas con QML; ejecuta `omarchy-rotate.sh` con `WARP_ROTATE_NO_TTY=1` y `NOTIFY=0` (sin abrir terminal ni duplicar notificaciones).
- El estado local se refresca cada pocos segundos; el estado completo con sondas de egress y la lista de apps se actualizan al abrir el panel, al refrescar y tras cada acción.
- La interfaz usa los componentes nativos de Omarchy (`BarWidget`, `WidgetButton`, `KeyboardPanel`, `Button`, `Toggle`, `TextField`, `BorderSurface`, `WheelScroll`), los tokens del tema activo, movimiento y textos en inglés/español. El panel toma el foco del teclado al abrirse, el campo de búsqueda usa el `TextField` nativo con cursor visible y borde de foco, y admite navegación con teclado (`↑`/`↓`/`Enter`/`Esc`).

## Archivos instalados

Sistema (los aplica el script solo cuando hace falta):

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

Usuario (instalados por `./install.sh` o por el script):

- `~/.local/bin/omarchy-rotate.sh`
- `~/.config/omarchy/plugins/omarchy-rotate/` (widget de barra)
- `~/.local/state/warp-rotate/` (estado, preferencia de Chrome, apps excluidas, copias de `.desktop`, historial)
- `~/.local/share/warp-rotate/warp-bypass-launch` (lanzador de apps genéricas excluidas)
- `~/.local/share/applications/google-chrome.desktop` y `com.google.Chrome.desktop`
- `~/.local/share/applications/<app>.desktop` (solo para apps genéricas excluidas)
- `~/.config/systemd/user/omarchy-browser-prewarm.service.d/10-chrome-warp-bypass.conf`
- `~/.config/opencode/plugin/warp-rotate.ts` (si existe el directorio de plugins de opencode)

No modifica archivos dentro de `/usr/share/omarchy/`.

## Verificación

```bash
warp-cli --accept-tos status
./omarchy-rotate.sh --status

# IP de salida de WARP (debe ser IPv6 2a09:bac... con warp=on)
curl -6 -fsS --max-time 8 https://www.cloudflare.com/cdn-cgi/trace | grep -E '^(ip|warp)='

# Ruta de una app excluida (conexión normal, warp=off)
systemd-run --user --scope --quiet --collect --slice=chromebypass.slice -- \
  curl -4 -fsS --max-time 8 https://www.cloudflare.com/cdn-cgi/trace | grep -E '^(ip|warp)='

# Ruta de una app incluida (WARP, warp=on)
systemd-run --user --scope --quiet --collect --slice=chromebypass.slice -- \
  curl -6 -fsS --max-time 8 https://www.cloudflare.com/cdn-cgi/trace | grep -E '^(ip|warp)='
```

## Notas y limitaciones

- Mientras el bloqueo IPv4 está activo, las aplicaciones que no estén excluidas y solo usen IPv4 pueden fallar; usa `--v4` si necesitas desactivar el bloqueo.
- En equipos sin IPv6 global en la conexión normal, las apps excluidas dentro de su slice usan IPv4 (la ruta normal); es lo esperado.
- Si Chrome se inicia ejecutando directamente el binario y queda fuera de la slice, `--status` mostrará `fuera de slice` distinto de 0; ejecuta de nuevo `--chrome-out` o ábrelo desde el menú de aplicaciones.
- Las apps que no se lanzan desde su `.desktop` (por ejemplo, ejecutando el binario a mano) y no estaban abiertas al excluirlas no pasan por el wrapper hasta que se abran desde el menú; si ya estaban abiertas, sus procesos se migran en el momento.
- El script está pensado para Omarchy/Arch; no está probado en otras distribuciones.
