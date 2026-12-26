//! Medidas do visualizador de mídia: a foto e o vídeo dentro da janela e a faixa de miniaturas.

use std::ops::Range;

/// O vídeo no tamanho dele quando cabe na área; maior que ela (ou com `ampliar`, na tela cheia),
/// encosta na borda sem mudar a proporção.
pub(crate) fn caber(video: (f32, f32), area: (f32, f32), ampliar: bool) -> (f32, f32) {
    if video.0 <= 0. || video.1 <= 0. {
        return area;
    }
    let mut escala = (area.0 / video.0).min(area.1 / video.1);
    if !ampliar {
        escala = escala.min(1.);
    }
    (video.0 * escala, video.1 * escala)
}

/// Quais itens a faixa de miniaturas mostra quando cabem `cabem`: o atual no meio, e nas pontas
/// a faixa encosta no começo ou no fim.
pub(crate) fn faixa(total: usize, atual: usize, cabem: usize) -> Range<usize> {
    let quantos = cabem.max(1).min(total);
    let inicio = atual.saturating_sub(quantos / 2).min(total - quantos);
    inicio..inicio + quantos
}

/// Quantas vezes a foto cresce além do tamanho em que encosta na borda da área.
const ZOOM_MAX: f32 = 4.;
/// Linhas que um clique da roda manda, e quanto ele aproxima.
const LINHAS_DO_CLIQUE: f32 = 3.;
pub(crate) const PASSO_DO_ZOOM: f32 = 1.25;

/// Quanto a roda aproxima ao andar `linhas` (para cima é positivo).
pub(crate) fn zoom_da_roda(linhas: f32) -> f32 {
    PASSO_DO_ZOOM.powf(linhas / LINHAS_DO_CLIQUE)
}

/// Como a foto aberta está na área: o zoom sobre o tamanho inicial e quanto o centro dela saiu
/// do centro da área.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Enquadramento {
    pub zoom: f32,
    pub desvio: (f32, f32),
}

impl Default for Enquadramento {
    fn default() -> Self {
        Self {
            zoom: 1.,
            desvio: (0., 0.),
        }
    }
}

impl Enquadramento {
    /// Muda o zoom sem tirar do lugar o que está em `ponto`, medido a partir do centro da área.
    pub(crate) fn aproximar(
        self,
        vezes: f32,
        ponto: (f32, f32),
        foto: (f32, f32),
        area: (f32, f32),
    ) -> Self {
        // A foto pequena abre no tamanho dela: o limite conta a partir da que encosta na borda.
        let encostada = caber(foto, area, true).0 / caber(foto, area, false).0;
        let zoom = (self.zoom * vezes).clamp(1., ZOOM_MAX * encostada.max(1.));
        let razao = zoom / self.zoom;
        Self {
            zoom,
            desvio: (
                ponto.0 - (ponto.0 - self.desvio.0) * razao,
                ponto.1 - (ponto.1 - self.desvio.1) * razao,
            ),
        }
        .prender(foto, area)
    }

    pub(crate) fn mover(self, passo: (f32, f32), foto: (f32, f32), area: (f32, f32)) -> Self {
        Self {
            desvio: (self.desvio.0 + passo.0, self.desvio.1 + passo.1),
            ..self
        }
        .prender(foto, area)
    }

    /// Largura e altura da foto na tela.
    pub(crate) fn tamanho(self, foto: (f32, f32), area: (f32, f32)) -> (f32, f32) {
        let (l, a) = caber(foto, area, false);
        (l * self.zoom, a * self.zoom)
    }

