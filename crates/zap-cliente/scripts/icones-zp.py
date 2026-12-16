"""Gera os ícones zp-* desenhados do zero com formas geométricas simples.

Desenho numa grade de 24 unidades; o SVG sai no padrão dos ms-* (viewBox 0 -960 960 960, 48x48),
com um grupo que escala a grade de 24 para 960. Recortes por <mask>. Monocromático: o cliente pinta
pela máscara alfa.
Uso, a partir da raiz do repositório:

    python3 crates/zap-cliente/scripts/icones-zp.py crates/zap-cliente/assets/icones
"""
import math
import os
import sys

SW = 2.0  # traço padrão


def num(v):
    s = f'{v:.3f}'.rstrip('0').rstrip('.')
    return '0' if s in ('-0', '') else s


def pts(*ps):
    return ' '.join(f'{num(x)},{num(y)}' for x, y in ps)


# ---------- primitivas (cor: '#000' desenha, '#fff'/'#000' dentro da máscara) ----------
def traco(d, w=SW, cor='#000', cap='round'):
    return (f'<path d="{d}" fill="none" stroke="{cor}" stroke-width="{num(w)}" '
            f'stroke-linecap="{cap}" stroke-linejoin="round"/>')


def cheio(d, cor='#000', contorno=0.0):
    extra = (f' stroke="{cor}" stroke-width="{num(contorno)}" stroke-linejoin="round"'
             if contorno else '')
    return f'<path d="{d}" fill="{cor}"{extra}/>'


def circulo(cx, cy, r, cor='#000'):
    return f'<circle cx="{num(cx)}" cy="{num(cy)}" r="{num(r)}" fill="{cor}"/>'


def anel(cx, cy, r, w=SW, cor='#000'):
    return (f'<circle cx="{num(cx)}" cy="{num(cy)}" r="{num(r)}" fill="none" stroke="{cor}" '
            f'stroke-width="{num(w)}"/>')


def linha(x1, y1, x2, y2, w=SW, cor='#000'):
    return traco(f'M{pts((x1, y1))}L{pts((x2, y2))}', w, cor)


def polar(cx, cy, r, graus):
    """Ponto no círculo; graus no sentido matemático (anti-horário, 0 = direita)."""
    a = math.radians(graus)
    return cx + r * math.cos(a), cy - r * math.sin(a)


def arco(cx, cy, r, de, ate):
    """Arco de `de` a `ate` graus, no sentido anti-horário."""
    x1, y1 = polar(cx, cy, r, de)
    x2, y2 = polar(cx, cy, r, ate)
    varre = (ate - de) % 360
    grande = 1 if varre > 180 else 0
    return f'M{pts((x1, y1))}A{num(r)},{num(r)} 0 {grande} 0 {pts((x2, y2))}'


def svg(corpo, cortes=None):
    """`corpo`: elementos desenhados; `cortes`: elementos que abrem buracos no corpo."""
    if cortes:
        mascara = ('<defs><mask id="m" maskUnits="userSpaceOnUse" x="-2" y="-2" width="28" '
                   f'height="28"><rect x="-2" y="-2" width="28" height="28" fill="#fff"/>'
                   f'{"".join(cortes)}</mask></defs>')
        dentro = f'{mascara}<g mask="url(#m)">{"".join(corpo)}</g>'
    else:
        dentro = ''.join(corpo)
    return ('<svg xmlns="http://www.w3.org/2000/svg" width="48" height="48" '
            f'viewBox="0 -960 960 960"><g transform="matrix(40 0 0 40 0 -960)">{dentro}</g></svg>\n')


# ---------- balão de conversa (ponta no canto de cima à esquerda) ----------
BAL_E, BAL_D, BAL_C, BAL_B, BAL_R = 4.0, 21.0, 5.0, 19.0, 2.2
PONTA = (1.6, 5.0)
PONTA_BASE = 9.4  # onde a diagonal da ponta encontra o lado esquerdo


