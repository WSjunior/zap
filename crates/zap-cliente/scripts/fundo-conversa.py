#!/usr/bin/env python3
"""Gera o fundo da conversa do cliente: um padrão discreto de traços brancos quase transparentes.

O desenho é próprio (balões, círculos, quadrados, cruzes, estrelas, corações, envelopes, notas,
luas, raios, gotas e pontos espalhados numa grade com
sorteio de semente fixa) e emenda nas quatro bordas, porque o cliente repete a imagem lado a lado
(`Zap::fundo_desenhos`). A cor vem do fundo do tema por baixo: aqui só há branco com alfa baixo.

Uso, a partir da raiz do repositório (precisa do Pillow com WebP):

    python3 crates/zap-cliente/scripts/fundo-conversa.py \
        crates/zap-cliente/assets/imagens/fundo-conversa.webp
"""

import argparse
import math
import random

from PIL import Image, ImageDraw

LARGURA, ALTURA = 540, 960
# Desenha em escala maior e reduz no fim, para o traço sair suavizado.
ESCALA = 4
# Células dos desenhos pequenos (27 x 48); as duas grades dividem a imagem por inteiro, para emendar.
CELULA_X, CELULA_Y = 20, 20
# Grade dos desenhos grandes (6 x 10).
CELULA_GRANDE_X, CELULA_GRANDE_Y = 90, 96
ALFA = 15
TRACO = 2.2
SEMENTE = 20261215


def balao(d: ImageDraw.ImageDraw, lado: float, traco: int) -> None:
    """Balão de conversa arredondado com a ponta embaixo, à esquerda."""
    m = traco
    d.rounded_rectangle((m, m, lado - m, lado * 0.72), radius=lado * 0.22, outline=255, width=traco)
    base = lado * 0.72
    d.line(
        [(lado * 0.26, base - traco / 2), (lado * 0.2, lado - m), (lado * 0.46, base - traco / 2)],
        fill=255,
        width=traco,
        joint="curve",
    )


def circulo(d: ImageDraw.ImageDraw, lado: float, traco: int) -> None:
    d.ellipse((traco, traco, lado - traco, lado - traco), outline=255, width=traco)


def quadrado(d: ImageDraw.ImageDraw, lado: float, traco: int) -> None:
    m = lado * 0.12
    d.rounded_rectangle((m, m, lado - m, lado - m), radius=lado * 0.2, outline=255, width=traco)


def cruz(d: ImageDraw.ImageDraw, lado: float, traco: int) -> None:
    c = lado / 2
    r = lado * 0.32
    d.line([(c - r, c), (c + r, c)], fill=255, width=traco)
    d.line([(c, c - r), (c, c + r)], fill=255, width=traco)


def onda(d: ImageDraw.ImageDraw, lado: float, traco: int) -> None:
    pontos = [
        (lado * 0.1 + i * lado * 0.8 / 40, lado / 2 + math.sin(i / 40 * 2 * math.pi) * lado * 0.18)
        for i in range(41)
    ]
    d.line(pontos, fill=255, width=traco, joint="curve")


def pontos(d: ImageDraw.ImageDraw, lado: float, traco: int) -> None:
    r = traco * 1.1
    for i in range(3):
        x = lado * (0.25 + 0.25 * i)
        d.ellipse((x - r, lado / 2 - r, x + r, lado / 2 + r), fill=255)


def estrela(d: ImageDraw.ImageDraw, lado: float, traco: int) -> None:
    c, r1, r2 = lado / 2, lado * 0.44, lado * 0.19
    vertices = [
        (c + (r1 if i % 2 == 0 else r2) * math.sin(i * math.pi / 5),
         c - (r1 if i % 2 == 0 else r2) * math.cos(i * math.pi / 5))
        for i in range(10)
    ]
    d.polygon(vertices, outline=255, width=traco)


def coracao(d: ImageDraw.ImageDraw, lado: float, traco: int) -> None:
    pontos_ = []
    for i in range(61):
        t = i / 60 * 2 * math.pi
        x = 16 * math.sin(t) ** 3
        y = 13 * math.cos(t) - 5 * math.cos(2 * t) - 2 * math.cos(3 * t) - math.cos(4 * t)
        pontos_.append((lado / 2 + x * lado / 38, lado / 2 - y * lado / 38))
    d.line(pontos_, fill=255, width=traco, joint="curve")


def envelope(d: ImageDraw.ImageDraw, lado: float, traco: int) -> None:
    m, topo, base = lado * 0.1, lado * 0.24, lado * 0.76
    d.rounded_rectangle((m, topo, lado - m, base), radius=lado * 0.06, outline=255, width=traco)
    d.line([(m, topo), (lado / 2, lado * 0.52), (lado - m, topo)], fill=255, width=traco, joint="curve")


