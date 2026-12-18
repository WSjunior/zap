#!/usr/bin/env python3
"""Gera os ícones da bandeja (64 x 64 px): o balão verde, o cinza sem conexão e os contadores.

Desenho próprio: um balão de conversa redondo, com contorno branco e três pontos, verde quando
conectado e cinza sem conexão. Os contadores (`n1.png` a `n99.png` e `n99mais.png`) são o balão verde com o número
numa bolinha vermelha no canto de baixo, à direita, na Roboto Bold embutida no cliente (OFL).

Uso, a partir da raiz do repositório (precisa do Pillow):

    python3 crates/zap-tray/icones/gerar.py

Grava os PNG na pasta deste script; o `zap-tray` os embute com `include_bytes!` e o `Makefile`
instala o `base.png` como ícone do aplicativo. O `desktop/zap.ico` (16 a 256 px) é o mesmo balão
verde, para os executáveis e o atalho do Windows.
"""

from pathlib import Path

from PIL import Image, ImageChops, ImageDraw, ImageFont

LADO = 64
# Desenha em escala maior e reduz no fim, para as bordas saírem suavizadas.
ESCALA = 8
PASTA = Path(__file__).resolve().parent
FONTE = PASTA.parents[1] / "zap-cliente" / "assets" / "fontes" / "Roboto-Bold.ttf"

VERDE = ((0x2C, 0xD8, 0x6C), (0x1F, 0xC0, 0x5C))
CINZA = ((0xA4, 0xA9, 0xB0), (0x7C, 0x82, 0x8A))
VERMELHO = (0xE5, 0x39, 0x35)
BRANCO = (0xFF, 0xFF, 0xFF)


def s(v: float) -> int:
    """Medida em px do ícone final para px da tela de desenho."""
    return round(v * ESCALA)


def degrade(cores: tuple, tamanho: int) -> Image.Image:
    """Degradê vertical de cima para baixo."""
    topo, fundo = cores
    faixa = Image.new("RGB", (1, tamanho))
    for y in range(tamanho):
        t = y / (tamanho - 1)
        faixa.putpixel((0, y), tuple(round(a + (b - a) * t) for a, b in zip(topo, fundo)))
    return faixa.resize((tamanho, tamanho))


def balao(cores: tuple) -> Image.Image:
    """O balão: círculo com a ponta embaixo à esquerda, contorno branco e três pontos brancos."""
    t = s(LADO)
    imagem = Image.new("RGBA", (t, t), (0, 0, 0, 0))
    # O contorno é o mesmo desenho, um pouco maior e branco; o corpo colorido vem por cima.
    for folga, preenchimento in ((0.0, None), (3.2, cores)):
        forma = Image.new("L", (t, t), 0)
        d = ImageDraw.Draw(forma)
        c, r = 32, 28 - folga
        d.ellipse((s(c - r), s(c - r - 1), s(c + r), s(c + r - 1)), fill=255)
        d.polygon(
            [
                (s(9 + folga * 0.9), s(44 - folga * 0.3)),
                (s(4 + folga * 1.2), s(60 - folga * 1.1)),
                (s(22 - folga * 0.2), s(54 - folga * 0.6)),
            ],
            fill=255,
        )
        fonte = (
            Image.new("RGBA", (t, t), BRANCO + (255,))
            if preenchimento is None
            else degrade(preenchimento, t)
        )
        imagem.paste(fonte, (0, 0), forma)
    d = ImageDraw.Draw(imagem)
    for x in (21, 31, 41):
        d.ellipse((s(x - 3.6), s(31 - 3.6), s(x + 3.6), s(31 + 3.6)), fill=BRANCO)
    return imagem


def contador(base: Image.Image, texto: str) -> Image.Image:
    """O balão com o número numa bolinha vermelha (alongada quando o texto é largo)."""
    imagem = base.copy()
    d = ImageDraw.Draw(imagem)
    fonte = ImageFont.truetype(str(FONTE), s(24 if len(texto) < 3 else 21))
    esq, topo, dir_, baixo = d.textbbox((0, 0), texto, font=fonte)
    altura = s(32)
    largura = max(altura, dir_ - esq + s(12))
    x1, y1 = s(LADO) - largura, s(LADO) - altura
    # Um vão transparente em volta da bolinha a separa do balão.
    vao = s(2.5)
    recorte = Image.new("L", imagem.size, 255)
    ImageDraw.Draw(recorte).rounded_rectangle(
        (x1 - vao, y1 - vao, s(LADO) + vao, s(LADO) + vao), radius=altura // 2 + vao, fill=0
    )
    imagem.putalpha(ImageChops.darker(imagem.getchannel("A"), recorte))
    d.rounded_rectangle((x1, y1, s(LADO), s(LADO)), radius=altura // 2, fill=VERMELHO)
    cx, cy = x1 + largura / 2, y1 + altura / 2
    d.text((cx - (esq + dir_) / 2, cy - (topo + baixo) / 2), texto, font=fonte, fill=BRANCO)
    return imagem


def gravar(imagem: Image.Image, nome: str) -> None:
    imagem.resize((LADO, LADO), Image.Resampling.LANCZOS).save(PASTA / nome, optimize=True)


def gravar_ico(imagem: Image.Image) -> None:
    lados = (16, 24, 32, 48, 64, 128, 256)
    destino = PASTA.parents[2] / "desktop" / "zap.ico"
    imagem.save(destino, sizes=[(lado, lado) for lado in lados])


def main() -> None:
    verde = balao(VERDE)
    gravar(verde, "base.png")
    gravar_ico(verde)
    gravar(balao(CINZA), "cinza.png")
    for n in range(1, 100):
        gravar(contador(verde, str(n)), f"n{n}.png")
    gravar(contador(verde, "99+"), "n99mais.png")


if __name__ == "__main__":
    main()
