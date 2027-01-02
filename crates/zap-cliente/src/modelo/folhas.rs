//! As páginas do PDF uma embaixo da outra no visualizador: onde cada uma fica, quais estão à
//! vista e para onde a rolagem vai quando o zoom muda.

use std::ops::Range;

/// Largura da página sem zoom, quando a janela deixa.
const MAIOR_LARGURA: f32 = 900.;
/// Espaço em volta das páginas e entre elas.
const FOLGA: f32 = 12.;
const ZOOM_MAX: f32 = 4.;

/// As páginas na largura da área, já com o zoom. Há ao menos uma.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Folhas {
    area: (f32, f32),
    /// Largura das páginas sem o zoom.
    pub largura: f32,
    pub zoom: f32,
    /// De onde a onde vai cada página na vertical.
    pub faixas: Vec<Range<f32>>,
}

impl Folhas {
    pub(crate) fn novas(tamanhos: &[(f32, f32)], area: (f32, f32), zoom: f32) -> Self {
        let largura = (area.0 - 2. * FOLGA).clamp(1., MAIOR_LARGURA);
        let mut topo = FOLGA * zoom;
        let faixas = tamanhos
            .iter()
            .map(|(l, a)| {
                let faixa = topo..topo + largura * zoom * a / l;
                topo = faixa.end + FOLGA * zoom;
                faixa
            })
            .collect();
        Self {
            area,
            largura,
            zoom,
            faixas,
        }
    }

    /// Largura e altura de tudo o que rola: ao menos a área.
    pub(crate) fn tamanho(&self) -> (f32, f32) {
        let altura = self.faixas.last().map_or(0., |f| f.end) + FOLGA * self.zoom;
        (
            ((self.largura + 2. * FOLGA) * self.zoom).max(self.area.0),
            altura.max(self.area.1),
        )
    }

    /// Onde as páginas começam na horizontal: elas ficam no meio.
    pub(crate) fn esquerda(&self) -> f32 {
        (self.tamanho().0 - self.largura * self.zoom) / 2.
    }

    /// As páginas à vista com a rolagem em `topo`.
    pub(crate) fn a_vista(&self, topo: f32) -> Range<usize> {
        let primeira = self.passadas(topo);
        let fim = topo + self.area.1;
        let seguinte = self.faixas.partition_point(|f| f.start < fim);
        primeira..seguinte.max(primeira + 1)
    }

    /// As que ficam desenhadas: as à vista e uma vizinha de cada lado.
    pub(crate) fn proximas(&self, topo: f32) -> Range<usize> {
        let Range { start, end } = self.a_vista(topo);
        start.saturating_sub(1)..(end + 1).min(self.faixas.len())
    }

    /// A página que se está lendo: a do meio da área, a primeira antes de rolar e a última no fim.
    pub(crate) fn atual(&self, topo: f32) -> usize {
        if topo <= 0. {
            return 0;
        }
        // A rolagem para numa fração de pixel.
        if topo + self.area.1 >= self.tamanho().1 - 1. {
            return self.faixas.len() - 1;
        }
        self.passadas(topo + self.area.1 / 2.)
    }

    /// Quantas páginas acabam antes deste ponto, sem contar a última.
    fn passadas(&self, ponto: f32) -> usize {
        self.faixas
            .partition_point(|f| f.end <= ponto)
            .min(self.faixas.len() - 1)
    }

    /// O zoom multiplicado por `vezes` e a rolagem que deixa parado o que está em `ponto`, medido
    /// a partir do centro da área.
    pub(crate) fn aproximar(
        &self,
        vezes: f32,
        ponto: (f32, f32),
        rolagem: (f32, f32),
    ) -> (f32, (f32, f32)) {
        let zoom = (self.zoom * vezes).clamp(1., ZOOM_MAX);
        let razao = zoom / self.zoom;
        let largura = |zoom: f32| ((self.largura + 2. * FOLGA) * zoom).max(self.area.0);
        let (x, y) = (self.area.0 / 2. + ponto.0, self.area.1 / 2. + ponto.1);
        // Na horizontal as páginas crescem a partir do meio do que rola.
        let do_meio = rolagem.0 + x - largura(self.zoom) / 2.;
        (
            zoom,
            (
                (do_meio * razao + largura(zoom) / 2. - x).clamp(0., largura(zoom) - self.area.0),
                ((rolagem.1 + y) * razao - y).max(0.),
            ),
        )
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    /// Três páginas de 100 x 200 numa área de 124 x 100: cada uma com 100 de largura, em 12..212,
    /// 224..424 e 436..636, e o fim em 648.
    fn tres(zoom: f32) -> Folhas {
        Folhas::novas(&[(100., 200.); 3], (124., 100.), zoom)
    }

    #[test]
    fn so_as_paginas_a_vista_e_as_vizinhas_ficam_desenhadas() {
        let f = tres(1.);
        assert_eq!(f.tamanho(), (124., 648.));
        assert_eq!((f.a_vista(0.), f.proximas(0.)), (0..1, 0..2));
        assert_eq!(f.a_vista(150.), 0..2);
        assert_eq!((f.a_vista(548.), f.proximas(548.)), (2..3, 1..3));
    }

    #[test]
    fn pagina_lida_e_a_do_meio_e_no_fim_a_ultima() {
        let f = tres(1.);
        assert_eq!((f.atual(0.), f.atual(200.), f.atual(548.)), (0, 1, 2));
        // Páginas curtas: no fim, quem está no meio da área não é a última.
        let curtas = Folhas::novas(&[(100., 20.); 9], (124., 100.), 1.);
        assert_eq!(curtas.atual(curtas.tamanho().1 - 100.), 8);
    }

    #[test]
    fn documento_menor_que_a_area_comeca_na_primeira() {
        let f = Folhas::novas(&[(100., 20.); 2], (1000., 800.), 1.);
        assert_eq!(f.largura, 900.);
        assert_eq!((f.esquerda(), f.atual(0.), f.a_vista(0.)), (50., 0, 0..2));
    }

    #[test]
    fn zoom_mantem_o_ponto_sob_o_cursor() {
        let (antes, rolagem, ponto) = (tres(2.), (60., 300.), (20., -10.));
        let (zoom, nova) = antes.aproximar(1.25, ponto, rolagem);
        let depois = tres(zoom);
        let na_pagina = |f: &Folhas, r: (f32, f32)| {
            (
                (r.0 + 62. + ponto.0 - f.esquerda()) / f.zoom,
                (r.1 + 50. + ponto.1) / f.zoom,
            )
        };
        let (a, d) = (na_pagina(&antes, rolagem), na_pagina(&depois, nova));
        assert!((a.0 - d.0).abs() < 0.01 && (a.1 - d.1).abs() < 0.01);
    }

    #[test]
    fn zoom_tem_limite_e_afastar_tudo_volta_a_largura_da_janela() {
        let f = tres(1.);
        assert_eq!(f.aproximar(100., (0., 0.), (0., 0.)).0, 4.);
        let (zoom, (x, _)) = tres(4.).aproximar(0.01, (0., 0.), (190., 500.));
        assert_eq!((zoom, x), (1., 0.));
    }
}