def nota(d: ImageDraw.ImageDraw, lado: float, traco: int) -> None:
    r = lado * 0.13
    for cx, cy in ((lado * 0.3, lado * 0.75), (lado * 0.72, lado * 0.66)):
        d.ellipse((cx - r, cy - r * 0.8, cx + r, cy + r * 0.8), fill=255)
    d.line([(lado * 0.3 + r, lado * 0.75), (lado * 0.3 + r, lado * 0.22),
            (lado * 0.72 + r, lado * 0.13), (lado * 0.72 + r, lado * 0.66)], fill=255, width=traco)


def lua(d: ImageDraw.ImageDraw, lado: float, traco: int) -> None:
    d.arc((lado * 0.12, lado * 0.12, lado * 0.88, lado * 0.88), 60, 300, fill=255, width=traco)
    d.arc((lado * 0.3, lado * 0.18, lado * 0.86, lado * 0.82), 75, 285, fill=255, width=traco)


def raio(d: ImageDraw.ImageDraw, lado: float, traco: int) -> None:
    d.line([(lado * 0.58, lado * 0.08), (lado * 0.3, lado * 0.54), (lado * 0.56, lado * 0.5),
            (lado * 0.4, lado * 0.92)], fill=255, width=traco, joint="curve")


def gota(d: ImageDraw.ImageDraw, lado: float, traco: int) -> None:
    d.arc((lado * 0.24, lado * 0.36, lado * 0.76, lado * 0.88), -30, 210, fill=255, width=traco)
    d.line([(lado * 0.28, lado * 0.49), (lado / 2, lado * 0.1), (lado * 0.72, lado * 0.49)],
           fill=255, width=traco, joint="curve")


FORMAS = [balao, balao, circulo, quadrado, cruz, onda, pontos, estrela, coracao, envelope, nota, lua, raio, gota]


def colar(mascara: Image.Image, forma, lado: float, angulo: float, x: float, y: float, traco: int) -> None:
    """Desenha a forma girada em (x, y) e nas cópias deslocadas de uma largura ou altura, para a
    borda emendar quando o cliente repete a imagem."""
    larg, alt = mascara.size
    peca = Image.new("L", (math.ceil(lado), math.ceil(lado)), 0)
    forma(ImageDraw.Draw(peca), lado, traco)
    peca = peca.rotate(angulo, resample=Image.Resampling.BICUBIC, expand=True)
    for dx in (-larg, 0, larg):
        for dy in (-alt, 0, alt):
            mascara.paste(255, (round(x - peca.width / 2 + dx), round(y - peca.height / 2 + dy)), peca)


def gerar() -> Image.Image:
    sorteio = random.Random(SEMENTE)
    larg, alt = LARGURA * ESCALA, ALTURA * ESCALA
    mascara = Image.new("L", (larg, alt), 0)
    traco = round(TRACO * ESCALA)
    # Primeiro os desenhos grandes, numa grade larga; os pequenos preenchem as células que não
    # caem perto deles, para os tamanhos se misturarem sem encostar.
    grandes = []
    for gy in range(ALTURA // CELULA_GRANDE_Y):
        for gx in range(LARGURA // CELULA_GRANDE_X):
            lado = sorteio.uniform(40, 54)
            x = (gx + 0.5 * (gy % 2) + sorteio.uniform(0.25, 0.75)) * CELULA_GRANDE_X
            y = (gy + sorteio.uniform(0.25, 0.75)) * CELULA_GRANDE_Y
            grandes.append((x % LARGURA, y % ALTURA, lado))
            colar(mascara, sorteio.choice(FORMAS), lado * ESCALA, sorteio.uniform(-25, 25),
                  x * ESCALA, y * ESCALA, round(traco * 1.15))
    for gy in range(ALTURA // CELULA_Y):
        for gx in range(LARGURA // CELULA_X):
            lado = sorteio.uniform(11, 21)
            x = (gx + 0.5 * (gy % 2) + sorteio.uniform(0.2, 0.8)) * CELULA_X
            y = (gy + sorteio.uniform(0.2, 0.8)) * CELULA_Y

            def perto(g: tuple) -> bool:
                dx = min(abs(x % LARGURA - g[0]), LARGURA - abs(x % LARGURA - g[0]))
                dy = min(abs(y % ALTURA - g[1]), ALTURA - abs(y % ALTURA - g[1]))
                return math.hypot(dx, dy) < (g[2] + lado) / 2 + 2

            if any(perto(g) for g in grandes):
                continue
            colar(mascara, sorteio.choice(FORMAS), lado * ESCALA, sorteio.uniform(-30, 30),
                  x * ESCALA, y * ESCALA, traco)
    mascara = mascara.resize((LARGURA, ALTURA), Image.Resampling.LANCZOS)
    alfa = mascara.point(lambda v: v * ALFA // 255)
    imagem = Image.new("RGBA", (LARGURA, ALTURA), (255, 255, 255, 0))
    imagem.putalpha(alfa)
    return imagem


def main() -> None:
    args = argparse.ArgumentParser(description=(__doc__ or "").splitlines()[0])
    args.add_argument("saida", help="arquivo .webp a gravar")
    destino = args.parse_args().saida
    gerar().save(destino, "WEBP", lossless=True, method=6)


if __name__ == "__main__":
    main()
