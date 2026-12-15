//! O microfone e o alto-falante padrão do sistema ligados aos canais da chamada.
//!
//! Uma thread por chamada é dona dos dois fluxos do `cpal` (o `Stream` não é `Send` em todas
//! as plataformas). Os callbacks do dispositivo só copiam amostras de e para filas curtas; a
//! thread converte a taxa a cada 10 ms:
//!
//! - microfone: formato do dispositivo → mono → 16 kHz → quadros de 960 → `microfone`;
//! - alto-falante: pedaços de 320 a 16 kHz → taxa e canais do dispositivo → fila do callback.
//!
//! A thread para quando a [`SessaoAudio`] cai ou quando o motor solta um dos canais.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{
    Device, FromSample, SampleFormat, SizedSample, Stream, StreamConfig, SupportedStreamConfig,
};
use zap_motor_contrato::{AMOSTRAS_POR_QUADRO, CanaisAudio, PEDACOS_NO_ALTO_FALANTE, TAXA_AUDIO};

use crate::{Conversor, Enquadrador, ErroAudio, de_i16, espalhar, para_i16, para_mono};

/// Quadros do microfone guardados antes de descartar os mais antigos (300 ms).
const QUADROS_GUARDADOS: usize = 5;

/// Intervalo da thread de conversão.
const TIQUE: Duration = Duration::from_millis(10);

/// Quanto áudio cada fila do dispositivo guarda, em milissegundos.
const FILA_MS: u32 = 300;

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
/// Sem dispositivo padrão, ou o dispositivo recusou o fluxo.
pub fn abrir() -> Result<(CanaisAudio, SessaoAudio), ErroAudio> {
    let (microfone_tx, microfone) = async_channel::bounded(QUADROS_GUARDADOS);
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

/// Uma fila de amostras entre um callback do dispositivo e a thread de conversão.
type Fila = Arc<Mutex<VecDeque<f32>>>;

/// Os dois fluxos abertos e o que a thread precisa para alimentá-los.
struct Fluxos {
    _entrada: Stream,
    _saida: Stream,
    /// Amostras mono do microfone, na taxa do dispositivo.
    ouvido: Fila,
    taxa_entrada: u32,
    /// Amostras intercaladas para o alto-falante, na taxa e nos canais do dispositivo.
    fala: Fila,
    taxa_saida: u32,
    canais_saida: usize,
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
        let ouvido = fila(taxa_entrada, 1);
        let fala = fila(taxa_saida, canais_saida);
        let fluxo_entrada = abrir_entrada(&entrada, &config_entrada, Arc::clone(&ouvido))?;
        let fluxo_saida = abrir_saida(&saida, &config_saida, Arc::clone(&fala))?;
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
            taxa_entrada,
            fala,
            taxa_saida,
            canais_saida,
        })
    }

    /// Converte nos dois sentidos até `parar` ou até o motor soltar um dos canais.
    fn rodar(
        &self,
        parar: &AtomicBool,
        microfone: &async_channel::Sender<Vec<i16>>,
        alto_falante: &async_channel::Receiver<Vec<i16>>,
    ) {
        let (Ok(mut ida), Ok(mut volta)) = (
            Conversor::novo(self.taxa_entrada, TAXA_AUDIO),
            Conversor::novo(TAXA_AUDIO, self.taxa_saida),
        ) else {
            log::error!(
                "taxas do dispositivo sem conversão: {} e {} Hz",
                self.taxa_entrada,
                self.taxa_saida
            );
            return;
        };
        let mut quadros = Enquadrador::novo(AMOSTRAS_POR_QUADRO, QUADROS_GUARDADOS);
        let (mut lido, mut convertido, mut mono, mut intercalado) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        while !parar.load(Ordering::Relaxed) {
            // Microfone → motor.
            lido.clear();
            lido.extend(travar(&self.ouvido).drain(..));
            convertido.clear();
            ida.converter(&lido, &mut convertido);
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
            volta.converter(&mono, &mut convertido);
            intercalado.clear();
            espalhar(&convertido, self.canais_saida, &mut intercalado);
            empurrar(&self.fala, &intercalado);

            std::thread::sleep(TIQUE);
        }
    }
}

