#!/bin/bash
# Gera assets/fontes/ZapEmoji.ttf a partir da Noto Color Emoji (licença OFL 1.1).
# O gpui no Linux só aceita como reserva uma fonte com a letra "m" e, sem ela, desenha boa parte
# dos emojis em preto e branco, pela DejaVu Sans. A cópia ganha um "m" vazio e outro nome.
# Uso, a partir da raiz do checkout: crates/zap-cliente/scripts/fonte-emoji.sh <NotoColorEmoji.ttf>
set -euo pipefail
uv run --quiet --with fonttools - "$1" crates/zap-cliente/assets/fontes/ZapEmoji.ttf <<'PY'
import sys
from fontTools.ttLib import TTFont

fonte = TTFont(sys.argv[1])
vazio = fonte.getBestCmap()[ord(" ")]
for tabela in fonte["cmap"].tables:
    if tabela.isUnicode() and tabela.format != 14:
        tabela.cmap[ord("m")] = vazio
for nome in fonte["name"].names:
    if nome.nameID in (1, 3, 4, 16):
        nome.string = "Zap Emoji"
    elif nome.nameID == 6:
        nome.string = "ZapEmoji"
fonte.save(sys.argv[2])
PY
