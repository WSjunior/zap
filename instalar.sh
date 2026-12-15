#!/usr/bin/env bash
# Instala ou atualiza o zap pelo último release: baixa o pacote, confere o checksum, copia
# binários, serviços, atalho e ícone para ~/.local (o `make instalar` do pacote, que reinicia os
# serviços que já estão rodando) e liga o serviço da conta, o ícone e o aviso de versão nova.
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

make -s -C "$PACOTE" instalar
systemctl --user enable --now zap.service zap-tray.service zap-atualizar.timer

bin="${PREFIX:-$HOME/.local}/bin"
echo
echo "zap $(cat "$PACOTE/VERSAO") instalado em $bin."
case ":$PATH:" in
  *":$bin:"*) echo "Para abrir a janela: zap abrir" ;;
  *) echo "Ponha $bin no PATH; para abrir a janela: $bin/zap abrir" ;;
esac
