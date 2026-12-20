# omarchy-ipRotate

Widget nativo para la barra de **Omarchy** que controla **Cloudflare WARP**: muestra el estado, permite rotar la IP, encender/apagar WARP y excluir o incluir aplicaciones en caliente sin tocar la terminal.

> Repositorio: `omarchy-ipRotate`. El identificador interno del plugin (`omarchy-rotate`), el IPC (`omarchy-shell omarchy-rotate`) y el estado guardado se mantienen por compatibilidad. El antiguo script independiente ya no se instala en `~/.local/bin`: ahora es el motor interno del plugin.

## Características

- **Widget `ipRotate` en la barra**: icono de planeta (conectado o desconectado en color urgente) y número de apps excluidas en la esquina inferior derecha del icono, con la base alineada.
- **Panel compacto (380 px)** con cabecera en una fila: icono, nombre con estado, botón de rotar y botón de apagar (solo iconos, con tooltip). El botón de apagar solo aparece cuando WARP está encendido.
- **Rotar IP**: enciende WARP si estaba apagado y rota la IP al momento comprobando la IPv6 de salida.
- **Apagar**: apaga WARP y retira el bloqueo IPv4.
- **Exclusión de apps en caliente** desde el panel: cualquier app del menú, incluidas Chrome, puede salir por la conexión normal sin cerrar la aplicación ni reconectar WARP.
- **Buscador** con cursor visible, foco automático y navegación por teclado (`↑`/`↓`, `Enter`, `Esc`).
- **Lista ordenada**: apps excluidas primero y el resto en orden alfabético, también al buscar; la selección de teclado sigue a la misma app al reordenarse.
- **Actualización automática**: refresco completo al abrir el panel y tras cada acción, refresco local periódico e IPC `refresh`.
- **Sin botón de refrescar** y sin dependencias de interfaz externas: QML nativo de Omarchy, tokens del tema activo, movimiento y traducciones en inglés/español.
- **Rotación de WARP** con bloqueo IPv4 en el túnel para forzar IPv6, comprobación real de la IP antes/después, watchdog y enfriamientos (`COOLDOWN`, `DEEP_COOLDOWN`).
- **Exclusión de apps** mediante `cgroup v2` + `nftables`, con migración en caliente de procesos ya abiertos.

## Requisitos

- Arch Linux u Omarchy con `omarchy-shell`, `jq`, `git` y `python3`.
- `bash`, `systemd`, `nftables`, `curl`, `sudo` y Cloudflare WARP (`warp-cli` / `warp-svc`).
- Opcional: `gum`, `notify-send` y Google Chrome.

El widget y su motor se ejecutan como tu usuario normal; nunca como root.

## Instalación

Un solo comando instala el plugin, lo deja gestionado por git y activa el widget en la barra:

```bash
curl -fsSL https://raw.githubusercontent.com/ikermiranda98/omarchy-ipRotate/main/install.sh | bash
```

O directamente con el gestor de plugins de Omarchy:

```bash
omarchy plugin add https://github.com/ikermiranda98/omarchy-ipRotate --enable --yes
```

El plugin se instala en `~/.config/omarchy/plugins/omarchy-rotate/` como checkout git. También puedes ejecutar `./install.sh` desde una copia local del repositorio; el instalador:

- instala o actualiza el plugin con `omarchy plugin add` / `omarchy plugin update`;
- activa el widget en la barra si no lo estaba;
- elimina el antiguo `~/.local/bin/omarchy-rotate.sh`, ya innecesario;
- no toca tus preferencias de posición en la barra, tus exclusiones ni el estado de WARP.

No modifica archivos dentro de `/usr/share/omarchy/`.

### Actualizar y quitar

```bash
~/.config/omarchy/plugins/omarchy-rotate/install.sh              # actualizar
~/.config/omarchy/plugins/omarchy-rotate/install.sh --uninstall  # quitar (pide confirmación)
```

Equivalentes manuales:

```bash
omarchy plugin update omarchy-rotate --yes
omarchy plugin remove omarchy-rotate --yes
```

`--uninstall` retira el plugin y el script legado, pero conserva tu estado y exclusiones en `~/.local/state/warp-rotate/`.

## Uso del widget