/// Fila de [`FILA_MS`] de áudio na `taxa` com `canais`.
fn fila(taxa: u32, canais: usize) -> Fila {
    let capacidade = usize::try_from(taxa * FILA_MS / 1000).unwrap_or(0) * canais;
    Arc::new(Mutex::new(VecDeque::with_capacity(capacidade)))
}

/// Acrescenta na fila, esperando a trava.
fn empurrar(fila: &Mutex<VecDeque<f32>>, amostras: &[f32]) {
    acrescentar(&mut travar(fila), amostras);
}

/// Acrescenta na fila; passando da capacidade, as amostras mais antigas saem.
fn acrescentar(fila: &mut VecDeque<f32>, amostras: &[f32]) {
    let limite = fila.capacity().max(amostras.len());
    fila.extend(amostras);
    if fila.len() > limite {
        let sobra = fila.len() - limite;
        fila.drain(..sobra);
    }
}

fn travar(fila: &Mutex<VecDeque<f32>>) -> std::sync::MutexGuard<'_, VecDeque<f32>> {
    fila.lock().unwrap_or_else(PoisonError::into_inner)
}

fn abrir_entrada(
    dispositivo: &Device,
    config: &SupportedStreamConfig,
    ouvido: Fila,
) -> Result<Stream, ErroAudio> {
    let formato = config.sample_format();
    let config = config.config();
    match formato {
        SampleFormat::F32 => fluxo_entrada::<f32>(dispositivo, config, ouvido),
        SampleFormat::I16 => fluxo_entrada::<i16>(dispositivo, config, ouvido),
        SampleFormat::I32 => fluxo_entrada::<i32>(dispositivo, config, ouvido),
        SampleFormat::U16 => fluxo_entrada::<u16>(dispositivo, config, ouvido),
        outro => Err(ErroAudio::Dispositivo(
            "microfone",
            format!("formato {outro} não suportado"),
        )),
    }
}

fn fluxo_entrada<T>(
    dispositivo: &Device,
    config: StreamConfig,
    ouvido: Fila,
) -> Result<Stream, ErroAudio>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let canais = usize::from(config.channels);
    let mut convertido = Vec::new();
    let mut mono = Vec::new();
    dispositivo
        .build_input_stream(
            config,
            move |dados: &[T], _: &_| {
                convertido.clear();
                convertido.extend(dados.iter().map(|amostra| amostra.to_sample::<f32>()));
                mono.clear();
                para_mono(&convertido, canais, &mut mono);
                // Sem esperar no callback: com a fila ocupada, este bloco se perde.
                if let Ok(mut fila) = ouvido.try_lock() {
                    acrescentar(&mut fila, &mono);
                }
            },
            |erro| log::warn!("microfone: {erro}"),
            None,
        )
        .map_err(|e| ErroAudio::Dispositivo("microfone", e.to_string()))
}

fn abrir_saida(
    dispositivo: &Device,
    config: &SupportedStreamConfig,
    fala: Fila,
) -> Result<Stream, ErroAudio> {
    let formato = config.sample_format();
    let config = config.config();
    match formato {
        SampleFormat::F32 => fluxo_saida::<f32>(dispositivo, config, fala),
        SampleFormat::I16 => fluxo_saida::<i16>(dispositivo, config, fala),
        SampleFormat::I32 => fluxo_saida::<i32>(dispositivo, config, fala),
        SampleFormat::U16 => fluxo_saida::<u16>(dispositivo, config, fala),
        outro => Err(ErroAudio::Dispositivo(
            "alto-falante",
            format!("formato {outro} não suportado"),
        )),
    }
}

fn fluxo_saida<T>(
    dispositivo: &Device,
    config: StreamConfig,
    fala: Fila,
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
                if let Ok(mut fila) = fala.try_lock() {
                    escritas = dados.len().min(fila.len());
                    for (destino, amostra) in dados.iter_mut().zip(fila.drain(..escritas)) {
                        *destino = T::from_sample(amostra);
                    }
                }
                for destino in &mut dados[escritas..] {
                    *destino = T::EQUILIBRIUM;
                }
            },
            |erro| log::warn!("alto-falante: {erro}"),
            None,
        )
        .map_err(|e| ErroAudio::Dispositivo("alto-falante", e.to_string()))
}
