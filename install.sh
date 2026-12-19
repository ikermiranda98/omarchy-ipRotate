#!/usr/bin/env bash
# Instala omarchy-rotate.sh y el widget de barra omarchy-rotate en tu usuario.
# No toca archivos del sistema (/usr/share/omarchy, /etc, /usr/local): el script
# aplica sus cambios de sistema cuando hace falta, como siempre.

set -euo pipefail

REPO_DIR=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
BIN_DIR="${XDG_BIN_HOME:-$HOME/.local/bin}"
CONFIG_HOME="${XDG_CONFIG_HOME:-$HOME/.config}"
PLUGIN_DIR="$CONFIG_HOME/omarchy/plugins/omarchy-rotate"
SCRIPT_SRC="$REPO_DIR/omarchy-rotate.sh"
PLUGIN_SRC="$REPO_DIR/plugin"

fail() {
  echo "install.sh: $*" >&2
  exit 1
}

[[ -f $SCRIPT_SRC ]] || fail "no encuentro $SCRIPT_SRC"
[[ -f $PLUGIN_SRC/manifest.json ]] || fail "no encuentro $PLUGIN_SRC/manifest.json"
command -v python3 >/dev/null 2>&1 || fail "falta python3 (lo necesita el helper del widget)"

install -d "$BIN_DIR"
install -m 0755 "$SCRIPT_SRC" "$BIN_DIR/omarchy-rotate.sh"
echo "Script instalado: $BIN_DIR/omarchy-rotate.sh"

# Copia el plugin a un directorio temporal dentro de plugins/ para reemplazarlo
# de forma atómica y no dejar restos si algo falla a mitad.
PLUGINS_PARENT=$(dirname "$PLUGIN_DIR")
install -d "$PLUGINS_PARENT"
SOURCE_REAL=$(cd -- "$PLUGIN_SRC" && pwd -P)
TARGET_REAL=""
if [[ -d $PLUGIN_DIR ]]; then
  TARGET_REAL=$(cd -- "$PLUGIN_DIR" && pwd -P)
fi

if [[ -n $TARGET_REAL && $SOURCE_REAL == "$TARGET_REAL" ]]; then
  echo "Plugin ya está en $PLUGIN_DIR; no hace falta copiarlo"
else
  TMP_DIR=$(mktemp -d "$PLUGINS_PARENT/.omarchy-rotate.tmp.XXXXXX")
  trap 'rm -rf "$TMP_DIR" "${TMP_DIR}.old"' EXIT
  install -d "$TMP_DIR/helper" "$TMP_DIR/i18n"
  install -m 0644 "$PLUGIN_SRC/manifest.json" "$TMP_DIR/manifest.json"
  install -m 0644 "$PLUGIN_SRC"/*.qml "$TMP_DIR/"
  install -m 0755 "$PLUGIN_SRC/helper/rotate_helper.py" "$TMP_DIR/helper/rotate_helper.py"
  install -m 0644 "$PLUGIN_SRC/i18n"/*.json "$TMP_DIR/i18n/"

  if [[ -e $PLUGIN_DIR || -L $PLUGIN_DIR ]]; then
    mv "$PLUGIN_DIR" "${TMP_DIR}.old"
  fi
  if ! mv "$TMP_DIR" "$PLUGIN_DIR"; then
    [[ -e ${TMP_DIR}.old ]] && mv "${TMP_DIR}.old" "$PLUGIN_DIR"
    fail "no pude reemplazar $PLUGIN_DIR"
  fi
  rm -rf "${TMP_DIR}.old"
  trap - EXIT
  echo "Widget instalado: $PLUGIN_DIR"
fi

# Con el shell en marcha, descubre el plugin y lo coloca en la barra solo si no
# está ya puesto (putBarWidget respeta la posición que haya elegido el usuario).
if command -v omarchy-shell >/dev/null 2>&1; then
  if omarchy-shell shell rescanPlugins >/dev/null 2>&1; then
    placed=""
    for _ in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20; do
      if omarchy plugin list --json 2>/dev/null | jq -e 'any(.[]; .id == "omarchy-rotate")' >/dev/null 2>&1; then
        placed=$(omarchy-shell shell putBarWidget omarchy-rotate '{"section":"right"}' 2>/dev/null || true)
        case "$placed" in
          ""|ok) break ;;
        esac
      fi
      sleep 0.2
    done
    case "$placed" in
      ""|ok) echo "Widget disponible en la barra (omarchy-rotate)" ;;
      *) echo "Plugin instalado; no se pudo colocar automáticamente en la barra ($placed)." >&2
         echo "Puedes añadirlo con: omarchy plugin enable omarchy-rotate" >&2 ;;
    esac
  else
    echo "El shell de Omarchy no está respondiendo; el widget se cargará al iniciar sesión." >&2
  fi
else
  echo "No encontré omarchy-shell; el widget se cargará cuando exista el shell de Omarchy." >&2
fi

echo
echo "Listo. El widget abre el panel de WARP Rotate; los cambios de apps se aplican en caliente."
