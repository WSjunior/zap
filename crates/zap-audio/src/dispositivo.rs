//! O microfone e o alto-falante padrão do sistema ligados aos canais da chamada.
//!
//! Uma thread por chamada é dona dos dois fluxos do `cpal` (o `Stream` não é `Send` em todas
//! as plataformas). Os callbacks do dispositivo só copiam amostras de e para filas curtas, sem
//! esperar trava nem alocar; a thread converte a taxa a cada 10 ms:
//!
//! - microfone: formato do dispositivo → mono → 16 kHz → quadros de 960 → `microfone`;
//! - alto-falante: pedaços de 320 a 16 kHz → taxa e canais do dispositivo → fila do callback.
//!
//! As filas guardam pouco áudio ([`FILA_MS`], [`QUADROS_NO_MICROFONE`]) e descartam o mais
//! antigo: depois de um pico da rede, o atraso volta ao normal em vez de ficar.
//!
//! A thread para quando a [`SessaoAudio`] cai, quando o motor solta um dos canais ou quando o
//! dispositivo falha (fone desconectado, servidor de áudio reiniciado); soltar os canais faz o
//! motor encerrar a chamada.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{
    Device, ErrorKind, FromSample, SampleFormat, SizedSample, Stream, StreamConfig,
    SupportedStreamConfig,
};
use zap_motor_contrato::{AMOSTRAS_POR_QUADRO, CanaisAudio, PEDACOS_NO_ALTO_FALANTE, TAXA_AUDIO};

use crate::{Conversor, Enquadrador, ErroAudio, de_i16, espalhar, para_i16, para_mono};

/// Quadros do microfone esperando o motor (120 ms). Pouco de propósito: o que fica na fila
/// antes de a chamada conectar vira atraso.
const QUADROS_NO_MICROFONE: usize = 2;

/// Intervalo da thread de conversão.
const TIQUE: Duration = Duration::from_millis(10);

/// Quanto áudio cada fila do dispositivo guarda, em milissegundos.
const FILA_MS: u32 = 120;

