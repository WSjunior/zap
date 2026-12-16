//! O vídeo da chamada entre o motor e a janela: a [`PonteVideo`] de cada chamada de vídeo e o
//! WebSocket `GET /chamadas/video`, só nas contas de pessoa.
//!
//! A janela captura, comprime e mostra; o serviço só leva os quadros já comprimidos:
//! - da janela ao motor, a câmera, em binário ([`zap_api::embrulhar_camera`]);
//! - do motor à janela, o vídeo do outro lado, em binário ([`zap_api::embrulhar_recebido`]);
//! - em texto, os pedidos de quadro-chave ([`zap_api::AvisoVideo`]) nos dois sentidos.
//!
//! Uma janela por vez; a câmera de cada ligada é um canal novo, para o canal da anterior fechar e
//! a tarefa do motor que lia dele acabar.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use axum::extract::State;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::{MethodRouter, get};
use tokio::sync::watch;

use zap_api::{AvisoVideo, QUADROS_POR_SEGUNDO, desembrulhar_camera, embrulhar_recebido};
use zap_motor_contrato::{CanaisVideo, QuadroCamera, QuadroRecebido};

use super::Chamadas;
use crate::gravador::travar;
use crate::servidor::erros::falhar_socket;

/// Quantos quadros esperam em cada sentido; cheio, o quadro novo se perde e o decodificador pede
/// um quadro-chave.
const FILA: usize = 8;

/// O vídeo de uma chamada, entre o motor e a janela.
pub(crate) struct PonteVideo {
    /// Para onde vai a câmera da janela: o canal da câmera ligada agora, ou nenhum.
    camera: Mutex<Option<async_channel::Sender<QuadroCamera>>>,
    tela: (
        async_channel::Sender<QuadroRecebido>,
        async_channel::Receiver<QuadroRecebido>,
    ),
    quadro_chave: (async_channel::Sender<()>, async_channel::Receiver<()>),
    janela: AtomicBool,
    encerrada: watch::Sender<bool>,
}

impl PonteVideo {
    pub(crate) fn nova() -> Arc<Self> {
        Arc::new(Self {
            camera: Mutex::default(),
            tela: async_channel::bounded(FILA),
            quadro_chave: async_channel::bounded(1),
            janela: AtomicBool::new(false),
            encerrada: watch::Sender::new(false),
        })
    }

    /// Os canais de uma câmera que liga agora; a anterior, se havia, para de receber.
    pub(crate) fn canais(&self) -> CanaisVideo {
        let (enviar, camera) = async_channel::bounded(FILA);
        *travar(&self.camera) = Some(enviar);
        CanaisVideo {
            camera,
            quadros_por_segundo: QUADROS_POR_SEGUNDO,
            tela: self.tela.0.clone(),
        }
    }

    /// A câmera desligou: o que a janela ainda mandar se perde.
    pub(crate) fn soltar_camera(&self) {
        travar(&self.camera).take();
    }

    /// O motor pediu um quadro-chave à câmera; vai à janela na próxima volta.
    pub(crate) fn pedir_quadro_chave(&self) {
        let _ = self.quadro_chave.0.try_send(());
    }

    /// A chamada acabou: a janela conectada é desligada.
    pub(crate) fn encerrar(&self) {
        self.soltar_camera();
        self.encerrada.send_replace(true);
    }

    fn camera(&self, quadro: QuadroCamera) {
        let camera = travar(&self.camera).clone();
        if let Some(camera) = camera {
            // Motor lento: o quadro se perde, a janela não espera.
            let _ = camera.try_send(quadro);
        }
    }
}

/// O WebSocket `GET /chamadas/video` sobre as `chamadas` da conta.
pub(crate) fn rota_video(chamadas: Chamadas) -> MethodRouter {
    get(conectar).with_state(chamadas)
}

async fn conectar(State(chamadas): State<Chamadas>, ws: WebSocketUpgrade) -> Response {
    let Some(ponte) = chamadas.ponte_video() else {
        return falhar_socket(StatusCode::CONFLICT, "nenhuma chamada de vídeo");
    };
    if ponte.janela.swap(true, Ordering::SeqCst) {
        return falhar_socket(StatusCode::CONFLICT, "outra janela já mostra o vídeo");
    }
    let solta = Arc::clone(&ponte);
    ws.on_failed_upgrade(move |_| solta.janela.store(false, Ordering::SeqCst))
        .on_upgrade(move |socket| async move {
            sessao(&chamadas, &ponte, socket).await;
            ponte.janela.store(false, Ordering::SeqCst);
        })
}

/// Uma janela conectada, até ela fechar ou a chamada acabar.
async fn sessao(chamadas: &Chamadas, ponte: &PonteVideo, mut socket: WebSocket) {
    // O que chegou antes da janela não serve: ela começa pelo próximo quadro-chave.
    while ponte.tela.1.try_recv().is_ok() {}
    chamadas.pedir_quadro_chave();
    let mut encerrada = ponte.encerrada.subscribe();
    loop {
        let enviar = tokio::select! {
            biased;
            _ = encerrada.wait_for(|fim| *fim) => break,
            recebido = socket.recv() => {
                match recebido {
                    Some(Ok(Message::Binary(dados))) => {
                        if let Some((tempo, dados)) = desembrulhar_camera(&dados) {
                            ponte.camera(QuadroCamera { dados: dados.to_vec(), tempo });
                        }
                    }
                    Some(Ok(Message::Text(texto))) => {
                        let aviso: AvisoVideo = serde_json::from_str(texto.as_str()).unwrap_or_default();
                        if aviso.pedir_quadro_chave {
                            chamadas.pedir_quadro_chave();
                        }
                    }
                    Some(Ok(Message::Close(_)) | Err(_)) | None => break,
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                }
                continue;
            }
            Ok(()) = ponte.quadro_chave.1.recv() => {
                let aviso = AvisoVideo { quadro_chave: true, ..AvisoVideo::default() };
                Message::Text(serde_json::to_string(&aviso).unwrap_or_default().into())
            }
            Ok(quadro) = ponte.tela.1.recv() => Message::Binary(
                embrulhar_recebido(quadro.chave, quadro.orientacao, &quadro.dados).into(),
            ),
        };
        if socket.send(enviar).await.is_err() {
            break;
        }
    }
    let _ = socket.send(Message::Close(None)).await;
}
