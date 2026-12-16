//! Vídeo e GIF dentro da janela, pelo GStreamer do sistema.
//!
//! O `playbin` abre o arquivo, toca o som e entrega cada quadro em BGRA na hora de mostrar; a
//! janela só desenha o último. O GIF do WhatsApp é um vídeo sem som: toca no mesmo lugar.
//!
//! É o `playbin` clássico, não o `playbin3`: no GStreamer 1.24 do Ubuntu 24.04, o `playbin3` às
//! vezes não termina o preroll e fica parado entre Ready e Playing (2 em 80 aberturas em
//! paralelo; 0 em 80 com o `playbin`).

use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui::RenderImage;
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use gstreamer_video as gst_video;
use gstreamer_video::prelude::*;

#[derive(Debug, thiserror::Error)]
pub(crate) enum ErroVideo {
    #[error("GStreamer: {0}")]
    Gst(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

impl From<gst::glib::Error> for ErroVideo {
    fn from(e: gst::glib::Error) -> Self {
        Self::Gst(e.to_string())
    }
}

impl From<gst::glib::BoolError> for ErroVideo {
    fn from(e: gst::glib::BoolError) -> Self {
        Self::Gst(e.to_string())
    }
}

impl From<gst::StateChangeError> for ErroVideo {
    fn from(e: gst::StateChangeError) -> Self {
        Self::Gst(e.to_string())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Modo {
    /// Com som, uma vez.
    Video,
    /// Sem som; quem recebe o [`Aviso::Fim`] recomeça.
    Gif,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Aviso {
    /// Há um quadro novo em [`Video::quadro`].
    Quadro,
    Fim,
    Erro(String),
}

/// Um quadro em BGRA, sem sobra no fim das linhas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Quadro {
    pub largura: u32,
    pub altura: u32,
    pub bgra: Vec<u8>,
}

impl Quadro {
    /// A imagem que o gpui desenha.
    pub(crate) fn imagem(self) -> Option<Arc<RenderImage>> {
        let pixels = image::RgbaImage::from_raw(self.largura, self.altura, self.bgra)?;
        Some(Arc::new(RenderImage::new(smallvec::smallvec![
            image::Frame::new(pixels)
        ])))
    }
}

/// Vídeo aberto. Ao soltar, para o GStreamer fora da thread da janela.
pub(crate) struct Video {
    playbin: gst::Element,
    quadro: Arc<Mutex<Option<Quadro>>>,
    avisos: async_channel::Receiver<Aviso>,
    /// O `playbin` lê de um endereço, não da memória.
    arquivo: Option<tempfile::NamedTempFile>,
    velocidade: f64,
}

impl Video {
    /// Abre o vídeo e já começa a tocar. Demora (lê os plugins na primeira vez): chamar fora da
    /// thread da janela.
    pub(crate) fn abrir(dados: &[u8], modo: Modo) -> Result<Self, ErroVideo> {
        gst::init()?;
        let mut arquivo = tempfile::Builder::new().prefix("zap-video-").tempfile()?;
        arquivo.write_all(dados)?;
        arquivo.flush()?;
        let endereco = gst::glib::filename_to_uri(arquivo.path(), None)?;

        let (enviar, avisos) = async_channel::unbounded();
        let quadro = Arc::new(Mutex::new(None));
        let tela = saida_de_quadros(&quadro, &enviar);
        let playbin = gst::ElementFactory::make("playbin")
            .property("uri", endereco.as_str())
            .property("video-sink", &tela)
            // O celular grava de lado e anota a rotação no arquivo.
            .property(
                "video-filter",
                gst::ElementFactory::make("videoflip")
                    .property_from_str("video-direction", "auto")
                    .build()?,
            )
            .property_from_str(
                "flags",
                match modo {
                    Modo::Video => "video+audio+soft-volume+force-sw-decoders",
                    Modo::Gif => "video+force-sw-decoders",
                },
            )
            .build()?;
        if modo == Modo::Video {
            // Mantém o tom da voz na velocidade maior.
            playbin.set_property(
                "audio-filter",
                gst::ElementFactory::make("scaletempo").build()?,
            );
        }
        if let Some(barramento) = playbin.bus() {
            barramento.set_sync_handler(move |_, mensagem| {
                let aviso = match mensagem.view() {
                    gst::MessageView::Eos(_) => Some(Aviso::Fim),
                    gst::MessageView::Error(e) => Some(Aviso::Erro(e.error().to_string())),
                    _ => None,
                };
                if let Some(aviso) = aviso {
                    let _ = enviar.try_send(aviso);
                }
                gst::BusSyncReply::Drop
            });
        }
        let video = Self {
            playbin,
            quadro,
            avisos,
            arquivo: Some(arquivo),
            velocidade: 1.,
        };
        // A falha ao abrir também sai como mensagem, com o motivo.
        if let Err(e) = video.playbin.set_state(gst::State::Playing) {
            log::warn!("vídeo não começou: {e}");
        }
        Ok(video)
    }

    pub(crate) fn avisos(&self) -> async_channel::Receiver<Aviso> {
        self.avisos.clone()
    }

    /// O quadro mais novo, uma vez só.
    pub(crate) fn quadro(&self) -> Option<Quadro> {
        self.quadro.lock().ok().and_then(|mut q| q.take())
    }

    pub(crate) fn duracao(&self) -> Option<Duration> {
        self.playbin
            .query_duration::<gst::ClockTime>()
            .map(Into::into)
    }

    pub(crate) fn posicao(&self) -> Duration {
        self.playbin
            .query_position::<gst::ClockTime>()
            .map_or(Duration::ZERO, Into::into)
    }

    pub(crate) fn tocar(&self, tocando: bool) {
        let estado = if tocando {
            gst::State::Playing
        } else {
            gst::State::Paused
        };
        if let Err(e) = self.playbin.set_state(estado) {
            log::warn!("vídeo não mudou de estado: {e}");
        }
    }

    pub(crate) fn ir_para(&self, onde: Duration) {
        let onde = gst::ClockTime::from_nseconds(onde.as_nanos().try_into().unwrap_or(u64::MAX));
        // O salto volta à velocidade normal se não a repetir.
        let salto = self.playbin.seek(
            self.velocidade,
            gst::SeekFlags::FLUSH | gst::SeekFlags::ACCURATE,
            gst::SeekType::Set,
            onde,
            gst::SeekType::None,
            gst::ClockTime::NONE,
        );
        if let Err(e) = salto {
            log::warn!("vídeo não mudou de ponto: {e}");
        }
    }

    /// Muda a velocidade a partir do ponto atual.
    pub(crate) fn velocidade(&mut self, velocidade: f64) {
        self.velocidade = velocidade;
        self.ir_para(self.posicao());
    }

    /// De 0 a 1, na escala do ouvido.
    pub(crate) fn volume(&self, volume: f64) {
        self.playbin.set_property("volume", volume.powi(3));
    }
}

impl Video {
    /// Para o GStreamer numa thread à parte: parar espera as threads dele, que podem estar no
    /// meio de um quadro. `None` quando já foi encerrado.
    fn encerrar(&mut self) -> Option<std::thread::JoinHandle<()>> {
        let arquivo = self.arquivo.take()?;
        let playbin = self.playbin.clone();
        Some(std::thread::spawn(move || {
            let _ = playbin.set_state(gst::State::Null);
            drop(arquivo);
        }))
    }
}

impl Drop for Video {
    fn drop(&mut self) {
        self.encerrar();
    }
}

/// A saída do `playbin`: guarda o último quadro e avisa quando o anterior já foi desenhado.
fn saida_de_quadros(
    quadro: &Arc<Mutex<Option<Quadro>>>,
    enviar: &async_channel::Sender<Aviso>,
) -> gst_app::AppSink {
    let guardar = {
        let (quadro, enviar) = (quadro.clone(), enviar.clone());
        move |amostra: &gst::Sample| {
            let Some(novo) = quadro_da_amostra(amostra) else {
                return;
            };
            if let Ok(mut q) = quadro.lock()
                && q.replace(novo).is_none()
            {
                let _ = enviar.try_send(Aviso::Quadro);
            }
        }
    };
    let parado = guardar.clone();
    gst_app::AppSink::builder()
        .caps(
            &gst_video::VideoCapsBuilder::new()
                .format(gst_video::VideoFormat::Bgra)
                .pixel_aspect_ratio(gst::Fraction::new(1, 1))
                .build(),
        )
        .max_buffers(2)
        .drop(true)
        .callbacks(
            gst_app::AppSinkCallbacks::builder()
                // Pausado, o salto de ponto entrega o quadro por aqui.
                .new_preroll(move |s| {
                    parado(&s.pull_preroll().map_err(|_| gst::FlowError::Eos)?);
                    Ok(gst::FlowSuccess::Ok)
                })
                .new_sample(move |s| {
                    guardar(&s.pull_sample().map_err(|_| gst::FlowError::Eos)?);
                    Ok(gst::FlowSuccess::Ok)
                })
                .build(),
        )
        .build()
}

pub(super) fn quadro_da_amostra(amostra: &gst::Sample) -> Option<Quadro> {
    let info = gst_video::VideoInfo::from_caps(amostra.caps()?).ok()?;
    let f = gst_video::VideoFrameRef::from_buffer_ref_readable(amostra.buffer()?, &info).ok()?;
    let linha = f.width() as usize * 4;
    let sobra = usize::try_from(*f.plane_stride().first()?).ok()?;
    let mut bgra = Vec::with_capacity(linha * f.height() as usize);
    for l in f
        .plane_data(0)
        .ok()?
        .chunks(sobra)
        .take(f.height() as usize)
    {
        bgra.extend_from_slice(&l[..linha]);
    }
    Some(Quadro {
        largura: f.width(),
        altura: f.height(),
        bgra,
    })
}

#[cfg(test)]
mod testes {
    use super::*;

    const VERMELHO: &[u8] = include_bytes!("../../amostras/vermelho.mp4");
    const DEITADO: &[u8] = include_bytes!("../../amostras/deitado.mp4");

    /// O vídeo do teste: ao soltar, espera o GStreamer parar, para nenhuma thread dele passar do
    /// fim do processo.
    struct Aberto(Video);

    impl std::ops::Deref for Aberto {
        type Target = Video;

        fn deref(&self) -> &Video {
            &self.0
        }
    }

    impl std::ops::DerefMut for Aberto {
        fn deref_mut(&mut self) -> &mut Video {
            &mut self.0
        }
    }

    impl Drop for Aberto {
        fn drop(&mut self) {
            if let Some(parando) = self.0.encerrar() {
                let _ = parando.join();
            }
        }
    }

    fn abrir(dados: &[u8]) -> Aberto {
        Aberto(Video::abrir(dados, Modo::Gif).unwrap())
    }

    /// O próximo aviso, com teto de espera que só estoura se o tocador travar.
    fn proximo(v: &Video) -> Aviso {
        let avisos = v.avisos();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send(avisos.recv_blocking()));
        rx.recv_timeout(Duration::from_secs(30))
            .unwrap_or_else(|_| {
                let estado = v.playbin.state(gst::ClockTime::ZERO);
                panic!("o tocador travou em {:?}: {estado:?}", v.posicao())
            })
            .expect("o tocador fechou sem avisar")
    }

    fn primeiro_quadro(v: &Video) -> Quadro {
        match proximo(v) {
            Aviso::Quadro => v.quadro().expect("aviso sem quadro"),
            outro => panic!("esperava um quadro, veio {outro:?}"),
        }
    }

    fn ate_o_fim(v: &Video) {
        loop {
            match proximo(v) {
                Aviso::Quadro => {
                    v.quadro();
                }
                Aviso::Fim => return,
                Aviso::Erro(e) => panic!("{e}"),
            }
        }
    }

    #[test]
    fn quadro_sai_em_bgra_sem_sobra_nas_linhas() {
        let v = abrir(VERMELHO);
        let q = primeiro_quadro(&v);
        // 62 de largura: o decodificador alinha a linha e sobra espaço no fim dela.
        assert_eq!((q.largura, q.altura), (62, 48));
        assert_eq!(q.bgra.len(), 62 * 48 * 4);
        let meio = &q.bgra[(24 * 62 + 31) * 4..][..4];
        assert!(meio[0] < 30 && meio[1] < 30 && meio[2] > 220, "{meio:?}");
        assert_eq!(meio[3], 255);
    }

    #[test]
    fn video_gravado_de_lado_sai_em_pe() {
        let v = abrir(DEITADO);
        let q = primeiro_quadro(&v);
        assert_eq!((q.largura, q.altura), (48, 62));
    }

    #[test]
    fn avisa_o_fim_e_recomeca() {
        let v = abrir(VERMELHO);
        ate_o_fim(&v);
        v.ir_para(Duration::ZERO);
        primeiro_quadro(&v);
        ate_o_fim(&v);
        assert_eq!(v.duracao().map(|d| d.as_millis() / 100), Some(4));
    }

    /// Toca até um quadro sair na `velocidade`; o que já estava a caminho quando ela mudou ainda
    /// sai na anterior. Falha se o vídeo acabar antes.
    /// Toca até um quadro sair na `velocidade`. O vídeo tem 0,4 s e o relógio do GStreamer anda
    /// mesmo com o teste parado na máquina carregada: no fim, recomeça como o GIF recomeça, até
    /// três vezes.
    fn toca_na_velocidade(v: &Video, velocidade: f64) {
        let mut voltas = 0;
        loop {
            match proximo(v) {
                Aviso::Quadro => {}
                Aviso::Fim if voltas < 3 => {
                    voltas += 1;
                    v.ir_para(Duration::ZERO);
                    continue;
                }
                outro => panic!("acabou sem chegar a {velocidade}: {outro:?}"),
            }
            v.quadro();
            // Logo depois do salto, um quadro de antes dele ainda chega e a consulta pode falhar
            // no meio da troca: vale o quadro seguinte.
            let mut consulta = gst::query::Segment::new(gst::Format::Time);
            if v.playbin.query(&mut consulta) && consulta.result().0 == velocidade {
                return;
            }
        }
    }

    #[test]
    fn velocidade_continua_depois_de_mudar_de_ponto() {
        let mut v = abrir(VERMELHO);
        primeiro_quadro(&v);
        v.velocidade(2.);
        toca_na_velocidade(&v, 2.);
        v.ir_para(Duration::ZERO);
        toca_na_velocidade(&v, 2.);
    }

    #[test]
    fn arquivo_que_nao_e_video_avisa_o_erro() {
        let v = abrir(b"isto nao e um video");
        assert!(matches!(proximo(&v), Aviso::Erro(_)));
    }
}
