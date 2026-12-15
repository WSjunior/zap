//! Onda das mensagens de voz: barras no tamanho do balão e o ponto sob o mouse.

/// Reduz as amostras do WhatsApp (64, de 0 a 100) a `n` barras de 0 a 1, pela maior de cada
/// trecho. Sem amostras, uma onda baixa e igual em todas.
pub(crate) fn barras(amostras: &[i64], n: usize) -> Vec<f32> {
    let total = amostras.len();
    (0..n)
        .map(|i| {
            let inicio = i * total / n;
            let fim = ((i + 1) * total / n).max(inicio + 1).min(total);
            let maior = amostras[inicio.min(fim)..fim].iter().max();
            maior.map_or(0., |v| (*v).clamp(0, 100) as f32 / 100.)
        })
        .collect()
}

/// Em que fração de uma faixa (`inicio`, `largura`) está o ponto `x`; fora dela, a ponta.
pub(crate) fn fracao_em(x: f32, inicio: f32, largura: f32) -> f32 {
    if largura <= 0. {
        return 0.;
    }
    ((x - inicio) / largura).clamp(0., 1.)
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn barra_leva_a_maior_amostra_do_trecho() {
        assert_eq!(barras(&[0, 50, 100, 20], 2), [0.5, 1.]);
    }

    #[test]
    fn amostras_de_menos_repetem_ate_encher() {
        assert_eq!(barras(&[100, 0], 4), [1., 1., 0., 0.]);
    }

    #[test]
    fn amostra_fora_da_faixa_nao_estoura_o_balao() {
        assert_eq!(barras(&[-5, 400], 2), [0., 1.]);
    }

    #[test]
    fn audio_sem_onda_vira_linha_baixa() {
        assert_eq!(barras(&[], 3), [0., 0., 0.]);
    }

    #[test]
    fn ponto_do_mouse_vira_fracao_e_para_nas_pontas() {
        assert_eq!(fracao_em(150., 100., 200.), 0.25);
        assert_eq!(fracao_em(10., 100., 200.), 0.);
        assert_eq!(fracao_em(900., 100., 200.), 1.);
        assert_eq!(fracao_em(50., 0., 0.), 0.);
    }
}
