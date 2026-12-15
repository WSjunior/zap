//! A miniatura desfocada que fica no lugar da foto ou do vídeo ainda não baixado. O GPUI não tem
//! o `filter: blur()` do navegador: o desfoque sai pronto na imagem.

use std::sync::Arc;

use gpui::RenderImage;
use image::imageops::{self, FilterType};
use image::{Rgba, RgbaImage};

/// Raio do `blur(8px)` do WhatsApp Web.
const RAIO: f32 = 8.;
/// A imagem é feita na metade do tamanho: desfocada, a diferença não aparece.
const REDUCAO: f32 = 2.;

/// A miniatura cobrindo a `caixa`, desfocada. Onde a borda dela coincide com a da caixa, o
/// desfoque some aos poucos, como no navegador.
pub(crate) fn desfocada(miniatura: &[u8], caixa: (f32, f32)) -> Option<Arc<RenderImage>> {
    let mut pronta = desfocar(
        &image::load_from_memory(miniatura).ok()?.into_rgba8(),
        caixa,
    );
    // O GPUI espera BGRA.
    for p in pronta.pixels_mut() {
        p.0.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new(smallvec::smallvec![
        image::Frame::new(pronta)
    ])))
}

fn desfocar(miniatura: &RgbaImage, caixa: (f32, f32)) -> RgbaImage {
    let sigma = RAIO / REDUCAO;
    let margem = (sigma * 3.).ceil() as i64;
    let medida = |v: f32| (v / REDUCAO).round().max(1.);
    let (l, a) = (medida(caixa.0), medida(caixa.1));
    let (ml, ma) = (miniatura.width() as f32, miniatura.height() as f32);
    let escala = (l / ml).max(a / ma);
    let (cl, ca) = ((ml * escala).round(), (ma * escala).round());
    let coberta = imageops::resize(miniatura, cl as u32, ca as u32, FilterType::Triangle);
    let mut tela = RgbaImage::new(l as u32 + 2 * margem as u32, a as u32 + 2 * margem as u32);
    imageops::replace(
        &mut tela,
        &coberta,
        margem + ((l - cl) / 2.) as i64,
        margem + ((a - ca) / 2.) as i64,
    );
    let mut borrada = imageops::blur(&tela, sigma);
    // Fora da imagem a cor é zero: a média sai multiplicada pela opacidade.
    for Rgba([r, g, b, opacidade]) in borrada.pixels_mut() {
        if *opacidade > 0 {
            for cor in [r, g, b] {
                *cor = (f32::from(*cor) * 255. / f32::from(*opacidade)).min(255.) as u8;
            }
        }
    }
    imageops::crop_imm(&borrada, margem as u32, margem as u32, l as u32, a as u32).to_image()
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn some_na_borda_da_imagem_e_fica_cheia_onde_ela_foi_cortada() {
        // Em pé (1x3) numa caixa de 1x2: sobra em cima e embaixo, encosta dos lados.
        let miniatura = RgbaImage::from_pixel(20, 60, Rgba([200, 100, 50, 255]));
        let pronta = desfocar(&miniatura, (200., 400.));
        assert_eq!(pronta.dimensions(), (100, 200));
        let meio = pronta.get_pixel(50, 100);
        assert_eq!(meio.0, [200, 100, 50, 255], "meio");
        assert_eq!(pronta.get_pixel(50, 0).0[3], 255, "cortada em cima");
        let lado = pronta.get_pixel(0, 100);
        assert!((100..170).contains(&lado.0[3]), "lado: {lado:?}");
        // A cor não escurece junto com a opacidade.
        assert!(lado.0[0].abs_diff(200) <= 3, "lado: {lado:?}");
    }
}