def balao_d(abre_em=None):
    """Contorno (linha de centro). `abre_em` = (x no topo, y na direita): deixa o canto de cima à
    direita aberto, para o ponto de não lida."""
    e, d, c, b, r = BAL_E, BAL_D, BAL_C, BAL_B, BAL_R
    if abre_em:
        xt, yd = abre_em
        return (f'M{pts((xt, c))}H{num(PONTA[0])}L{pts((e, PONTA_BASE))}V{num(b - r)}'
                f'A{num(r)},{num(r)} 0 0 0 {pts((e + r, b))}H{num(d - r)}'
                f'A{num(r)},{num(r)} 0 0 0 {pts((d, b - r))}V{num(yd)}')
    return (f'M{pts(PONTA)}H{num(d - r)}A{num(r)},{num(r)} 0 0 1 {pts((d, c + r))}'
            f'V{num(b - r)}A{num(r)},{num(r)} 0 0 1 {pts((d - r, b))}H{num(e + r)}'
            f'A{num(r)},{num(r)} 0 0 1 {pts((e, b - r))}V{num(PONTA_BASE)}Z')


def balao_cheio():
    return cheio(balao_d(), contorno=SW)


CX_BAL, CY_BAL = (BAL_E + BAL_D) / 2, (BAL_C + BAL_B) / 2  # 12.5, 12


def linhas_conversa(cor='#000'):
    return [linha(8, 10, 17, 10, cor=cor), linha(8, 13.8, 13.6, 13.8, cor=cor)]


def mais(cx, cy, meio, w=SW, cor='#000'):
    return [linha(cx - meio, cy, cx + meio, cy, w, cor), linha(cx, cy - meio, cx, cy + meio, w, cor)]


def xis(cx, cy, meio, w=SW, cor='#000'):
    return [linha(cx - meio, cy - meio, cx + meio, cy + meio, w, cor),
            linha(cx - meio, cy + meio, cx + meio, cy - meio, w, cor)]


def interrogacao(cx, cy, cor='#000'):
    # gancho: meia volta em cima e a haste descendo até o meio
    d = (f'M{pts((cx - 2.3, cy - 2.2))}A2.3,2.3 0 1 1 {pts((cx + 1.0, cy - 0.1))}'
         f'C{pts((cx + 0.2, cy + 0.35), (cx, cy + 0.9), (cx, cy + 1.6))}')
    return [traco(d, 1.9, cor), circulo(cx, cy + 4.3, 1.15, cor)]


def exclamacao(cx, cy, cor='#000'):
    return [linha(cx, cy - 3.6, cx, cy + 1.0, 2.1, cor), circulo(cx, cy + 4.0, 1.2, cor)]


# ---------- status (anel em três arcos) ----------
ST_CX, ST_CY, ST_R = 12.0, 12.0, 9.8
FOLGA = 14  # meia folga, em graus, entre os arcos


def arcos_status(sem_direita=False):
    out = []
    for centro in (150, 270, 30):  # esquerda-alto, baixo, direita-alto
        de, ate = centro - 60 + FOLGA, centro + 60 - FOLGA
        if sem_direita and centro == 30:
            de, ate = -18, 8  # resta só um toco à direita
        out.append(traco(arco(ST_CX, ST_CY, ST_R, de, ate)))
    return out


# ---------- canais (balão redondo, ponta embaixo à esquerda) ----------
CA_CX, CA_CY, CA_R = 12.1, 11.9, 9.1


def balao_redondo_d():
    a1, a2 = 205, 245  # onde a ponta sai do círculo
    p1 = polar(CA_CX, CA_CY, CA_R, a1)
    p2 = polar(CA_CX, CA_CY, CA_R, a2)
    ponta = (2.5, 21.5)
    return (f'M{pts(p2)}A{num(CA_R)},{num(CA_R)} 0 1 0 {pts(p1)}'
            f'L{pts(ponta)}Z')


def ondas(cor='#000'):
    return [circulo(CA_CX, CA_CY, 1.35, cor),
            traco(arco(CA_CX, CA_CY, 4.3, 145, 215), SW, cor),
            traco(arco(CA_CX, CA_CY, 4.3, -35, 35), SW, cor)]


# ---------- figurinha (quadrado arredondado com a ponta descolando) ----------
FG_E, FG_D, FG_C, FG_B, FG_R = 3.3, 20.7, 3.3, 20.7, 5.0
FG_DOBRA = 8.0  # distância da dobra ao canto


