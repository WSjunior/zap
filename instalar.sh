#!/usr/bin/env bash
# Instala ou atualiza o zap pelo último release: baixa o pacote, confere o checksum, copia
# binários, serviços, atalho e ícone para ~/.local (o `make instalar` do pacote, que reinicia os
# serviços que já estão rodando) e liga o serviço da conta, o ícone e a atualização automática.
#
#   curl -fsSL https://raw.githubusercontent.com/WSjunior/zap/main/instalar.sh | bash
#
# Outro lugar: PREFIX=/caminho no ambiente.
set -euo pipefail

REPO=WSjunior/zap
PACOTE=zap-x86_64-linux
BASE="https://github.com/$REPO/releases/latest/download"

falhar() {
  echo "erro: $*" >&2
  exit 1
}

[ "$(uname -s)-$(uname -m)" = "Linux-x86_64" ] ||
  falhar "o pacote é só para Linux x86_64; nos outros, compile pelo código-fonte (README)"
for comando in curl tar make sha256sum systemctl; do
  command -v "$comando" >/dev/null || falhar "falta o comando $comando"
done

pasta=$(mktemp -d)
trap 'rm -rf "$pasta"' EXIT
cd "$pasta"

echo "Baixando o último release de $REPO..."
curl -fsSLO "$BASE/$PACOTE.tar.gz"
curl -fsSLO "$BASE/$PACOTE.tar.gz.sha256"
sha256sum -c --quiet "$PACOTE.tar.gz.sha256" || falhar "o pacote baixado não confere com o checksum"
tar -xzf "$PACOTE.tar.gz"

bin="${PREFIX:-$HOME/.local}/bin"
# Na primeira instalação a janela abre sozinha no fim, com o QR code; a atualização (rodar de
# novo ou o botão Atualizar) não abre janela.
primeira=1
[ -x "$bin/zap" ] && primeira=0

make -s -C "$PACOTE" instalar
# Quem atualiza fica com o que escolheu: serviço desligado de propósito continua desligado.
if [ "$primeira" = 1 ]; then
  systemctl --user enable --now zap.service zap-atualizar.timer
  # Servidor sem desktop não tem barra para o ícone.
  if [ -n "${WAYLAND_DISPLAY:-}${DISPLAY:-}" ]; then
    systemctl --user enable --now zap-tray.service
  fi
fi

echo
echo "zap $(cat "$PACOTE/VERSAO") instalado em $bin."
case ":$PATH:" in
  *":$bin:"*) ;;
  *) echo "Ponha $bin no PATH para usar o comando zap no terminal." ;;
esac
if [ "$primeira" = 1 ]; then
  if [ -n "${WAYLAND_DISPLAY:-}${DISPLAY:-}" ] && "$bin/zap" abrir; then
    echo "A janela abriu: leia o QR code no celular, em Dispositivos conectados."
  else
    echo "Para conectar a conta, abra o zap pelo menu de aplicativos ou com: $bin/zap abrir"
  fi
fi
