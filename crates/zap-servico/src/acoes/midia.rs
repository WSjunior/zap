//! Envio de mídia.

use tokio::time::Instant;
use waproto::protobuf::MessageField;
use waproto::whatsapp as wa;

use zap_api::MensagemUI;
use zap_historico::Mensagem;
use zap_motor_contrato::{ErroMotor, MidiaEnviada, TipoMidia};
use zap_sock::PRAZO_ENVIO_MIDIA;

use super::erro::invalido;
use super::preparo::{Preparada, preparar_imagem};
use super::{Acoes, ErroAcao, parse_jid};
use crate::tarefa::aguardar;

/// O MIME que o WhatsApp toca como mensagem de voz.
const MIME_VOZ: &str = "audio/ogg; codecs=opus";

/// Um arquivo que a página quer mandar.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EnvioMidia {
    /// `imagem`, `video`, `documento`, `audio` (arquivo de áudio) ou `voz` (gravação do
    /// microfone, convertida em mensagem de voz).
    pub tipo: String,
    /// O tipo MIME declarado pela página.
    pub mime: String,
    /// O nome do arquivo (documentos).
    pub nome: String,
    /// A legenda.
    pub legenda: String,
    /// A mensagem citada, ou vazio.
    pub cita_id: String,
    /// O conteúdo.
    pub dados: Vec<u8>,
}

/// O arquivo pronto para subir e o que vai na mensagem além dele.
struct Pronto {
    dados: Vec<u8>,
    mime: String,
    tipo_upload: TipoMidia,
    /// O tipo no histórico: a voz entra como `audio`.
    tipo_historico: &'static str,
    preparada: Preparada,
    onda: Option<Vec<u8>>,
}

impl Acoes {
    /// Prepara, sobe e envia o arquivo, grava no histórico com a mensagem original e deixa o
    /// arquivo no cache de mídia. Preparo, subida e envio têm o prazo de mídia do socket
    /// (`zap_sock::PRAZO_ENVIO_MIDIA`), um só para os três, contado do pedido.
    ///
    /// # Errors
    ///
    /// [`ErroAcao::Invalido`] com arquivo vazio, tipo desconhecido, JID inválido ou gravação de
    /// voz que não converte; [`ErroAcao::NaoEncontrado`] sem a mensagem citada;
    /// [`ErroAcao::SemConexao`]; [`ErroAcao::Upload`] quando o preparo passou do prazo ou o
    /// arquivo não subiu (nada saiu);
    /// [`ErroAcao::Prazo`] e [`ErroAcao::Motor`] quando o envio pode ter saído.
    pub async fn enviar_midia(
        &self,
        conversa: &str,
        mut envio: EnvioMidia,
    ) -> Result<MensagemUI, ErroAcao> {
        if envio.dados.is_empty() {
            return Err(invalido("arquivo vazio"));
        }
        if !matches!(
            envio.tipo.as_str(),
            "imagem" | "video" | "documento" | "audio" | "voz"
        ) {
            return Err(invalido(format!(
                "tipo de mídia desconhecido {:?}",
                envio.tipo
            )));
        }
        let jid = parse_jid(conversa)?;
        // Um prazo só para preparar, subir e enviar, dentro do que o socket espera: o preparo
        // (ffmpeg) que passa dele desiste antes de qualquer envio.
        let limite = Instant::now() + PRAZO_ENVIO_MIDIA;
        self.garantir_conexao().await?;
        let conversa = jid.to_non_ad().to_string();
        let contexto = if envio.cita_id.is_empty() {
            None
        } else {
            Some(self.contexto_citacao(&conversa, &envio.cita_id).await?)
        };
        // O arquivo passa ao preparo sem cópia; o resto do pedido monta a mensagem.
        let dados = std::mem::take(&mut envio.dados);
        let pronto = tokio::time::timeout_at(limite, self.preparar(&envio, dados))
            .await
            .map_err(|_| ErroAcao::Upload(ErroMotor::PrazoEsgotado))??;
        let subida = self
            .subir(pronto.dados.clone(), pronto.tipo_upload, limite)
            .await?;
        let mensagem = montar_mensagem(&envio, &pronto, &subida, contexto);
        let resultado = self
            .enviar_nova(
                jid,
                mensagem,
                limite.saturating_duration_since(Instant::now()),
            )
            .await?;
        let texto = if envio.tipo == "documento" && envio.legenda.is_empty() {
            envio.nome.clone()
        } else {
            envio.legenda.clone()
        };
        let gravar = Mensagem {
            conversa,
            id: resultado.id.clone(),
            remetente: self.eu(),
            de_mim: true,
            em: self.agora(),
            tipo: pronto.tipo_historico.to_owned(),
            texto,
            cita_id: envio.cita_id.clone(),
            estado: "enviada".to_owned(),
            bruto: Vec::new(),
        };
        // A mensagem saiu: o cache e o histórico terminam mesmo que quem pediu desista.
        let acoes = self.clone();
        let dados = pronto.dados;
        let tarefa = tokio::spawn(async move {
            acoes.guardar_enviada(&resultado.mensagem, dados).await;
            acoes.registrar_enviada(gravar, &resultado.mensagem).await
        });
        Ok(aguardar(tarefa).await)
    }