def figurinha_d():
    e, d, c, b, r = FG_E, FG_D, FG_C, FG_B, FG_R
    yd, xb = b - FG_DOBRA, d - FG_DOBRA
    return (f'M{pts((d, yd))}V{num(c + r)}A{num(r)},{num(r)} 0 0 0 {pts((d - r, c))}'
            f'H{num(e + r)}A{num(r)},{num(r)} 0 0 0 {pts((e, c + r))}V{num(b - r)}'
            f'A{num(r)},{num(r)} 0 0 0 {pts((e + r, b))}H{num(xb)}'
            f'C{pts((xb + 4.2, b), (d, yd + 4.2), (d, yd))}')


def dobra_d():
    xb, yd = FG_D - FG_DOBRA, FG_B - FG_DOBRA
    return f'M{pts((xb, FG_B))}C{pts((xb, yd + 3.4), (xb + 1.6, yd), (FG_D, yd))}'


def estrela_d(cx, cy, R, r):
    ps = []
    for i in range(10):
        g = 90 + i * 36
        ps.append(polar(cx, cy, R if i % 2 == 0 else r, g))
    return 'M' + 'L'.join(pts(p) for p in ps) + 'Z'


# ---------- comunidades ----------
def comunidades(cheia):
    corpo_c = ('M6.4,18.2V16.4C6.4,14.4 8.6,13.2 12,13.2C15.4,13.2 17.6,14.4 17.6,16.4V18.2'
               'Q17.6,18.4 17.4,18.4H6.6Q6.4,18.4 6.4,18.2Z')
    lado_e = 'M0.4,19.4V16.4C0.4,15 1.6,14 3.6,14C4.6,14 5.4,14.2 6,14.6V19.4Z'
    lado_d = 'M23.6,19.4V16.4C23.6,15 22.4,14 20.4,14C19.4,14 18.6,14.2 18,14.6V19.4Z'
    cortes = []
    lados = [cheio(lado_e), cheio(lado_d), circulo(3.9, 9.6, 2.4), circulo(20.1, 9.6, 2.4)]
    # os de trás ficam vazados em volta do corpo do meio
    cortes += [traco(corpo_c, 3.4 if cheia else 5.4, '#000'), cheio(corpo_c, '#000'),
               circulo(12, 7.0, 4.6, '#000')]
    if cheia:
        frente = [cheio(corpo_c, contorno=SW), circulo(12, 6.6, 3.5)]
    else:
        frente = [traco(corpo_c, SW), anel(12, 7.0, 2.6)]
    # o corte do corpo do meio não pode apagar a frente: frente fica fora da máscara
    return svg_dupla(lados, cortes, frente)


def svg_dupla(atras, cortes, frente):
    mascara = ('<defs><mask id="m" maskUnits="userSpaceOnUse" x="-2" y="-2" width="28" '
               f'height="28"><rect x="-2" y="-2" width="28" height="28" fill="#fff"/>'
               f'{"".join(cortes)}</mask></defs>')
    return ('<svg xmlns="http://www.w3.org/2000/svg" width="48" height="48" '
            f'viewBox="0 -960 960 960"><g transform="matrix(40 0 0 40 0 -960)">{mascara}'
            f'<g mask="url(#m)">{"".join(atras)}</g>{"".join(frente)}</g></svg>\n')


