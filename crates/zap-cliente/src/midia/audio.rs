//! Reprodução das mensagens de voz e gravação pelo microfone.
//!
//! O áudio do WhatsApp é ogg/opus, que o rodio não decodifica: o `ffmpeg` (já exigido pelo
//! `zap serve`) converte para WAV antes de tocar. A gravação sai em WAV e o servidor converte
//! para ogg/opus ao enviar com `tipo=voz`.

use std::collections::HashSet;
use std::io::{Cursor, Write};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rodio::microphone::MicrophoneBuilder;
use rodio::{Decoder, DeviceSinkBuilder, MixerDeviceSink, Player};

#[derive(Debug, thiserror::Error)]
pub(crate) enum ErroAudio {
    #[error("ffmpeg: {0}")]
    Ffmpeg(String),
    #[error("saída de áudio: {0}")]
    Saida(String),
    #[error("microfone: {0}")]
    Microfone(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// Converte qualquer áudio para WAV PCM pelo `ffmpeg`.
pub(crate) fn para_wav(dados: &[u8]) -> Result<Vec<u8>, ErroAudio> {
    let mut filho = crate::processo::comando("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-i",
            "pipe:0",
            "-f",
            "wav",
            "-acodec",
            "pcm_s16le",
            "pipe:1",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| ErroAudio::Ffmpeg(e.to_string()))?;
    let mut entrada = filho
        .stdin
        .take()
        .ok_or_else(|| ErroAudio::Ffmpeg("sem stdin".into()))?;
    let dados = dados.to_vec();
    let escritor = std::thread::spawn(move || entrada.write_all(&dados));
    let saida = filho.wait_with_output()?;
    let _ = escritor.join();
    if !saida.status.success() {
        return Err(ErroAudio::Ffmpeg(
            String::from_utf8_lossy(&saida.stderr).trim().to_owned(),
        ));
    }
    Ok(saida.stdout)
}

/// Mensagem de voz tocando (ou pausada).
pub(crate) struct Reproducao {
    pub id: String,
    pub duracao: Duration,
    player: Player,
}

impl Reproducao {
    pub(crate) fn posicao(&self) -> Duration {
        self.player.get_pos()
    }

    pub(crate) fn pausada(&self) -> bool {
        self.player.is_paused()
    }

    pub(crate) fn terminou(&self) -> bool {
        self.player.empty()
    }
}

#[derive(Default)]
pub(crate) struct Audio {
    saida: Option<MixerDeviceSink>,
    pub tocando: Option<Reproducao>,
    pub velocidade: f32,
    /// Mensagens tocadas aqui desde que a janela abriu.
    pub ouvidas: HashSet<String>,
    pub gravacao: Option<Gravacao>,
}

impl Audio {
    /// Começa a tocar o WAV da mensagem `id`.
    pub(crate) fn tocar(
        &mut self,
        id: String,
        wav: Vec<u8>,
        duracao: Duration,
    ) -> Result<(), ErroAudio> {
        self.parar();
        if self.saida.is_none() {
            let mut s = DeviceSinkBuilder::open_default_sink()
                .map_err(|e| ErroAudio::Saida(e.to_string()))?;
            s.log_on_drop(false);
            self.saida = Some(s);
        }
        let Some(saida) = self.saida.as_ref() else {
            return Err(ErroAudio::Saida("indisponível".into()));
        };
        let fonte = Decoder::new(Cursor::new(wav)).map_err(|e| ErroAudio::Saida(e.to_string()))?;
        let player = Player::connect_new(saida.mixer());
        if self.velocidade <= 0. {
            self.velocidade = 1.;
        }
        player.set_speed(self.velocidade);
        player.append(fonte);
        self.ouvidas.insert(id.clone());
        self.tocando = Some(Reproducao {
            id,
            duracao,
            player,
        });
        Ok(())
    }

    pub(crate) fn alternar_pausa(&mut self) {
        if let Some(r) = &self.tocando {
            if r.player.is_paused() {
                r.player.play();
            } else {
                r.player.pause();
            }
        }
    }

    pub(crate) fn ir_para(&mut self, fracao: f32) {
        if let Some(r) = &self.tocando {
            let alvo = r.duracao.mul_f32(fracao.clamp(0., 1.));
            let _ = r.player.try_seek(alvo);
        }
    }

    /// Alterna 1× → 1,5× → 2× (lev. §6 Mensagem de voz).
    pub(crate) fn trocar_velocidade(&mut self) -> f32 {
        self.velocidade = proxima_velocidade(self.velocidade);
        if let Some(r) = &self.tocando {
            r.player.set_speed(self.velocidade);
        }
        self.velocidade
    }

    pub(crate) fn parar(&mut self) {
        if let Some(r) = self.tocando.take() {
            r.player.stop();
        }
    }
}

/// 1× → 1,5× → 2× → 1×, no áudio e no vídeo.
pub(crate) fn proxima_velocidade(atual: f32) -> f32 {
    match atual {
        v if v < 1.4 => 1.5,
        v if v < 1.9 => 2.,
        _ => 1.,
    }
}

/// "1×", "1,5×", "2×".
pub(crate) fn rotulo_velocidade(velocidade: f32) -> String {
    format!("{velocidade}×").replace('.', ",")
}

/// Gravação de voz em andamento: uma thread lê o microfone e acumula as amostras.
pub(crate) struct Gravacao {
    pub inicio: Instant,
    pub pausada_em: Option<Instant>,
    pub tempo_pausado: Duration,
    parar: Arc<AtomicBool>,
    pausar: Arc<AtomicBool>,
    amostras: Arc<Mutex<Vec<f32>>>,
    /// Nível recente (0 a 1) para a onda ao vivo.
    pub niveis: Arc<Mutex<Vec<f32>>>,
    formato: Arc<Mutex<(u16, u32)>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Gravacao {
    pub(crate) fn iniciar() -> Result<Self, ErroAudio> {
        let parar = Arc::new(AtomicBool::new(false));
        let pausar = Arc::new(AtomicBool::new(false));
        let amostras = Arc::new(Mutex::new(Vec::new()));
        let niveis = Arc::new(Mutex::new(Vec::new()));
        let formato = Arc::new(Mutex::new((1u16, 48_000u32)));
        let (tx, rx) = std::sync::mpsc::channel::<Result<(), String>>();
        let thread = {
            let (parar, pausar, amostras, niveis, formato) = (
                parar.clone(),
                pausar.clone(),
                amostras.clone(),
                niveis.clone(),
                formato.clone(),
            );
            std::thread::spawn(move || {
                let mic = MicrophoneBuilder::new()
                    .default_device()
                    .and_then(|b| b.default_config())
                    .map_err(|e| e.to_string())
                    .and_then(|b| b.open_stream().map_err(|e| e.to_string()));
                let mic = match mic {
                    Ok(m) => {
                        let c = m.config();
                        if let Ok(mut f) = formato.lock() {
                            *f = (c.channel_count.get(), c.sample_rate.get());
                        }
                        let _ = tx.send(Ok(()));
                        m
                    }
                    Err(e) => {
                        let _ = tx.send(Err(e));
                        return;
                    }
                };
                let (canais, taxa) = formato.lock().map(|f| *f).unwrap_or((1, 48_000));
                let por_nivel = (taxa as usize * canais as usize) / 20;
                let mut bloco = Vec::with_capacity(por_nivel);
                for amostra in mic {
                    if parar.load(Ordering::Relaxed) {
                        break;
                    }
                    if pausar.load(Ordering::Relaxed) {
                        continue;
                    }
                    bloco.push(amostra);
                    if bloco.len() >= por_nivel {
                        let pico = bloco.iter().fold(0f32, |m, s| m.max(s.abs()));
                        if let Ok(mut n) = niveis.lock() {
                            n.push(pico.min(1.));
                        }
                        if let Ok(mut a) = amostras.lock() {
                            a.append(&mut bloco);
                        }
                    }
                }
                if let Ok(mut a) = amostras.lock() {
                    a.append(&mut bloco);
                }
            })
        };
        match rx.recv_timeout(Duration::from_secs(10)) {
            Ok(Ok(())) => Ok(Self {
                inicio: Instant::now(),
                pausada_em: None,
                tempo_pausado: Duration::ZERO,
                parar,
                pausar,
                amostras,
                niveis,
                formato,
                thread: Some(thread),
            }),
            Ok(Err(e)) => Err(ErroAudio::Microfone(e)),
            Err(_) => Err(ErroAudio::Microfone("o microfone não respondeu".into())),
        }
    }

    pub(crate) fn duracao(&self) -> Duration {
        let fim = self.pausada_em.unwrap_or_else(Instant::now);
        fim.duration_since(self.inicio)
            .saturating_sub(self.tempo_pausado)
    }

    pub(crate) fn alternar_pausa(&mut self) {
        match self.pausada_em.take() {
            Some(t) => {
                self.tempo_pausado += t.elapsed();
                self.pausar.store(false, Ordering::Relaxed);
            }
            None => {
                self.pausada_em = Some(Instant::now());
                self.pausar.store(true, Ordering::Relaxed);
            }
        }
    }

    /// Para a gravação e devolve o WAV.
    pub(crate) fn concluir(mut self) -> Result<Vec<u8>, ErroAudio> {
        self.parar.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        let (canais, taxa) = self.formato.lock().map(|f| *f).unwrap_or((1, 48_000));
        let amostras = self.amostras.lock().map(|a| a.clone()).unwrap_or_default();
        wav_de(&amostras, canais, taxa)
    }

    pub(crate) fn cancelar(mut self) {
        self.parar.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            // A thread fica presa no microfone até a próxima amostra; não espera.
            drop(t);
        }
    }
}

/// Codifica amostras f32 em WAV PCM de 16 bits.
pub(crate) fn wav_de(amostras: &[f32], canais: u16, taxa: u32) -> Result<Vec<u8>, ErroAudio> {
    let spec = hound::WavSpec {
        channels: canais,
        sample_rate: taxa,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut saida = Cursor::new(Vec::new());
    {
        let mut w = hound::WavWriter::new(&mut saida, spec)
            .map_err(|e| ErroAudio::Microfone(e.to_string()))?;
        for s in amostras {
            let v = (s.clamp(-1., 1.) * f32::from(i16::MAX)) as i16;
            w.write_sample(v)
                .map_err(|e| ErroAudio::Microfone(e.to_string()))?;
        }
        w.finalize()
            .map_err(|e| ErroAudio::Microfone(e.to_string()))?;
    }
    Ok(saida.into_inner())
}

/// Duração formatada "m:ss".
pub(crate) fn minutos(d: Duration) -> String {
    let s = d.as_secs();
    format!("{}:{:02}", s / 60, s % 60)
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn wav_tem_cabecalho_e_tamanho() {
        let wav = wav_de(&[0.0, 0.5, -0.5, 1.0], 1, 16_000).unwrap();
        assert_eq!(&wav[..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(wav.len(), 44 + 4 * 2);
    }

    #[test]
    fn minutos_formatados() {
        assert_eq!(minutos(Duration::from_secs(1)), "0:01");
        assert_eq!(minutos(Duration::from_secs(75)), "1:15");
    }
}
