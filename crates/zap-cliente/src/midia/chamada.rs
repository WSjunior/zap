//! O vídeo da chamada na janela, pelo GStreamer do sistema: a câmera (captura, prévia e
//! compressão H.264) e a tela do outro lado (descompressão). O serviço só leva os quadros já
//! comprimidos, pelo WebSocket `/chamadas/video` ([`zap_sock::ConexaoVideo`]).
//!
//! A compressão segue o exemplo da biblioteca do WhatsApp: H.264 baseline, sem quadros B, um
//! quadro-chave a cada 3 s e os cabeçalhos repetidos, em 1280x720 a 20 quadros por segundo.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Arc, Mutex, PoisonError};

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use gstreamer_video as gst_video;

use zap_api::QUADROS_POR_SEGUNDO;
use zap_sock::{Cliente, DoVideo, Encerrador, ParaVideo};

use super::video::{Aviso, ErroVideo, Quadro, quadro_da_amostra};

/// Quantos quadros da câmera esperam o WebSocket; cheio, o quadro novo se perde.
const FILA_CAMERA: usize = 8;

/// Kbit/s da câmera comprimida.
const TAXA_KBPS: u32 = 1500;
/// A fonte da câmera: o V4L2 no Linux e o Media Foundation no Windows.
#[cfg(not(windows))]
const CAMERA: &str = "v4l2src";
#[cfg(windows)]
const CAMERA: &str = "mfvideosrc";

/// O tempo do buffer em nanossegundos no relógio de 90 kHz do RTP.
fn tempo_90khz(nanos: u64) -> u32 {
    // O RTP dá a volta nos 32 bits: o resto é o próprio relógio.
    let tempo = u128::from(nanos) * 90_000 / 1_000_000_000 % (1 << 32);
    u32::try_from(tempo).unwrap_or_default()
}

/// O elemento do GStreamer que gira o quadro do outro lado pela orientação dele (quartos de
/// volta no sentido horário).
fn giro(orientacao: u8) -> &'static str {
    match orientacao & 3 {
        1 => "clockwise",
        2 => "rotate-180",
        3 => "counterclockwise",
        _ => "none",
    }
}

/// A câmera ligada: captura, mostra a prévia (espelhada, como o WhatsApp mostra a própria
/// imagem) e comprime.
pub(crate) struct Camera {
    pipeline: gst::Pipeline,
    previa: Arc<Mutex<Option<Quadro>>>,
}

