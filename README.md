# omarchy-rotate — Release 1

Versión inicial sin exclusión de Chrome.

Rotador de IP de salida de **Cloudflare WARP** para **Omarchy / Arch Linux**.
Bloquea IPv4 dentro del túnel con `nftables` para forzar IPv6, rota la IP y
verifica el cambio real de egress. Si IPv6 no está disponible, cae solo a IPv4.

## Uso

```bash
./omarchy-rotate.sh              # rota WARP
./omarchy-rotate.sh --status     # resumen y diagnóstico
./omarchy-rotate.sh --force      # ignora el enfriamiento
./omarchy-rotate.sh --if-limited # solo rota si opencode registró límite de cuota
./omarchy-rotate.sh --v4         # no bloquea IPv4
./omarchy-rotate.sh --off        # apaga WARP y retira el bloqueo IPv4
./omarchy-rotate.sh --quiet      # sin salida por pantalla
./omarchy-rotate.sh --install-sudoers
./omarchy-rotate.sh --remove-sudoers
./omarchy-rotate.sh --help
```

Ejecuta siempre como usuario normal, nunca como root.