/// O áudio aberto de uma chamada. Ao cair, solta o microfone e o alto-falante.
#[derive(Debug)]
pub struct SessaoAudio {
    parar: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for SessaoAudio {
    fn drop(&mut self) {
        self.parar.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Abre o microfone e o alto-falante padrão. Bloqueia enquanto o sistema monta os fluxos:
/// chame de uma thread que pode esperar (`spawn_blocking`).
///
/// # Errors
///
/// Sem dispositivo padrão, o dispositivo recusou o fluxo ou a taxa dele não tem conversão.
pub fn abrir() -> Result<(CanaisAudio, SessaoAudio), ErroAudio> {
    let (microfone_tx, microfone) = async_channel::bounded(QUADROS_NO_MICROFONE);
    let (alto_falante, alto_falante_rx) = async_channel::bounded(PEDACOS_NO_ALTO_FALANTE);
    let parar = Arc::new(AtomicBool::new(false));
    let (pronto_tx, pronto) = mpsc::sync_channel(1);
    let thread = std::thread::Builder::new()
        .name("zap-audio".to_owned())
        .spawn({
            let parar = Arc::clone(&parar);
            move || {
                let fluxos = match Fluxos::montar() {
                    Ok(fluxos) => fluxos,
                    Err(erro) => {
                        let _ = pronto_tx.send(Err(erro));
                        return;
                    }
                };
                let _ = pronto_tx.send(Ok(()));
                fluxos.rodar(&parar, &microfone_tx, &alto_falante_rx);
            }
        })
        .map_err(|e| ErroAudio::Dispositivo("thread do áudio", e.to_string()))?;
    let pronto = pronto
        .recv()
        .unwrap_or_else(|_| Err(ErroAudio::Dispositivo("thread do áudio", "caiu".to_owned())));
    let sessao = SessaoAudio {
        parar,
        thread: Some(thread),
    };
    pronto?;
    Ok((
        CanaisAudio {
            microfone,
            alto_falante,
        },
        sessao,
    ))
}

/// Uma fila de amostras entre um callback do dispositivo e a thread de conversão, com limite
/// fixo e a memória reservada de início.
struct Fila {
    amostras: Mutex<VecDeque<f32>>,
    limite: usize,
}

impl Fila {
    /// [`FILA_MS`] de áudio na `taxa` com `canais` (o limite é múltiplo de `canais`).
    fn nova(taxa: u32, canais: usize) -> Arc<Self> {
        let quadros = usize::try_from(taxa * FILA_MS / 1000).unwrap_or(1).max(1);
        let limite = quadros * canais.max(1);
        Arc::new(Self {
            amostras: Mutex::new(VecDeque::with_capacity(limite)),
            limite,
        })
    }

    /// Acrescenta esperando a trava (a thread de conversão).
    fn empurrar(&self, amostras: &[f32]) {
        self.acrescentar(
            &mut self.amostras.lock().unwrap_or_else(PoisonError::into_inner),
            amostras,
        );
    }

    /// A trava, sem esperar (os callbacks).
    fn tentar(&self) -> Option<MutexGuard<'_, VecDeque<f32>>> {
        self.amostras.try_lock().ok()
    }

    /// Acrescenta sem passar do limite: as amostras mais antigas saem antes, então a fila
    /// nunca cresce além da memória reservada.
    fn acrescentar(&self, fila: &mut VecDeque<f32>, amostras: &[f32]) {
        let novas = &amostras[amostras.len().saturating_sub(self.limite)..];
        let sobra = (fila.len() + novas.len()).saturating_sub(self.limite);
        fila.drain(..sobra.min(fila.len()));
        fila.extend(novas);
    }

    /// Tudo o que está na fila, em `destino`.
    fn esvaziar_em(&self, destino: &mut Vec<f32>) {
        let mut fila = self.amostras.lock().unwrap_or_else(PoisonError::into_inner);
        destino.extend(fila.drain(..));
    }
}

/// Os dois fluxos abertos, as conversões e o que a thread precisa para alimentá-los.
struct Fluxos {
    _entrada: Stream,
    _saida: Stream,
    /// Amostras mono do microfone, na taxa do dispositivo.
    ouvido: Arc<Fila>,
    /// Amostras intercaladas para o alto-falante, na taxa e nos canais do dispositivo.
    fala: Arc<Fila>,
    canais_saida: usize,
    ida: Conversor,
    volta: Conversor,
    /// Um dos fluxos falhou de vez.
    falhou: Arc<AtomicBool>,
}

impl Fluxos {
    fn montar() -> Result<Self, ErroAudio> {
        let host = cpal::default_host();
        let entrada = host
            .default_input_device()
            .ok_or(ErroAudio::SemDispositivo("microfone"))?;
        let saida = host
            .default_output_device()
            .ok_or(ErroAudio::SemDispositivo("alto-falante"))?;
        let config_entrada = entrada
            .default_input_config()
            .map_err(|e| ErroAudio::Dispositivo("microfone", e.to_string()))?;
        let config_saida = saida
            .default_output_config()
            .map_err(|e| ErroAudio::Dispositivo("alto-falante", e.to_string()))?;

        let taxa_entrada = config_entrada.sample_rate();
        let taxa_saida = config_saida.sample_rate();
        let canais_saida = usize::from(config_saida.channels());
        // Antes de abrir os fluxos: taxa sem conversão recusa a chamada.
        let ida = Conversor::novo(taxa_entrada, TAXA_AUDIO)?;
        let volta = Conversor::novo(TAXA_AUDIO, taxa_saida)?;
        let ouvido = Fila::nova(taxa_entrada, 1);
        let fala = Fila::nova(taxa_saida, canais_saida);
        let falhou = Arc::new(AtomicBool::new(false));
        let fluxo_entrada = abrir_entrada(
            &entrada,
            &config_entrada,
            Arc::clone(&ouvido),
            Arc::clone(&falhou),
        )?;
        let fluxo_saida = abrir_saida(
            &saida,
            &config_saida,
            Arc::clone(&fala),
            Arc::clone(&falhou),
        )?;
        fluxo_entrada
            .play()
            .map_err(|e| ErroAudio::Dispositivo("microfone", e.to_string()))?;
        fluxo_saida
            .play()
            .map_err(|e| ErroAudio::Dispositivo("alto-falante", e.to_string()))?;
        Ok(Self {
            _entrada: fluxo_entrada,
            _saida: fluxo_saida,
            ouvido,
            fala,
            canais_saida,
            ida,
            volta,
            falhou,
        })
    }

    /// Converte nos dois sentidos até `parar`, até o motor soltar um dos canais ou até o
    /// dispositivo falhar.
    fn rodar(
        mut self,
        parar: &AtomicBool,
        microfone: &async_channel::Sender<Vec<i16>>,
        alto_falante: &async_channel::Receiver<Vec<i16>>,
    ) {
        let mut quadros = Enquadrador::novo(AMOSTRAS_POR_QUADRO, QUADROS_NO_MICROFONE);
        let (mut lido, mut convertido, mut mono, mut intercalado) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        while !parar.load(Ordering::Relaxed) {
            if self.falhou.load(Ordering::Relaxed) {
                log::warn!("o dispositivo de áudio falhou; a chamada perde o áudio");
                return;
            }

            // Microfone → motor.
            lido.clear();
            self.ouvido.esvaziar_em(&mut lido);
            convertido.clear();
            self.ida.converter(&lido, &mut convertido);
            let amostras: Vec<i16> = convertido.iter().copied().map(para_i16).collect();
            quadros.empurrar(&amostras);
            while let Some(quadro) = quadros.proximo() {
                // Cheio, o mais antigo sai: o motor ficou para trás.
                if microfone.force_send(quadro).is_err() {
                    return;
                }
            }

            // Motor → alto-falante.
            mono.clear();
            loop {
                match alto_falante.try_recv() {
                    Ok(pedaco) => mono.extend(pedaco.into_iter().map(de_i16)),
                    Err(async_channel::TryRecvError::Empty) => break,
                    Err(async_channel::TryRecvError::Closed) => return,
                }
            }
            convertido.clear();
            self.volta.converter(&mono, &mut convertido);
            intercalado.clear();
            espalhar(&convertido, self.canais_saida, &mut intercalado);
            self.fala.empurrar(&intercalado);

            std::thread::sleep(TIQUE);
        }
    }
}

/// O callback de erro de um fluxo: o que não é só aviso marca a falha para a thread parar.
fn ao_falhar(
    dispositivo: &'static str,
    falhou: Arc<AtomicBool>,
) -> impl FnMut(cpal::Error) + Send + 'static {
    move |erro| {
        log::warn!("{dispositivo}: {erro}");
        if !matches!(
            erro.kind(),
            ErrorKind::DeviceChanged | ErrorKind::Xrun | ErrorKind::RealtimeDenied
        ) {
            falhou.store(true, Ordering::Relaxed);
        }
    }
}

/// Amostras que cabem num callback sem alocar: a fila inteira do dispositivo.
fn reserva(config: &StreamConfig, fila: &Fila) -> usize {
    fila.limite * usize::from(config.channels).max(1)
}

fn abrir_entrada(
    dispositivo: &Device,
    config: &SupportedStreamConfig,
    ouvido: Arc<Fila>,
    falhou: Arc<AtomicBool>,
) -> Result<Stream, ErroAudio> {
    let formato = config.sample_format();
    let config = config.config();
    match formato {
        SampleFormat::F32 => fluxo_entrada::<f32>(dispositivo, config, ouvido, falhou),
        SampleFormat::I16 => fluxo_entrada::<i16>(dispositivo, config, ouvido, falhou),
        SampleFormat::I32 => fluxo_entrada::<i32>(dispositivo, config, ouvido, falhou),
        SampleFormat::U16 => fluxo_entrada::<u16>(dispositivo, config, ouvido, falhou),
        outro => Err(ErroAudio::Dispositivo(
            "microfone",
            format!("formato {outro} não suportado"),
        )),
    }
}

fn fluxo_entrada<T>(
    dispositivo: &Device,
    config: StreamConfig,
    ouvido: Arc<Fila>,
    falhou: Arc<AtomicBool>,
) -> Result<Stream, ErroAudio>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let canais = usize::from(config.channels);
    let mut convertido = Vec::with_capacity(reserva(&config, &ouvido));
    let mut mono = Vec::with_capacity(ouvido.limite);
    dispositivo
        .build_input_stream(
            config,
            move |dados: &[T], _: &_| {
                convertido.clear();
                convertido.extend(dados.iter().map(|amostra| amostra.to_sample::<f32>()));
                mono.clear();
                para_mono(&convertido, canais, &mut mono);
                // Sem esperar no callback: com a fila ocupada, este bloco se perde.
                if let Some(mut fila) = ouvido.tentar() {
                    ouvido.acrescentar(&mut fila, &mono);
                }
            },
            ao_falhar("microfone", falhou),
            None,
        )
        .map_err(|e| ErroAudio::Dispositivo("microfone", e.to_string()))
}

