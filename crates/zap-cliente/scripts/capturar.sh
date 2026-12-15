#!/bin/bash
# Captura a janela do cliente sem abrir nada na tela: sobe um sway com o backend
# headless, roda o cliente dentro dele, espera e tira a captura com o grim.
# Uso, a partir da raiz do checkout: crates/zap-cliente/scripts/capturar.sh <saida.png> [espera-segundos] [socket]
# A janela escondida do compositor da sessão não é redesenhada; por isso o sway à parte.
set -euo pipefail
SAIDA=$1
ESPERA=${2:-6}
SOCKET=${3:-${XDG_DATA_HOME:-$HOME/.local/share}/zap/zap.sock}
BINARIO=$PWD/target/debug/zap-cliente
RUNDIR=$(mktemp -d)
chmod 700 "$RUNDIR"
cat > "$RUNDIR/sway.conf" <<CONF
output HEADLESS-1 resolution 1600x1000 scale 1
default_border none
exec $BINARIO $SOCKET
CONF
env -u WAYLAND_DISPLAY -u DISPLAY -u SWAYSOCK XDG_RUNTIME_DIR="$RUNDIR" \
  WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER=pixman \
  sway -c "$RUNDIR/sway.conf" > "$RUNDIR/sway.log" 2>&1 &
SWAY=$!
trap 'kill $SWAY 2>/dev/null; wait $SWAY 2>/dev/null; rm -rf "$RUNDIR"' EXIT
for _ in $(seq 1 50); do
  WL=$(find "$RUNDIR" -maxdepth 1 -name 'wayland-[0-9]' -printf '%f\n' | head -1)
  [ -n "$WL" ] && break
  sleep 0.1
done
sleep "$ESPERA"
XDG_RUNTIME_DIR="$RUNDIR" WAYLAND_DISPLAY="$WL" grim "$SAIDA"
