//! Medidas da foto, do vídeo e do GIF no balão, iguais às do WhatsApp Web
//! (módulos `WAWebMessageCropping` e `WAWebMessageGif`).

/// Largura da foto ou do vídeo deitado (ou quadrado), e altura do GIF em pé.
pub(crate) const LADO: f32 = 330.;
/// Largura da foto ou do vídeo em pé.
const LARGURA_EM_PE: f32 = 240.;
/// Proporções (largura / altura) além das quais a mídia é cortada.
const MAIS_ALTA: f32 = 0.71;
const MAIS_LARGA: f32 = 4.;
/// Acima disso a legenda não cabe ao pé de uma foto estreita, e ela vira quadrada.
const LEGENDA_LONGA: usize = 500;

/// O que está dentro do balão: cada um tem a sua regra de corte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Quadro {
    Foto,
    Video,
    Gif,
}

/// Largura e altura no balão. O que passa do limite é cortado pelo meio, e mídia pequena é
/// ampliada. `legenda` é o número de caracteres do texto que vai embaixo.
pub(crate) fn caixa(tipo: Quadro, largura: u32, altura: u32, legenda: usize) -> (f32, f32) {
    let proporcao = (largura > 0 && altura > 0).then_some(largura as f32 / altura as f32);
    let Some(p) = proporcao else {
        return match tipo {
            Quadro::Foto | Quadro::Gif => (LADO, LADO),
            Quadro::Video => (LADO, LARGURA_EM_PE),
        };
    };
    match tipo {
        Quadro::Gif if p < 1. => ((LADO * p).max(LADO / MAIS_LARGA * 1.2), LADO),
        Quadro::Foto | Quadro::Video if p < 1. && legenda <= LEGENDA_LONGA => {
            (LARGURA_EM_PE, LARGURA_EM_PE / p.max(MAIS_ALTA))
        }
        Quadro::Foto | Quadro::Video if p < 1. => (LADO, LADO),
        _ => (LADO, LADO / p.min(MAIS_LARGA)),
    }
}

/// Foto ou vídeo que leva o selo HD no canto.
pub(crate) fn em_hd(tipo: Quadro, largura: u32, altura: u32) -> bool {
    let (maior, menor) = (largura.max(altura), largura.min(altura));
    match tipo {
        Quadro::Foto => maior >= 2560,
        Quadro::Video => menor >= 720 || (maior > 864 && menor >= 480),
        Quadro::Gif => false,
    }
}

/// Quantas vezes o GIF toca sozinho antes de parar no botão: o bastante para uns 5 segundos.
pub(crate) fn voltas_do_gif(segundos: u32) -> u32 {
    if segundos == 0 {
        return 1;
    }
    5_u32.div_ceil(segundos).clamp(1, 3)
}

#[cfg(test)]
mod testes {
    use super::*;

    fn perto((l, a): (f32, f32), esperado: (f32, f32)) {
        assert!(
            (l - esperado.0).abs() < 0.05 && (a - esperado.1).abs() < 0.05,
            "{l}x{a}, esperado {}x{}",
            esperado.0,
            esperado.1
        );
    }

    #[test]
    fn foto_em_pe_tem_240_de_largura_e_corta_o_que_passa() {
        // A medida da foto de 738x1600 no WhatsApp Web.
        perto(caixa(Quadro::Foto, 738, 1600, 80), (240., 338.03));
        perto(caixa(Quadro::Foto, 400, 2000, 0), (240., 338.03));
        perto(caixa(Quadro::Foto, 900, 1200, 0), (240., 320.));
    }

    #[test]
    fn foto_deitada_ou_quadrada_tem_330_de_largura() {
        perto(caixa(Quadro::Foto, 1080, 1080, 0), (330., 330.));
        perto(caixa(Quadro::Foto, 1600, 900, 0), (330., 185.62));
        perto(caixa(Quadro::Video, 1280, 720, 0), (330., 185.62));
        perto(caixa(Quadro::Foto, 3000, 500, 0), (330., 82.5));
    }

    #[test]
    fn foto_pequena_e_ampliada() {
        perto(caixa(Quadro::Foto, 100, 100, 0), (330., 330.));
        perto(caixa(Quadro::Foto, 60, 80, 0), (240., 320.));
    }

    #[test]
    fn sem_medida_usa_a_altura_padrao() {
        perto(caixa(Quadro::Foto, 0, 0, 0), (330., 330.));
        perto(caixa(Quadro::Video, 0, 0, 0), (330., 240.));
    }

    #[test]
    fn legenda_longa_deixa_a_foto_em_pe_quadrada() {
        perto(caixa(Quadro::Foto, 738, 1600, 500), (240., 338.03));
        perto(caixa(Quadro::Foto, 738, 1600, 501), (330., 330.));
        perto(caixa(Quadro::Foto, 1600, 900, 501), (330., 185.62));
    }

    #[test]
    fn gif_em_pe_tem_330_de_altura() {
        perto(caixa(Quadro::Gif, 480, 360, 0), (330., 247.5));
        perto(caixa(Quadro::Gif, 270, 480, 0), (185.62, 330.));
        perto(caixa(Quadro::Gif, 100, 1000, 0), (99., 330.));
        perto(caixa(Quadro::Gif, 1000, 100, 0), (330., 82.5));
    }

    #[test]
    fn gif_curto_da_mais_voltas() {
        assert_eq!(voltas_do_gif(2), 3);
        assert_eq!(voltas_do_gif(3), 2);
        assert_eq!(voltas_do_gif(1), 3);
        assert_eq!(voltas_do_gif(12), 1);
        assert_eq!(voltas_do_gif(0), 1);
    }

    #[test]
    fn selo_hd_pelo_tamanho_original() {
        assert!(em_hd(Quadro::Foto, 1440, 2560));
        assert!(!em_hd(Quadro::Foto, 1600, 1200));
        assert!(em_hd(Quadro::Video, 1280, 720));
        assert!(em_hd(Quadro::Video, 480, 1000));
        assert!(!em_hd(Quadro::Video, 848, 480));
        assert!(!em_hd(Quadro::Gif, 1280, 720));
    }
}
