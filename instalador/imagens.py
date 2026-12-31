#!/usr/bin/env python3
"""Refaz as imagens do instalador do Windows a partir do `desktop/zap.ico` (precisa do Pillow):

    python3 instalador/imagens.py

`lateral.png` é a faixa das páginas de boas-vindas e de fim; `pequena.png`, o ícone no topo das
outras. As duas saem no maior tamanho que o Inno Setup usa e são reduzidas conforme a tela.
"""

from pathlib import Path

from PIL import Image

PASTA = Path(__file__).resolve().parent
FUNDO = (0x10, 0x3B, 0x2B)


def main() -> None:
    icone = Image.open(PASTA.parent / "desktop" / "zap.ico").convert("RGBA")
    lateral = Image.new("RGBA", (410, 797), (*FUNDO, 255))
    lateral.alpha_composite(icone, ((410 - icone.width) // 2, (797 - icone.height) // 2))
    lateral.convert("RGB").save(PASTA / "lateral.png", optimize=True)
    icone.resize((147, 147), Image.Resampling.LANCZOS).save(PASTA / "pequena.png", optimize=True)


if __name__ == "__main__":
    main()