fn abrir_saida(
    dispositivo: &Device,
    config: &SupportedStreamConfig,
    fala: Arc<Fila>,
    falhou: Arc<AtomicBool>,
) -> Result<Stream, ErroAudio> {
    let formato = config.sample_format();
    let config = config.config();
    match formato {
        SampleFormat::F32 => fluxo_saida::<f32>(dispositivo, config, fala, falhou),
        SampleFormat::I16 => fluxo_saida::<i16>(dispositivo, config, fala, falhou),
        SampleFormat::I32 => fluxo_saida::<i32>(dispositivo, config, fala, falhou),
        SampleFormat::U16 => fluxo_saida::<u16>(dispositivo, config, fala, falhou),
        outro => Err(ErroAudio::Dispositivo(
            "alto-falante",
            format!("formato {outro} não suportado"),
        )),
    }
}

fn fluxo_saida<T>(
    dispositivo: &Device,
    config: StreamConfig,
    fala: Arc<Fila>,
    falhou: Arc<AtomicBool>,
) -> Result<Stream, ErroAudio>
where
    T: SizedSample + FromSample<f32>,
{
    dispositivo
        .build_output_stream(
            config,
            move |dados: &mut [T], _: &_| {
                let mut escritas = 0;
                // Sem esperar no callback: com a fila ocupada, sai silêncio.
                if let Some(mut fila) = fala.tentar() {
                    escritas = dados.len().min(fila.len());
                    for (destino, amostra) in dados.iter_mut().zip(fila.drain(..escritas)) {
                        *destino = T::from_sample(amostra);
                    }
                }
                for destino in &mut dados[escritas..] {
                    *destino = T::EQUILIBRIUM;
                }
            },
            ao_falhar("alto-falante", falhou),
            None,
        )
        .map_err(|e| ErroAudio::Dispositivo("alto-falante", e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_fila_fica_no_limite_com_as_amostras_mais_novas() {
        // 1 kHz, 2 canais: 120 quadros de 120 ms, 240 amostras intercaladas.
        let fila = Fila::nova(1_000, 2);
        let reservada = fila.amostras.lock().expect("trava").capacity();

        for bloco in 0..5_u8 {
            fila.empurrar(&[f32::from(bloco); 100]);
        }

        let guardadas: Vec<f32> = fila
            .amostras
            .lock()
            .expect("trava")
            .iter()
            .copied()
            .collect();
        assert_eq!(guardadas.len(), 240, "o atraso não passa de 120 ms");
        assert_eq!(guardadas.first(), Some(&2.0), "as mais antigas saíram");
        assert_eq!(guardadas.last(), Some(&4.0));
        assert_eq!(
            fila.amostras.lock().expect("trava").capacity(),
            reservada,
            "a fila não cresce além do reservado"
        );
    }
}
