//! Partes puras do áudio das ligações: quadros e conversão de taxa.

use std::f32::consts::TAU;

use zap_audio::{Conversor, Enquadrador, de_i16, espalhar, para_i16, para_mono};

/// Seno de `frequencia` Hz, `segundos` de duração, na `taxa`.
fn seno(frequencia: f32, taxa: u32, segundos: f32) -> Vec<f32> {
    #[expect(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss
    )]
    let total = (taxa as f32 * segundos) as usize;
    #[expect(clippy::cast_precision_loss)]
    (0..total)
        .map(|n| 0.5 * (TAU * frequencia * n as f32 / taxa as f32).sin())
        .collect()
}

/// Quantas vezes o sinal troca de sinal.
fn cruzamentos(amostras: &[f32]) -> usize {
    amostras
        .windows(2)
        .filter(|par| (par[0] < 0.0) != (par[1] < 0.0))
        .count()
}

/// Converte `entrada` aos pedaços de `pedaco` amostras.
fn converter_aos_pedacos(conversor: &mut Conversor, entrada: &[f32], pedaco: usize) -> Vec<f32> {
    let mut saida = Vec::new();
    for parte in entrada.chunks(pedaco) {
        conversor.converter(parte, &mut saida);
    }
    saida
}

#[test]
fn audio_enquadrador_junta_pedacos_em_quadros() {
    let mut quadros = Enquadrador::novo(960, 5);

    for pedaco in 0..2 {
        quadros.empurrar(&[pedaco; 320]);
        assert_eq!(quadros.proximo(), None, "ainda sem quadro completo");
    }
    quadros.empurrar(&[2; 320]);

    let quadro = quadros.proximo().expect("um quadro");
    assert_eq!(quadro.len(), 960);
    assert_eq!((quadro[0], quadro[320], quadro[959]), (0, 1, 2));
    assert_eq!(quadros.proximo(), None);
}

#[test]
fn audio_enquadrador_corta_pedaco_grande_e_guarda_a_sobra() {
    let mut quadros = Enquadrador::novo(960, 5);

    quadros.empurrar(&[7; 2000]);

    assert_eq!(quadros.proximo().map(|q| q.len()), Some(960));
    assert_eq!(quadros.proximo().map(|q| q.len()), Some(960));
    assert_eq!(quadros.proximo(), None);
    assert_eq!(quadros.guardadas(), 80);
}

#[test]
fn audio_enquadrador_descarta_as_amostras_mais_antigas_acima_do_limite() {
    let mut quadros = Enquadrador::novo(960, 5);

    for quadro in 0..7 {
        quadros.empurrar(&[quadro; 960]);
    }

    let primeiros: Vec<i16> = std::iter::from_fn(|| quadros.proximo())
        .map(|q| q[0])
        .collect();
    assert_eq!(primeiros, [2, 3, 4, 5, 6], "ficam só os 5 mais novos");
}

#[test]
fn audio_conversao_de_48_para_16_khz_mantem_a_frequencia() {
    let mut conversor = Conversor::novo(48_000, 16_000).expect("conversor");
    let entrada = seno(1_000.0, 48_000, 1.0);

    let saida = converter_aos_pedacos(&mut conversor, &entrada, 480);

    // Um segundo a 16 kHz, menos o atraso do filtro (no máximo um pedaço de 10 ms).
    assert!(
        (15_800..=16_000).contains(&saida.len()),
        "{} amostras",
        saida.len()
    );
    // 1 kHz cruza o zero 2 vezes por período: 1000 cruzamentos em meio segundo.
    let meio = &saida[saida.len() - 8_000..];
    let n = cruzamentos(meio);
    assert!((998..=1_002).contains(&n), "{n} cruzamentos");
}

#[test]
fn audio_conversao_de_16_para_44_1_khz_aos_pedacos_do_motor() {
    let mut conversor = Conversor::novo(16_000, 44_100).expect("conversor");
    let entrada = seno(500.0, 16_000, 1.0);

    let saida = converter_aos_pedacos(&mut conversor, &entrada, 320);

    assert!(
        (43_600..=44_100).contains(&saida.len()),
        "{} amostras",
        saida.len()
    );
    // 500 Hz: 1000 cruzamentos por segundo, 500 em meio segundo.
    let meio = &saida[saida.len() - 22_050..];
    let n = cruzamentos(meio);
    assert!((498..=502).contains(&n), "{n} cruzamentos");
}

#[test]
fn audio_conversao_com_taxas_iguais_so_repassa() {
    let mut conversor = Conversor::novo(16_000, 16_000).expect("conversor");
    let entrada = [0.1, -0.2, 0.3];
    let mut saida = Vec::new();

    conversor.converter(&entrada, &mut saida);

    assert_eq!(saida, entrada);
}

#[test]
fn audio_conversao_recusa_taxa_zero() {
    assert!(Conversor::novo(0, 16_000).is_err());
}

#[test]
fn audio_canais_juntam_pela_media_e_espalham_repetindo() {
    let mut mono = Vec::new();
    para_mono(&[0.2, 0.4, -1.0, 1.0], 2, &mut mono);
    assert_eq!(mono.len(), 2);
    assert!(
        (mono[0] - 0.3).abs() < 1e-6 && mono[1].abs() < 1e-6,
        "{mono:?}"
    );

    let mut estereo = Vec::new();
    espalhar(&[0.5, -0.5], 2, &mut estereo);
    assert_eq!(estereo, [0.5, 0.5, -0.5, -0.5]);
}

#[test]
fn audio_amostras_i16_ida_e_volta_cortando_o_excesso() {
    assert_eq!(para_i16(0.0), 0);
    assert_eq!(para_i16(0.5), 16_384);
    assert_eq!(para_i16(-1.0), -32_768);
    assert_eq!(para_i16(1.5), 32_767, "acima de 1 corta");
    assert!((de_i16(16_384) - 0.5).abs() < 1e-6);
}