def gerar():
    z = {}
    # balões
    z['zp-conversa'] = svg([traco(balao_d())] + linhas_conversa())
    z['zp-conversa-cheia'] = svg([balao_cheio()], linhas_conversa())
    z['zp-conversa-nova'] = svg([balao_cheio()], mais(CX_BAL, CY_BAL, 3.4))
    z['zp-conversa-erro'] = svg([traco(balao_d())] + xis(CX_BAL, CY_BAL, 2.5))
    z['zp-conversa-ajuda'] = svg([traco(balao_d())] + interrogacao(CX_BAL, CY_BAL - 0.6))
    z['zp-conversa-alerta'] = svg([traco(balao_d())] + exclamacao(CX_BAL, CY_BAL - 0.6))
    z['zp-conversa-nao-lida'] = svg([traco(balao_d(abre_em=(14.6, 11.2))),
                                     circulo(19.6, 4.6, 2.9)] + linhas_conversa())
    # pontos de menu
    z['zp-mais-vertical'] = svg([circulo(12, y, 2.05) for y in (5.8, 12, 18.2)])
    z['zp-mais-horizontal'] = svg([circulo(x, 12, 2.05) for x in (5.8, 12, 18.2)])
    # tiques
    z['zp-tique-duplo'] = svg([traco('M2.9,12.9L6.8,16.8L14.7,6.9'),
                               traco('M10.6,15.9L11.7,16.9L20.4,6.6')])
    # status
    z['zp-status'] = svg(arcos_status() + [anel(ST_CX, ST_CY, 4.9)])
    z['zp-status-cheio'] = svg(arcos_status() + [circulo(ST_CX, ST_CY, 6.0)])
    z['zp-status-adicionar'] = svg(arcos_status(sem_direita=True) + [anel(ST_CX, ST_CY, 4.9)]
                                   + mais(19.6, 4.4, 2.9))
    z['zp-status-pendente'] = svg([traco('M8.6,2.7H15.4C19.9,2.7 21.3,4.1 21.3,8.6V15.4C21.3,19.9 '
                                         '19.9,21.3 15.4,21.3H8.6C4.1,21.3 2.7,19.9 2.7,15.4V8.6'
                                         'C2.7,4.1 4.1,2.7 8.6,2.7Z', 2.4),
                                   traco('M12,6.9V13.1H16', 2.4)])
    # canais
    z['zp-canais'] = svg([traco(balao_redondo_d())] + ondas())
    z['zp-canais-cheio'] = svg([cheio(balao_redondo_d(), contorno=SW)], ondas())
    # comunidades
    z['zp-comunidades'] = comunidades(False)
    z['zp-comunidades-cheia'] = comunidades(True)
    # enquete
    z['zp-enquete'] = svg([linha(5.8, 5.8, 13.2, 5.8, 3.6), linha(5.8, 11.8, 18.2, 11.8, 3.6),
                           linha(5.8, 17.8, 9.2, 17.8, 3.6)])
    # figurinhas
    z['zp-figurinha'] = svg([traco(figurinha_d()), traco(dobra_d())])
    z['zp-figurinha-rosto'] = svg([traco(figurinha_d()), traco(dobra_d()),
                                   circulo(9.2, 9.0, 1.35), circulo(14.8, 9.0, 1.35),
                                   traco('M7.4,13.4Q9.6,15.8 12.7,15.2')])
    z['zp-figurinha-nova'] = svg([cheio(figurinha_d() + 'Z', contorno=SW)],
                                 [traco(dobra_d(), 1.6)] + mais(11.2, 11.2, 3.2))
    # estrela riscada
    estrela = traco(estrela_d(12, 12.9, 9.0, 4.3))
    risco = linha(3.8, 2.8, 20.8, 20.8)
    z['zp-estrela-riscada'] = svg_dupla([estrela], [linha(3.8, 2.8, 20.8, 20.8, 5.0, '#000')],
                                        [risco])
    # mensagens temporárias
    pontos = [circulo(*polar(12, 12, 9.0, g), rr) for g, rr in
              ((62, 1.05), (32, 1.2), (2, 1.3), (-28, 1.2), (-58, 1.05))]
    agulha = traco('M11.3,12.9L15.9,7.3', 2.0)
    z['zp-temporarias'] = svg([traco(arco(12, 12, 9.0, 90, 270)), agulha,
                               circulo(11.3, 12.9, 1.25)] + pontos)
    # responder em particular
    z['zp-responder-particular'] = svg([
        anel(10, 7.4, 2.9),
        traco('M10.2,13.4C6.2,13.4 3.6,15 3.6,17.1V18.6H8.6'),
        traco('M15.6,13.4L12.6,16.4L15.6,19.4'),
        traco('M12.8,16.4H18.2C19.9,16.4 21,17.6 21,19.4V20.4'),
    ])
    # calendário com lupa
    z['zp-calendario-busca'] = svg([
        traco('M11,19.5H6A2,2 0 0 1 4,17.5V6.6A2,2 0 0 1 6,4.6H18A2,2 0 0 1 20,6.6V11'),
        linha(4, 9.2, 20, 9.2), linha(8, 2.6, 8, 6.2), linha(16, 2.6, 16, 6.2),
        anel(16.4, 16.4, 3.4), linha(18.9, 18.9, 21.2, 21.2),
    ])
    # imagem sobre imagem (sair para o canto)
    z['zp-janela-flutuante'] = svg([
        traco('M3,9V5.2A1.7,1.7 0 0 1 4.7,3.5H11'),
        cheio('M15.4,3.3H19.9A1.6,1.6 0 0 1 21.5,4.9V7.6A1.6,1.6 0 0 1 19.9,9.2H15.4'
              'A1.6,1.6 0 0 1 13.8,7.6V4.9A1.6,1.6 0 0 1 15.4,3.3Z'),
        traco('M21,12.6V18.6A1.7,1.7 0 0 1 19.3,20.3H12.4'),
        traco('M3.4,19.4L8.2,14.6'), traco('M3.6,14.4H8.4V19.2'),
    ])
    # marcas brancas que o cliente pinta sobre a folha colorida (mesmo quadro da folha: x 4..20,
    # y 2..22)
    z['zp-folha-tabela'] = svg([
        '<rect x="7.7" y="12.5" width="8.6" height="5.8" rx="0.8" fill="none" stroke="#000" '
        'stroke-width="1.2"/>',
        linha(7.7, 15.4, 16.3, 15.4, 1.2), linha(10.6, 12.5, 10.6, 18.3, 1.2),
    ])
    # a dobra da folha, pintada em branco translúcido por cima do recorte da folha do Material
    z['zp-folha-dobra'] = svg([cheio('M13.7,3.3L18.7,8.3H14.5Q13.7,8.3 13.7,7.5Z')])
    z['zp-folha-apresentacao'] = svg([
        '<rect x="7.9" y="12.5" width="8.2" height="5.9" rx="0.9" fill="none" stroke="#000" '
        'stroke-width="1.1"/>',
        cheio('M11.1,13.9L13.7,15.45L11.1,17Z', contorno=0.5),
    ])
    z['zp-folha-linhas'] = svg([linha(7.9, 12.7, 16.1, 12.7, 1.15), linha(7.9, 15.0, 16.1, 15.0, 1.15),
                                linha(7.9, 17.3, 13.2, 17.3, 1.15)])
    # real (R$) num círculo
    z['zp-real'] = svg([
        anel(12, 12, 9.6),
        traco('M7,16V8H9.6A2.05,2.05 0 0 1 9.6,12.1H7', 1.45), traco('M9.5,12.1L11,16', 1.45),
        traco('M17.6,9.6C17.3,8.8 16.6,8.3 15.7,8.3C14.6,8.3 13.9,8.9 13.9,9.8C13.9,11.9 17.7,11.1 '
              '17.7,13.7C17.7,14.9 16.9,15.6 15.7,15.6C14.8,15.6 14.1,15.2 13.7,14.4', 1.45),
        linha(15.7, 6.9, 15.7, 17, 1.4),
    ])
    # ligação de vídeo feita e recebida: a câmera cheia com a seta vazada no corpo
    corpo = cheio('M4.4,5.2H14.6A2.2,2.2 0 0 1 16.8,7.4V16.6A2.2,2.2 0 0 1 14.6,18.8H4.4'
                  'A2.2,2.2 0 0 1 2.2,16.6V7.4A2.2,2.2 0 0 1 4.4,5.2Z')
    lente = cheio('M17.8,10.2L21.2,7.6Q22,7.1 22,8V16Q22,16.9 21.2,16.4L17.8,13.8Z')
    z['zp-ligacao-video-feita'] = svg([corpo, lente], [
        traco('M6.2,15.4L12.4,9.2', 1.9, '#000'), traco('M8.4,9.2H12.4V13.2', 1.9, '#000')])
    z['zp-ligacao-video-recebida'] = svg([corpo, lente], [
        traco('M12.4,9.2L6.2,15.4', 1.9, '#000'), traco('M6.2,11.4V15.4H10.2', 1.9, '#000')])
    return z


if __name__ == '__main__':
    pasta = sys.argv[1]
    for nome, conteudo in gerar().items():
        with open(os.path.join(pasta, nome + '.svg'), 'w') as f:
            f.write(conteudo)
        print(nome)