- En la barra aparece el icono de planeta de **ipRotate**. Si hay apps excluidas y WARP está conectado, el número se muestra en pequeño en la esquina inferior derecha del icono, respetando los márgenes de la barra. Si WARP no está conectado, el icono cambia a planeta desconectado y se muestra en color urgente.
- Al hacer clic se abre el panel **ipRotate**:
  - cabecera en una sola fila: icono, nombre con estado, botón de rotar (solo icono) y botón de apagar (solo icono, visible cuando WARP está encendido), más el estado del bloqueo IPv4 y la dirección de salida actual;
  - el botón de rotar enciende WARP si estaba apagado y rota la IP al momento;
  - buscador y lista de aplicaciones con interruptores, con las apps excluidas primero y el resto en orden alfabético. El buscador recibe el foco al abrir el panel y permite filtrar escribiendo; con `↑`/`↓` se elige una coincidencia, `Enter` activa o desactiva la app seleccionada y `Esc` limpia la búsqueda (un segundo `Esc` cierra el panel);
  - el estado y la lista se actualizan automáticamente al abrir el panel y tras cada acción.

### IPC

```bash
omarchy-shell omarchy-rotate toggle
omarchy-shell omarchy-rotate open
omarchy-shell omarchy-rotate close
omarchy-shell omarchy-rotate refresh
omarchy-shell omarchy-rotate rotate
```

## Variables de entorno

El motor interno acepta las mismas variables que el antiguo script:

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
OMARCHY_ROTATE_SCRIPT=/ruta/omarchy-rotate.sh  # sobrescribe el motor interno del helper
```

## Cómo funciona

### Widget y plugin

- El repositorio **es** el plugin de Omarchy: `manifest.json`, `BarWidget.qml`, `Backend.qml`, `Controls.qml`, `helper/` e `i18n/` viven en la raíz y se instalan como checkout git en `~/.config/omarchy/plugins/omarchy-rotate/`.
- `helper/rotate_helper.py` es un proceso Python persistente que habla JSON por líneas con QML y ejecuta el motor interno `helper/omarchy-rotate.sh` con `WARP_ROTATE_NO_TTY=1` y `NOTIFY=0` (sin abrir terminal ni duplicar notificaciones).
- El estado local se refresca cada pocos segundos; el estado completo con sondas de egress y la lista de apps se actualizan al abrir el panel, al refrescar y tras cada acción.
- La interfaz usa los componentes nativos de Omarchy (`BarWidget`, `WidgetButton`, `KeyboardPanel`, `Button`, `Toggle`, `TextField`, `BorderSurface`, `WheelScroll`), los tokens del tema activo y textos en inglés/español.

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
- El estado de apps genéricas se guarda en `~/.local/state/warp-rotate/excluded-apps`; Chrome conserva su preferencia propia (`chrome-bypass`, `on`/`off`).

## Archivos instalados

Usuario:

- `~/.config/omarchy/plugins/omarchy-rotate/` (plugin completo, con su motor interno en `helper/omarchy-rotate.sh` y el helper Python)
- `~/.local/state/warp-rotate/` (estado, preferencia de Chrome, apps excluidas, copias de `.desktop`, historial)
- `~/.local/share/warp-rotate/warp-bypass-launch` (lanzador de apps genéricas excluidas)
- `~/.local/share/applications/google-chrome.desktop` y `com.google.Chrome.desktop` (si se gestiona Chrome)
- `~/.local/share/applications/<app>.desktop` (solo para apps genéricas excluidas)
- `~/.config/systemd/user/omarchy-browser-prewarm.service.d/10-chrome-warp-bypass.conf`
- `~/.config/opencode/plugin/warp-rotate.ts` (si existe el directorio de plugins de opencode)

Sistema (el motor los aplica solo cuando hace falta):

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

No modifica archivos dentro de `/usr/share/omarchy/`.

## Verificación

```bash
warp-cli --accept-tos status
omarchy-shell omarchy-rotate refresh

# IP de salida de WARP (debe ser IPv6 2a09:bac... con warp=on)
curl -6 -fsS --max-time 8 https://www.cloudflare.com/cdn-cgi/trace | grep -E '^(ip|warp)='

# Ruta de una app excluida (conexión normal, warp=off)
systemd-run --user --scope --quiet --collect --slice=chromebypass.slice -- \
  curl -4 -fsS --max-time 8 https://www.cloudflare.com/cdn-cgi/trace | grep -E '^(ip|warp)='
```