impl Camera {
    /// Abre a câmera do sistema. Cada quadro comprimido vai a `comprimido` com o tempo de
    /// captura (90 kHz); cada quadro novo da prévia sai como [`Aviso::Quadro`] em `avisos`, e a
    /// falha da câmera como [`Aviso::Erro`]. Demora: chamar fora da thread da janela.
    fn abrir(
        comprimido: impl Fn(u32, Vec<u8>) + Send + Sync + 'static,
        avisos: async_channel::Sender<Aviso>,
    ) -> Result<(Self, gst_app::AppSink), ErroVideo> {
        gst::init()?;
        let codificador = if gst::ElementFactory::find("x264enc").is_some() {
            format!(
                "x264enc tune=zerolatency speed-preset=ultrafast bitrate={TAXA_KBPS} \
                 key-int-max={} bframes=0 aud=true byte-stream=true",
                QUADROS_POR_SEGUNDO * 3
            )
        } else if gst::ElementFactory::find("mfh264enc").is_some() {
            // O codificador do próprio Windows (Media Foundation), no lugar do x264 que o
            // GStreamer do Windows não traz.
            format!(
                "mfh264enc low-latency=true quality-vs-speed=0 bitrate={TAXA_KBPS} \
                 gop-size={} bframes=0 cabac=false",
                QUADROS_POR_SEGUNDO * 3
            )
        } else {
            format!(
                "openh264enc complexity=low rate-control=bitrate bitrate={} gop-size={}",
                TAXA_KBPS * 1000,
                QUADROS_POR_SEGUNDO * 3
            )
        };
        // A câmera escolhe o primeiro formato que tiver: MJPEG em 720p dá 30 quadros por
        // segundo onde o bruto só dá 10.
        let descricao = format!(
            "{CAMERA} ! capsfilter caps=\"image/jpeg,width=1280,height=720;\
             video/x-raw,width=1280,height=720;image/jpeg;video/x-raw\" ! decodebin ! \
             videoconvert ! videoscale ! videorate ! \
             video/x-raw,width=1280,height=720,framerate={QUADROS_POR_SEGUNDO}/1,pixel-aspect-ratio=1/1 ! \
             tee name=t \
             t. ! queue leaky=downstream max-size-buffers=2 ! videoconvert ! video/x-raw,format=I420 ! \
             {codificador} ! \
             video/x-h264,profile=constrained-baseline,stream-format=byte-stream,alignment=au ! \
             appsink name=comprimido sync=false max-buffers={FILA_CAMERA} drop=true \
             t. ! queue leaky=downstream max-size-buffers=1 ! videoscale ! \
             video/x-raw,width=320,height=180 ! videoflip method=horizontal-flip ! videoconvert ! \
             appsink name=previa sync=false"
        );
        let pipeline = gst::parse::launch(&descricao)?
            .downcast::<gst::Pipeline>()
            .map_err(|_| ErroVideo::Gst("o pipeline da câmera não é um pipeline".into()))?;
        let pegar = |nome: &str| {
            pipeline
                .by_name(nome)
                .and_then(|e| e.downcast::<gst_app::AppSink>().ok())
                .ok_or_else(|| ErroVideo::Gst(format!("sem a saída {nome}")))
        };
        let saida = pegar("comprimido")?;
        saida.set_callbacks(
            gst_app::AppSinkCallbacks::builder()
                .new_sample(move |s| {
                    let amostra = s.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                    if let Some(buffer) = amostra.buffer()
                        && let Ok(mapa) = buffer.map_readable()
                    {
                        let tempo = tempo_90khz(buffer.pts().map_or(0, gst::ClockTime::nseconds));
                        comprimido(tempo, mapa.to_vec());
                    }
                    Ok(gst::FlowSuccess::Ok)
                })
                .build(),
        );
        let previa = Arc::new(Mutex::new(None));
        let tela = pegar("previa")?;
        tela.set_caps(Some(
            &gst_video::VideoCapsBuilder::new()
                .format(gst_video::VideoFormat::Bgra)
                .build(),
        ));
        tela.set_callbacks(guardar_quadros(&previa, &avisos));
        avisar_erros(&pipeline, avisos);
        pipeline.set_state(gst::State::Playing)?;
        Ok((Self { pipeline, previa }, saida))
    }

    /// A prévia mais nova, uma vez só.
    fn previa(&self) -> Option<Quadro> {
        self.previa
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }
}

impl Drop for Camera {
    fn drop(&mut self) {
        // Parar espera as threads do GStreamer: fora da thread da janela.
        let pipeline = self.pipeline.clone();
        std::thread::spawn(move || {
            let _ = pipeline.set_state(gst::State::Null);
        });
    }
}

/// O vídeo do outro lado: recebe as access units e entrega os quadros já girados.
struct TelaDoOutro {
    pipeline: gst::Pipeline,
    entrada: gst_app::AppSrc,
    giro: gst::Element,
    orientacao: AtomicU8,
    /// Sem quadro-chave desde o começo (ou desde uma perda), os quadros seguintes não se
    /// decodificam: esperam o próximo.
    sem_chave: AtomicBool,
    quadro: Arc<Mutex<Option<Quadro>>>,
}

impl TelaDoOutro {
    fn abrir(avisos: &async_channel::Sender<Aviso>) -> Result<Self, ErroVideo> {
        gst::init()?;
        let pipeline = gst::parse::launch(
            "appsrc name=entrada is-live=true do-timestamp=true format=time \
             caps=video/x-h264,stream-format=byte-stream,alignment=au ! \
             h264parse ! avdec_h264 ! videoconvert ! videoflip name=giro method=none ! \
             videoconvert ! appsink name=tela sync=false max-buffers=1 drop=true",
        )?
        .downcast::<gst::Pipeline>()
        .map_err(|_| ErroVideo::Gst("o pipeline da tela não é um pipeline".into()))?;
        let entrada = pipeline
            .by_name("entrada")
            .and_then(|e| e.downcast::<gst_app::AppSrc>().ok())
            .ok_or_else(|| ErroVideo::Gst("sem a entrada".into()))?;
        let giro = pipeline
            .by_name("giro")
            .ok_or_else(|| ErroVideo::Gst("sem o giro".into()))?;
        let tela = pipeline
            .by_name("tela")
            .and_then(|e| e.downcast::<gst_app::AppSink>().ok())
            .ok_or_else(|| ErroVideo::Gst("sem a tela".into()))?;
        tela.set_caps(Some(
            &gst_video::VideoCapsBuilder::new()
                .format(gst_video::VideoFormat::Bgra)
                .build(),
        ));
        let quadro = Arc::new(Mutex::new(None));
        tela.set_callbacks(guardar_quadros(&quadro, avisos));
        avisar_erros(&pipeline, avisos.clone());
        pipeline.set_state(gst::State::Playing)?;
        Ok(Self {
            pipeline,
            entrada,
            giro,
            orientacao: AtomicU8::new(0),
            sem_chave: AtomicBool::new(true),
            quadro,
        })
    }

