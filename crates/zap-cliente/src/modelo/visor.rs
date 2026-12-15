//! Medidas do visualizador de mídia: o vídeo dentro da janela e a faixa de miniaturas.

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

#[cfg(test)]
mod testes {
    use super::*;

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
