#!/bin/bash
# Prova de tela com interação, sem abrir nada na tela: sobe um sway headless, roda o cliente
# e executa um roteiro de passos (clique, tecla, texto, espera, captura).
# Uso, a partir da raiz do checkout: crates/zap-cliente/scripts/roteiro.sh <roteiro.txt> [socket]
# Passos, um por linha (linhas vazias e começadas por # são ignoradas):
#   esperar <segundos>       clicar <x> <y>         direito <x> <y>
#   mover <x> <y>            tecla <tecla do vncdo, ex.: esc, enter, ctrl-shift-f>
#   texto <texto livre>      foto <arquivo.png>
#   rolar <cima|baixo> <n>   (roda do mouse n vezes na posição atual)
#   arrastar <x1> <y1> <x2> <y2>   (botão esquerdo pressionado de um ponto a outro)
#   duplo <x> <y>            (duplo clique)
set -euo pipefail
ROTEIRO=$1
SOCKET=${2:-${XDG_DATA_HOME:-$HOME/.local/share}/zap/zap.sock}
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
em_sway() { XDG_RUNTIME_DIR="$RUNDIR" WAYLAND_DISPLAY="$WL" "$@"; }
# O backend headless não tem ponteiro: o wayvnc cria um ponteiro virtual que dura a sessão
# inteira, e o vncdo (vncdotool) move e clica por ele. Só escuta em 127.0.0.1.
PORTA=$((5900 + RANDOM % 1000))
sleep 1
em_sway wayvnc 127.0.0.1 "$PORTA" > "$RUNDIR/wayvnc.log" 2>&1 &
VNC=$!
trap 'kill $VNC 2>/dev/null; kill $SWAY 2>/dev/null; wait $SWAY 2>/dev/null; rm -rf "$RUNDIR"' EXIT
# Uma conexão só para o roteiro inteiro: o wayvnc cria um teclado virtual por cliente e a primeira tecla
# de cada conexão nova se perde (vai junto do mapa de teclas). Por isso o roteiro vira um script do vncdo,
# que começa com um shift de aquecimento.
SCRIPT="$RUNDIR/roteiro.vdo"
echo "key shift" > "$SCRIPT"
while IFS= read -r linha || [ -n "$linha" ]; do
  [[ -z "$linha" || "$linha" == \#* ]] && continue
  read -r verbo resto <<< "$linha"
  case "$verbo" in
    esperar) echo "pause $resto" ;;
    mover) echo "move $resto" ;;
    clicar) echo "move $resto click 1" ;;
    direito) echo "move $resto click 3" ;;
    tecla) echo "key $resto" ;;
    arrastar)
      read -r x1 y1 x2 y2 <<< "$resto"
      echo "move $x1 $y1 mousedown 1 move $(((x1 + x2) / 2)) $(((y1 + y2) / 2)) move $x2 $y2 mouseup 1" ;;
    duplo) echo "move $resto click 1 click 1" ;;
    texto) printf 'type %q\n' "$resto" ;;
    foto) echo "capture $resto" ;;
    rolar)
      read -r sentido vezes <<< "$resto"
      botao=5; [ "$sentido" = cima ] && botao=4
      for _ in $(seq 1 "$vezes"); do echo "click $botao"; done ;;
    *) echo "passo desconhecido: $linha" >&2; exit 2 ;;
  esac
done < "$ROTEIRO" >> "$SCRIPT"
uv tool run --quiet --from vncdotool vncdo -s "127.0.0.1::$PORTA" "$SCRIPT"