    /// O arquivo convertido (voz) e os dados da mensagem (dimensões, duração, miniatura).
    async fn preparar(&self, envio: &EnvioMidia, dados: Vec<u8>) -> Result<Pronto, ErroAcao> {
        let mut pronto = Pronto {
            dados,
            mime: envio.mime.clone(),
            tipo_upload: TipoMidia::Documento,
            tipo_historico: "documento",
            preparada: Preparada::default(),
            onda: None,
        };
        match envio.tipo.as_str() {
            "imagem" => {
                let dados = pronto.dados.clone();
                pronto.tipo_upload = TipoMidia::Imagem;
                pronto.tipo_historico = "imagem";
                pronto.preparada = tokio::task::spawn_blocking(move || preparar_imagem(&dados))
                    .await
                    .unwrap_or_default();
            }
            "video" => {
                pronto.tipo_upload = TipoMidia::Video;
                pronto.tipo_historico = "video";
                pronto.preparada = self.preparador.video(pronto.dados.clone()).await;
            }
            "audio" => {
                pronto.tipo_upload = TipoMidia::Audio;
                pronto.tipo_historico = "audio";
                pronto.mime = mime_de_audio(&envio.mime);
                // Do vídeo só interessa a duração.
                pronto.preparada.duracao =
                    self.preparador.video(pronto.dados.clone()).await.duracao;
            }
            "voz" => {
                let voz = self
                    .preparador
                    .voz(std::mem::take(&mut pronto.dados))
                    .await
                    .map_err(|erro| invalido(erro.to_string()))?;
                pronto.tipo_upload = TipoMidia::Audio;
                pronto.tipo_historico = "audio";
                pronto.mime = MIME_VOZ.to_owned();
                pronto.dados = voz.ogg;
                pronto.preparada.duracao = voz.segundos;
                pronto.onda = (!voz.onda.is_empty()).then_some(voz.onda);
            }
            _ => {}
        }
        if pronto.mime.is_empty() {
            pronto.mime = "application/octet-stream".to_owned();
        }
        Ok(pronto)
    }

    /// Sobe o arquivo ao CDN até o `limite`.
    async fn subir(
        &self,
        dados: Vec<u8>,
        tipo: TipoMidia,
        limite: Instant,
    ) -> Result<MidiaEnviada, ErroAcao> {
        match tokio::time::timeout_at(limite, self.motor().subir_midia(dados, tipo)).await {
            Ok(Ok(subida)) => Ok(subida),
            Ok(Err(erro)) => Err(ErroAcao::Upload(erro)),
            Err(_) => Err(ErroAcao::Upload(ErroMotor::PrazoEsgotado)),
        }
    }

    /// Põe o arquivo enviado no cache, com o nome pelo hash do cifrado: abrir a mídia depois não
    /// baixa de volta.
    async fn guardar_enviada(&self, enviada: &wa::Message, dados: Vec<u8>) {
        let Some(midias) = &self.midias else {
            return;
        };
        let Some((_, nome)) = zap_regras::midia::parte_baixavel(enviada) else {
            return;
        };
        if let Err(erro) = midias.guardar(&nome, dados).await {
            log::warn!("não foi possível guardar a mídia enviada no cache: {erro}");
        }
    }
}