    /// Entrega uma access unit; `false` quando ela não serve sem um quadro-chave antes (quem
    /// chama pede um ao outro lado).
    fn empurrar(&self, chave: bool, orientacao: u8, dados: Vec<u8>) -> bool {
        if chave {
            self.sem_chave.store(false, Ordering::SeqCst);
        } else if self.sem_chave.load(Ordering::SeqCst) {
            return false;
        }
        if self.orientacao.swap(orientacao, Ordering::SeqCst) != orientacao {
            self.giro.set_property_from_str("method", giro(orientacao));
        }
        if self
            .entrada
            .push_buffer(gst::Buffer::from_mut_slice(dados))
            .is_err()
        {
            self.sem_chave.store(true, Ordering::SeqCst);
            return false;
        }
        true
    }

    fn quadro(&self) -> Option<Quadro> {
        self.quadro
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }
}

impl Drop for TelaDoOutro {
    fn drop(&mut self) {
        let pipeline = self.pipeline.clone();
        std::thread::spawn(move || {
            let _ = pipeline.set_state(gst::State::Null);
        });
    }
}

/// O vídeo de uma chamada: a conexão com o serviço, a tela do outro lado e a câmera, quando
/// ligada. Ao soltar, fecha a conexão e para o GStreamer.
pub(crate) struct VideoDaChamada {
    para: SyncSender<ParaVideo>,
    camera: Mutex<Option<Camera>>,
    /// A saída comprimida da câmera ligada, que recebe o pedido de quadro-chave do outro lado.
    comprimido: Arc<Mutex<Option<gst_app::AppSink>>>,
    tela: Arc<TelaDoOutro>,
    /// Os avisos da câmera e da tela juntos: um quadro novo em qualquer das duas redesenha.
    avisos_enviar: async_channel::Sender<Aviso>,
    avisos: async_channel::Receiver<Aviso>,
    encerrador: Encerrador,
}

impl VideoDaChamada {
    /// Conecta ao vídeo da chamada no socket da conta. Demora: chamar fora da thread da janela.
    pub(crate) fn conectar(socket: PathBuf) -> Result<Self, String> {
        let conexao = Cliente::new(socket)
            .conectar_video()
            .map_err(|e| e.to_string())?;
        let encerrador = conexao.encerrador().map_err(|e| e.to_string())?;
        let (avisos_enviar, avisos) = async_channel::unbounded();
        let tela = Arc::new(TelaDoOutro::abrir(&avisos_enviar).map_err(|e| e.to_string())?);
        let (para, canal) = mpsc::sync_channel(FILA_CAMERA);
        let comprimido: Arc<Mutex<Option<gst_app::AppSink>>> = Arc::default();
        let (pedir, tela_ws, saida) = (para.clone(), Arc::clone(&tela), Arc::clone(&comprimido));
        let fim = avisos_enviar.clone();
        std::thread::Builder::new()
            .name("video-chamada".into())
            .spawn(move || {
                let resultado = conexao.rodar(&canal, |m| match m {
                    DoVideo::Quadro {
                        chave,
                        orientacao,
                        dados,
                    } => {
                        if !tela_ws.empurrar(chave, orientacao, dados) {
                            let _ = pedir.try_send(ParaVideo::PedirQuadroChave);
                        }
                    }
                    DoVideo::QuadroChave => {
                        let atual = saida.lock().unwrap_or_else(PoisonError::into_inner);
                        if let Some(appsink) = atual.as_ref() {
                            pedir_quadro_chave(appsink);
                        }
                    }
                });
                if let Err(e) = resultado {
                    log::warn!("vídeo da chamada caiu: {e}");
                }
                let _ = fim.try_send(Aviso::Fim);
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            para,
            camera: Mutex::default(),
            comprimido,
            tela,
            avisos_enviar,
            avisos,
            encerrador,
        })
    }