    /// A borda da foto não passa da borda da área; o lado que cabe inteiro fica no meio.
    pub(crate) fn prender(self, foto: (f32, f32), area: (f32, f32)) -> Self {
        let (l, a) = self.tamanho(foto, area);
        let (x, y) = (((l - area.0) / 2.).max(0.), ((a - area.1) / 2.).max(0.));
        Self {
            desvio: (self.desvio.0.clamp(-x, x), self.desvio.1.clamp(-y, y)),
            ..self
        }
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    const AREA: (f32, f32) = (1000., 800.);
    /// Encosta na borda com 1000 x 500.
    const FOTO: (f32, f32) = (2000., 1000.);

    #[test]
    fn roda_para_cima_aproxima_e_para_baixo_desfaz() {
        assert!(zoom_da_roda(3.) > 1.);
        assert!((zoom_da_roda(3.) * zoom_da_roda(-3.) - 1.).abs() < 1e-5);
    }

    #[test]
    fn zoom_mantem_o_ponto_sob_o_cursor() {
        let antes = Enquadramento {
            zoom: 2.,
            desvio: (100., -50.),
        };
        let ponto = (200., 60.);
        let depois = antes.aproximar(1.25, ponto, FOTO, AREA);
        let na_foto = |e: Enquadramento| {
            (
                (ponto.0 - e.desvio.0) / e.zoom,
                (ponto.1 - e.desvio.1) / e.zoom,
            )
        };
        let (a, d) = (na_foto(antes), na_foto(depois));
        assert!((a.0 - d.0).abs() < 0.01 && (a.1 - d.1).abs() < 0.01);
    }

    #[test]
    fn zoom_tem_limite_e_afastar_tudo_centraliza() {
        let perto = Enquadramento::default().aproximar(100., (400., 0.), FOTO, AREA);
        assert_eq!(perto.zoom, 4.);
        assert_eq!(
            perto.aproximar(0.001, (400., 0.), FOTO, AREA),
            Enquadramento::default()
        );
    }

    #[test]
    fn foto_pequena_tambem_passa_da_area() {
        let pequena = (100., 80.);
        let e = Enquadramento::default();
        assert_eq!(e.tamanho(pequena, AREA), pequena);
        let perto = e.aproximar(1000., (0., 0.), pequena, AREA);
        assert_eq!(perto.tamanho(pequena, AREA), (4000., 3200.));
    }

    #[test]
    fn arrasto_para_na_borda_da_foto() {
        // Com 2x, a foto tem 2000 x 1000: sobram 500 de cada lado e 100 em cima e embaixo.
        let e = Enquadramento {
            zoom: 2.,
            desvio: (0., 0.),
        };
        assert_eq!(e.mover((30., -20.), FOTO, AREA).desvio, (30., -20.));
        assert_eq!(e.mover((900., -900.), FOTO, AREA).desvio, (500., -100.));
    }

    #[test]
    fn foto_que_cabe_inteira_nao_sai_do_meio() {
        let e = Enquadramento::default().mover((50., 50.), FOTO, AREA);
        assert_eq!(e.desvio, (0., 0.));
    }

    #[test]
    fn video_que_cabe_fica_no_tamanho_dele() {
        assert_eq!(caber((640., 360.), (1200., 600.), false), (640., 360.));
    }

    #[test]
    fn video_maior_encosta_na_borda() {
        assert_eq!(caber((720., 1280.), (1200., 640.), false), (360., 640.));
        assert_eq!(caber((1920., 1080.), (960., 900.), false), (960., 540.));
    }

    #[test]
    fn tela_cheia_amplia() {
        assert_eq!(caber((640., 360.), (1920., 1080.), true), (1920., 1080.));
    }

    #[test]
    fn video_sem_medida_ocupa_a_area() {
        assert_eq!(caber((0., 0.), (800., 600.), false), (800., 600.));
    }

    #[test]
    fn faixa_poe_o_atual_no_meio() {
        assert_eq!(faixa(100, 50, 5), 48..53);
    }

    #[test]
    fn faixa_encosta_nas_pontas() {
        assert_eq!(faixa(100, 1, 5), 0..5);
        assert_eq!(faixa(100, 99, 5), 95..100);
        assert_eq!(faixa(3, 2, 5), 0..3);
    }
}
