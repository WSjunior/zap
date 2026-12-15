//! A prévia nítida do vídeo no balão: um quadro tirado do começo do arquivo, sem baixar o resto, como
//! no WhatsApp Web (`WAWebDownloadVideoThumbnail`).

use std::ffi::OsStr;
use std::io::Read as _;
use std::path::Path;
use std::sync::Arc;

use sha2::{Digest as _, Sha256};
use tokio::sync::Semaphore;
use waproto::whatsapp as wa;

use zap_motor_contrato::{MidiaBaixavel, async_trait};
use zap_regras::midia::{TipoBaixavel, hexadecimal};

use super::{Midias, Pedido, cache};
use crate::fotos::{ErroPreparo, gravar_entrada, rodar};

/// Tira o quadro de um vídeo. A implementação de produção é [`QuadroPeloFfmpeg`]; os testes trocam
/// por um dublê.
#[async_trait]
pub trait QuadroDeVideo: Send + Sync {
    /// O primeiro quadro do arquivo em JPEG. O arquivo pode estar cortado no meio.
    ///
    /// # Errors
    ///
    /// [`ErroPreparo`] quando não dá para tirar o quadro.
    async fn quadro(&self, video: &Path) -> Result<Vec<u8>, ErroPreparo>;
}

/// O [`QuadroDeVideo`] pelo ffmpeg.
#[derive(Debug, Clone, Copy, Default)]
pub struct QuadroPeloFfmpeg;

#[async_trait]
impl QuadroDeVideo for QuadroPeloFfmpeg {
    async fn quadro(&self, video: &Path) -> Result<Vec<u8>, ErroPreparo> {
        let escala = format!(
            "scale='if(gt(iw,ih),min(iw,{MAIOR_LADO}),-2)':'if(gt(iw,ih),-2,min(ih,{MAIOR_LADO}))'"
        );
        let argumentos: [&OsStr; 14] = [
            "-v".as_ref(),
            "error".as_ref(),
            "-i".as_ref(),
            video.as_os_str(),
            "-frames:v".as_ref(),
            "1".as_ref(),
            "-vf".as_ref(),
            escala.as_ref(),
            "-q:v".as_ref(),
            "3".as_ref(),
            "-f".as_ref(),
            "mjpeg".as_ref(),
            "-an".as_ref(),
            "pipe:1".as_ref(),
        ];
        rodar("ffmpeg", argumentos).await
    }
}

/// Maior lado do quadro (`VIDEO_THUMB_MAX_EDGE`).
const MAIOR_LADO: u32 = 480;

/// O mínimo que se baixa do começo do vídeo, como no WhatsApp Web.
const MINIMO: u64 = 128 * 1024;

/// Até que nível um canal conta como preto.
const PRETO: u8 = 16;

/// Quantas prévias se preparam ao mesmo tempo: uma conversa cheia de vídeos não dispara um ffmpeg
/// por balão.
const SIMULTANEAS: usize = 2;

/// Quem prepara as prévias.
pub(super) struct Previas {
    quadro: Arc<dyn QuadroDeVideo>,
    vagas: Semaphore,
}

impl Previas {
    pub(super) fn com(quadro: Arc<dyn QuadroDeVideo>) -> Self {
        Self {
            quadro,
            vagas: Semaphore::new(SIMULTANEAS),
        }
    }
}

impl Midias {
    /// O quadro nítido do vídeo da mensagem em JPEG. `None` quando a mensagem não é um vídeo, é de
    /// visualização única ou o vídeo não dá um quadro que sirva.
    ///
    /// Sai do arquivo inteiro quando ele já está no cache; senão, do primeiro segundo e, se ele não
    /// bastar, do primeiro segundo e meio.
    pub async fn previa(&self, conversa: &str, id: &str) -> Option<Vec<u8>> {
        let pedido = self.interno.pedido(conversa, id, false).await.ok()?;
        let video = video(&pedido)?;
        // O nome segue o do vídeo, e a limpeza do cache trata a prévia como os outros arquivos.
        let nome = hexadecimal(&Sha256::digest(format!("previa:{}", pedido.nome)));
        let _vaga = self.previas.vagas.acquire().await.ok()?;
        if let Some(pronta) = self.ler_do_cache(&nome).await {
            return Some(pronta);
        }
        let quadro = self.tirar_previa(&pedido, video).await?;
        if let Err(erro) = self.guardar(&nome, quadro.clone()).await {
            log::warn!("erro ao guardar a prévia do vídeo: {erro}");
        }
        Some(quadro)
    }

    async fn ler_do_cache(&self, nome: &str) -> Option<Vec<u8>> {
        let caminho = self.interno.pasta.join(nome);
        let agora = self.interno.agora();
        cache::bloqueio(move || {
            let Some(mut arquivo) = cache::abrir(&caminho, agora)? else {
                return Ok(None);
            };
            let mut dados = Vec::new();
            arquivo.read_to_end(&mut dados)?;
            Ok(Some(dados))
        })
        .await
        .ok()?
    }

    async fn tirar_previa(
        &self,
        pedido: &Pedido,
        video: &wa::message::VideoMessage,
    ) -> Option<Vec<u8>> {
        let inteiro = self.interno.pasta.join(&pedido.nome);
        if tokio::fs::try_exists(&inteiro).await.unwrap_or(false) {
            return self.quadro_que_serve(&inteiro).await;
        }
        let tamanho = video.file_length.unwrap_or_default();
        let segundos = u64::from(video.seconds.unwrap_or_default().max(1));
        for meios_segundos in [2, 3] {
            let bytes = (tamanho * meios_segundos / 2 / segundos).max(MINIMO);
            let parte = MidiaBaixavel::Video(video.clone());
            let motor = self.interno.servico.motor();
            let inicio = match motor.baixar_inicio(&parte, bytes).await {
                Ok(inicio) => inicio,
                Err(erro) => {
                    log::debug!("sem o começo do vídeo para a prévia: {erro}");
                    return None;
                }
            };
            let entrada = match gravar_entrada(inicio, "previa").await {
                Ok(entrada) => entrada,
                Err(erro) => {
                    log::warn!("erro ao preparar a prévia do vídeo: {erro}");
                    return None;
                }
            };
            if let Some(quadro) = self.quadro_que_serve(entrada.caminho()).await {
                return Some(quadro);
            }
        }
        None
    }

    /// O quadro do arquivo, menos o vazio e o todo preto.
    async fn quadro_que_serve(&self, video: &Path) -> Option<Vec<u8>> {
        match self.previas.quadro.quadro(video).await {
            Ok(quadro) => cache::bloqueio(move || Ok((!preto(&quadro)).then_some(quadro)))
                .await
                .ok()?,
            Err(erro) => {
                log::debug!("sem quadro para a prévia do vídeo: {erro}");
                None
            }
        }
    }
}

/// O vídeo da mensagem, quando dá para mostrar a prévia dele.
fn video(pedido: &Pedido) -> Option<&wa::message::VideoMessage> {
    let video = match pedido.tipo {
        TipoBaixavel::Video => pedido.mensagem.video_message.as_option(),
        TipoBaixavel::VideoRedondo => pedido.mensagem.ptv_message.as_option(),
        _ => None,
    }?;
    (!video.view_once.unwrap_or_default()).then_some(video)
}

/// Se o quadro não mostra nada: todo preto, ou nem uma imagem é.
fn preto(quadro: &[u8]) -> bool {
    image::load_from_memory(quadro)
        .map_or(true, |i| i.to_rgb8().iter().all(|canal| *canal <= PRETO))
}