    /// Os avisos de quadro novo (da câmera ou do outro lado), de erro e do fim da conexão.
    pub(crate) fn avisos(&self) -> async_channel::Receiver<Aviso> {
        self.avisos.clone()
    }

    /// Liga a câmera desta conta. Demora: chamar fora da thread da janela.
    pub(crate) fn ligar_camera(&self) -> Result<(), String> {
        if self.camera_ligada() {
            return Ok(());
        }
        let para = self.para.clone();
        let (camera, saida) = Camera::abrir(
            move |tempo, dados| {
                // Fila cheia: o quadro se perde, a câmera não espera.
                let _ = para.try_send(ParaVideo::Camera { tempo, dados });
            },
            self.avisos_enviar.clone(),
        )
        .map_err(|e| e.to_string())?;
        *self
            .comprimido
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(saida);
        *self.travar_camera() = Some(camera);
        Ok(())
    }

    pub(crate) fn desligar_camera(&self) {
        self.comprimido
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        self.travar_camera().take();
    }

    pub(crate) fn camera_ligada(&self) -> bool {
        self.travar_camera().is_some()
    }

    /// A prévia mais nova da câmera, uma vez só.
    pub(crate) fn previa(&self) -> Option<Quadro> {
        self.travar_camera().as_ref().and_then(Camera::previa)
    }

    fn travar_camera(&self) -> std::sync::MutexGuard<'_, Option<Camera>> {
        self.camera.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// O quadro mais novo do outro lado, uma vez só.
    pub(crate) fn quadro_do_outro(&self) -> Option<Quadro> {
        self.tela.quadro()
    }
}

impl Drop for VideoDaChamada {
    fn drop(&mut self) {
        self.encerrador.encerrar();
    }
}

/// Pede ao codificador um quadro-chave já no próximo quadro, com os cabeçalhos.
fn pedir_quadro_chave(appsink: &gst_app::AppSink) {
    let evento = gst_video::UpstreamForceKeyUnitEvent::builder()
        .all_headers(true)
        .build();
    if let Some(pad) = appsink.static_pad("sink") {
        pad.push_event(evento);
    }
}

/// Guarda o último quadro e avisa quando o anterior já foi levado.
fn guardar_quadros(
    quadro: &Arc<Mutex<Option<Quadro>>>,
    avisos: &async_channel::Sender<Aviso>,
) -> gst_app::AppSinkCallbacks {
    let (quadro, avisos) = (Arc::clone(quadro), avisos.clone());
    gst_app::AppSinkCallbacks::builder()
        .new_sample(move |s| {
            let amostra = s.pull_sample().map_err(|_| gst::FlowError::Eos)?;
            if let Some(novo) = quadro_da_amostra(&amostra)
                && quadro
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .replace(novo)
                    .is_none()
            {
                let _ = avisos.try_send(Aviso::Quadro);
            }
            Ok(gst::FlowSuccess::Ok)
        })
        .build()
}

/// Leva o erro do pipeline aos avisos, com o motivo.
fn avisar_erros(pipeline: &gst::Pipeline, avisos: async_channel::Sender<Aviso>) {
    if let Some(barramento) = pipeline.bus() {
        barramento.set_sync_handler(move |_, mensagem| {
            if let gst::MessageView::Error(e) = mensagem.view() {
                let _ = avisos.try_send(Aviso::Erro(e.error().to_string()));
            }
            gst::BusSyncReply::Drop
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn video_chamada_tempo_no_relogio_de_90_khz() {
        assert_eq!(tempo_90khz(0), 0);
        assert_eq!(tempo_90khz(50_000_000), 4500, "um quadro a 20 por segundo");
        assert_eq!(tempo_90khz(1_000_000_000), 90_000);
        // 47 723 s = 4 295 070 000 tiques: o relógio deu a volta nos 2^32.
        assert_eq!(tempo_90khz(47_723_000_000_000), 102_704);
    }

    #[test]
    fn video_chamada_giro_pela_orientacao() {
        assert_eq!(
            [0, 1, 2, 3, 5].map(giro),
            [
                "none",
                "clockwise",
                "rotate-180",
                "counterclockwise",
                "clockwise"
            ]
        );
    }
}
