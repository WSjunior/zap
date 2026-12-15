use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Fft, FixedSync, Resampler};

use crate::ErroAudio;

/// Quadros que o reamostrador processa de cada vez: 10 ms na taxa de entrada.
const PEDACO_MS: u32 = 10;

/// Converte a taxa de um fluxo mono `f32`, aos pedaços de qualquer tamanho.
///
/// Usa o reamostrador por FFT do `rubato`, com filtro contra aliasing, na razão fixa entre as
/// duas taxas. Com taxas iguais, só repassa.
pub struct Conversor {
    reamostrador: Option<Fft<f32>>,
    entrada: Vec<f32>,
    saida: Vec<f32>,
}

impl std::fmt::Debug for Conversor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Conversor")
            .field("repassa", &self.reamostrador.is_none())
            .field("guardadas", &self.entrada.len())
            .finish()
    }
}

impl Conversor {
    /// Conversor de `de` Hz para `para` Hz.
    ///
    /// # Errors
    ///
    /// Taxa zero, ou par de taxas que o reamostrador não aceita.
    pub fn novo(de: u32, para: u32) -> Result<Self, ErroAudio> {
        let erro = |motivo: String| ErroAudio::Conversao { de, para, motivo };
        if de == 0 || para == 0 {
            return Err(erro("taxa zero".to_owned()));
        }
        if de == para {
            return Ok(Self {
                reamostrador: None,
                entrada: Vec::new(),
                saida: Vec::new(),
            });
        }
        let pedaco = usize::try_from(de * PEDACO_MS / 1000).map_err(|e| erro(e.to_string()))?;
        let reamostrador = Fft::<f32>::new(
            usize::try_from(de).map_err(|e| erro(e.to_string()))?,
            usize::try_from(para).map_err(|e| erro(e.to_string()))?,
            pedaco.max(1),
            1,
            FixedSync::Both,
        )
        .map_err(|e| erro(e.to_string()))?;
        let saida = vec![0.0; reamostrador.output_frames_max()];
        Ok(Self {
            reamostrador: Some(reamostrador),
            entrada: Vec::new(),
            saida,
        })
    }

    /// Converte `amostras` e acrescenta em `saida` tudo o que já sai; o resto fica guardado
    /// para a próxima chamada.
    pub fn converter(&mut self, amostras: &[f32], saida: &mut Vec<f32>) {
        let Some(reamostrador) = self.reamostrador.as_mut() else {
            saida.extend_from_slice(amostras);
            return;
        };
        self.entrada.extend_from_slice(amostras);
        let mut usadas = 0;
        loop {
            let precisa = reamostrador.input_frames_next();
            if self.entrada.len() - usadas < precisa {
                break;
            }
            let pedaco = &self.entrada[usadas..usadas + precisa];
            let capacidade = self.saida.len();
            let (Ok(de), Ok(mut para)) = (
                InterleavedSlice::new(pedaco, 1, precisa),
                InterleavedSlice::new_mut(&mut self.saida, 1, capacidade),
            ) else {
                break;
            };
            // Os dois lados têm o tamanho que o reamostrador pediu: o erro não acontece.
            let Ok((lidas, escritas)) = reamostrador.process_into_buffer(&de, &mut para, None)
            else {
                break;
            };
            usadas += lidas;
            saida.extend_from_slice(&self.saida[..escritas]);
        }
        self.entrada.drain(..usadas);
    }
}

/// Junta os canais de um bloco intercalado numa média só e acrescenta em `saida`.
pub fn para_mono(intercalado: &[f32], canais: usize, saida: &mut Vec<f32>) {
    let canais = canais.max(1);
    #[expect(clippy::cast_precision_loss, reason = "número de canais pequeno")]
    let fator = 1.0 / canais as f32;
    saida.extend(
        intercalado
            .chunks_exact(canais)
            .map(|quadro| quadro.iter().sum::<f32>() * fator),
    );
}

/// Repete cada amostra mono em `canais` canais intercalados e acrescenta em `saida`.
pub fn espalhar(mono: &[f32], canais: usize, saida: &mut Vec<f32>) {
    let canais = canais.max(1);
    saida.extend(
        mono.iter()
            .flat_map(|&amostra| std::iter::repeat_n(amostra, canais)),
    );
}

/// Amostra `f32` (-1 a 1) em `i16`, cortando o que passa do limite.
#[must_use]
pub fn para_i16(amostra: f32) -> i16 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "já cortada no intervalo do i16"
    )]
    let valor = (amostra * 32_768.0).round().clamp(-32_768.0, 32_767.0) as i16;
    valor
}

/// Amostra `i16` em `f32` (-1 a 1).
#[must_use]
pub fn de_i16(amostra: i16) -> f32 {
    f32::from(amostra) / 32_768.0
}