/// A mensagem de mídia com o que subiu.
fn montar_mensagem(
    envio: &EnvioMidia,
    pronto: &Pronto,
    subida: &MidiaEnviada,
    contexto: Option<wa::ContextInfo>,
) -> wa::Message {
    let legenda = (!envio.legenda.is_empty()).then(|| envio.legenda.clone());
    let sem_zero = |v: u32| (v != 0).then_some(v);
    let miniatura =
        (!pronto.preparada.miniatura.is_empty()).then(|| pronto.preparada.miniatura.clone());
    let contexto = contexto.map_or_else(MessageField::none, MessageField::some);
    let p = &pronto.preparada;
    let mut mensagem = wa::Message::default();
    match pronto.tipo_historico {
        "imagem" => {
            let mut m = wa::message::ImageMessage::default();
            m.caption = legenda;
            m.mimetype = Some(pronto.mime.clone());
            m.url = Some(subida.url.clone());
            m.direct_path = Some(subida.direct_path.clone());
            m.media_key = Some(subida.chave.to_vec());
            m.file_enc_sha256 = Some(subida.sha256_cifrado.to_vec());
            m.file_sha256 = Some(subida.sha256.to_vec());
            m.file_length = Some(subida.tamanho);
            m.width = sem_zero(p.largura);
            m.height = sem_zero(p.altura);
            m.jpeg_thumbnail = miniatura;
            m.context_info = contexto;
            mensagem.image_message = MessageField::some(m);
        }
        "video" => {
            let mut m = wa::message::VideoMessage::default();
            m.caption = legenda;
            m.mimetype = Some(pronto.mime.clone());
            m.url = Some(subida.url.clone());
            m.direct_path = Some(subida.direct_path.clone());
            m.media_key = Some(subida.chave.to_vec());
            m.file_enc_sha256 = Some(subida.sha256_cifrado.to_vec());
            m.file_sha256 = Some(subida.sha256.to_vec());
            m.file_length = Some(subida.tamanho);
            m.seconds = sem_zero(p.duracao);
            m.width = sem_zero(p.largura);
            m.height = sem_zero(p.altura);
            m.jpeg_thumbnail = miniatura;
            m.context_info = contexto;
            mensagem.video_message = MessageField::some(m);
        }
        "audio" => {
            let mut m = wa::message::AudioMessage::default();
            m.mimetype = Some(pronto.mime.clone());
            m.url = Some(subida.url.clone());
            m.direct_path = Some(subida.direct_path.clone());
            m.media_key = Some(subida.chave.to_vec());
            m.file_enc_sha256 = Some(subida.sha256_cifrado.to_vec());
            m.file_sha256 = Some(subida.sha256.to_vec());
            m.file_length = Some(subida.tamanho);
            m.seconds = sem_zero(p.duracao);
            m.ptt = Some(envio.tipo == "voz");
            m.waveform = pronto.onda.clone();
            m.context_info = contexto;
            mensagem.audio_message = MessageField::some(m);
        }
        _ => {
            let nome = if envio.nome.is_empty() {
                "arquivo"
            } else {
                envio.nome.as_str()
            };
            let mut m = wa::message::DocumentMessage::default();
            m.caption = legenda;
            m.mimetype = Some(pronto.mime.clone());
            m.url = Some(subida.url.clone());
            m.direct_path = Some(subida.direct_path.clone());
            m.media_key = Some(subida.chave.to_vec());
            m.file_enc_sha256 = Some(subida.sha256_cifrado.to_vec());
            m.file_sha256 = Some(subida.sha256.to_vec());
            m.file_length = Some(subida.tamanho);
            m.file_name = Some(nome.to_owned());
            m.title = Some(sem_extensao(nome).to_owned());
            m.context_info = contexto;
            mensagem.document_message = MessageField::some(m);
        }
    }
    mensagem
}

/// O nome sem a extensão (o que vem depois do último ponto); ponto no início não é extensão.
fn sem_extensao(nome: &str) -> &str {
    match nome.rfind('.') {
        Some(i) if i > 0 => &nome[..i],
        _ => nome,
    }
}

/// O WhatsApp só toca `.ogg` declarado como opus: `audio/ogg` sem o codec chega ao celular como
/// áudio que não abre.
fn mime_de_audio(mime: &str) -> String {
    let base = mime.split(';').next().unwrap_or_default().trim();
    if base.eq_ignore_ascii_case("audio/ogg") || base.eq_ignore_ascii_case("audio/opus") {
        MIME_VOZ.to_owned()
    } else {
        mime.to_owned()
    }
}
