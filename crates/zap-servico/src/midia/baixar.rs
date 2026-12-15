//! O download de uma mídia pelo motor, com o reenvio pelo celular quando ela venceu no servidor.

use std::path::Path;
use std::sync::Arc;

use wacore_binary::Jid;
use waproto::protobuf::Message as _;
use waproto::whatsapp as wa;

use zap_motor_contrato::{ErroMotor, MidiaBaixavel, RefMensagem};
use zap_regras::midia::TipoBaixavel;

use super::{ErroMidia, Interno, Pedido, cache};
use crate::arquivo::{self, Temporario};

impl Interno {
    /// Baixa a mídia para o cache. Com a mídia vencida no servidor, pede o reenvio ao celular e
    /// baixa de novo quando o pedido traz `reenviar`; sem ele, responde indisponível na hora.
    pub(super) async fn baixar(&self, mut pedido: Pedido) -> Result<(), ErroMidia> {
        let pasta = self.pasta.clone();
        let caminho = self.pasta.join(&pedido.nome);
        let existe = caminho.clone();
        let ja_no_cache = cache::bloqueio(move || {
            arquivo::criar_pasta(&pasta)?;
            // Outra busca pode ter terminado entre a abertura e o registro desta.
            existe.try_exists()
        })
        .await?;
        if ja_no_cache {
            return Ok(());
        }
        // Apagado ao soltar: o download que falha ou é cancelado não deixa sobra.
        let temporario = Temporario::em(&self.pasta, cache::BAIXANDO, &pedido.nome);
        let mut resultado = self.baixar_para(&pedido, temporario.caminho()).await;
        if matches!(resultado, Err(ErroMotor::MidiaVencida)) {
            if !pedido.reenviar {
                return Err(ErroMidia::Indisponivel);
            }
            self.pedir_reenvio(&mut pedido).await?;
            resultado = self.baixar_para(&pedido, temporario.caminho()).await;
            if matches!(resultado, Err(ErroMotor::MidiaVencida)) {
                return Err(ErroMidia::Indisponivel);
            }
        }
        resultado?;
        let agora = self.agora();
        let origem = temporario.caminho().to_path_buf();
        let destino = caminho.clone();
        cache::bloqueio(move || cache::publicar(&origem, &destino, agora)).await?;
        self.limpar(caminho).await;
        Ok(())
    }

    async fn baixar_para(&self, pedido: &Pedido, destino: &Path) -> Result<(), ErroMotor> {
        let parte = baixavel(&pedido.mensagem, pedido.tipo).ok_or(
            ErroMotor::ReferenciaInvalida("a mensagem não tem a parte baixável"),
        )?;
        self.servico.motor().baixar_midia(&parte, destino).await?;
        Ok(())
    }

    /// Pede ao celular que suba a mídia de novo e troca o caminho na mensagem, no pedido e no
    /// histórico.
    async fn pedir_reenvio(&self, pedido: &mut Pedido) -> Result<(), ErroMidia> {
        let (c, i) = (pedido.conversa.clone(), pedido.id.clone());
        let original = self
            .servico
            .banco()
            .ler(move |h| h.mensagem_por_id(&c, &i))
            .await
            .map_err(|erro| ErroMidia::Servico(Arc::new(erro)))?;
        let chat: Jid = pedido
            .conversa
            .parse()
            .map_err(|_| ErroMotor::ReferenciaInvalida("conversa da mídia inválida"))?;
        let remetente = original.remetente.parse::<Jid>().ok();
        let alvo = RefMensagem::nova(chat, pedido.id.clone(), remetente, original.de_mim)?;
        // Sem a chave inteira, o celular não acha a mídia: não há o que pedir.
        let chave = chave_midia(&pedido.mensagem, pedido.tipo)
            .and_then(|chave| <[u8; 32]>::try_from(chave).ok())
            .ok_or(ErroMidia::Indisponivel)?;
        let caminho = match self.servico.motor().reenviar_midia(&alvo, &chave).await {
            Ok(caminho) => caminho,
            // Sem resposta do celular a tempo é mídia indisponível.
            Err(ErroMotor::MidiaIndisponivel | ErroMotor::PrazoEsgotado) => {
                return Err(ErroMidia::Indisponivel);
            }
            Err(erro) => return Err(erro.into()),
        };
        trocar_caminho(&mut pedido.mensagem, pedido.tipo, caminho);
        let bruto = pedido.mensagem.encode_to_vec();
        let (c, i) = (pedido.conversa.clone(), pedido.id.clone());
        if let Err(erro) = self
            .servico
            .banco()
            .usar(move |h| h.atualizar_bruto(&c, &i, &bruto))
            .await
        {
            log::warn!("erro ao gravar o novo caminho da mídia: {erro}");
        }
        Ok(())
    }
}

/// A parte da mensagem que o motor baixa.
fn baixavel(mensagem: &wa::Message, tipo: TipoBaixavel) -> Option<MidiaBaixavel> {
    let m = mensagem;
    match tipo {
        TipoBaixavel::Imagem => m
            .image_message
            .as_option()
            .cloned()
            .map(MidiaBaixavel::Imagem),
        TipoBaixavel::Video => m
            .video_message
            .as_option()
            .cloned()
            .map(MidiaBaixavel::Video),
        TipoBaixavel::VideoRedondo => m.ptv_message.as_option().cloned().map(MidiaBaixavel::Video),
        TipoBaixavel::Audio => m
            .audio_message
            .as_option()
            .cloned()
            .map(MidiaBaixavel::Audio),
        TipoBaixavel::Documento => m
            .document_message
            .as_option()
            .cloned()
            .map(MidiaBaixavel::Documento),
        TipoBaixavel::Figurinha => m
            .sticker_message
            .as_option()
            .cloned()
            .map(MidiaBaixavel::Figurinha),
        TipoBaixavel::ImagemLink => m
            .extended_text_message
            .as_option()
            .cloned()
            .map(|x| MidiaBaixavel::ImagemLink(Box::new(x))),
    }
}

/// A chave da mídia da parte baixável.
fn chave_midia(mensagem: &wa::Message, tipo: TipoBaixavel) -> Option<&[u8]> {
    let m = mensagem;
    let chave = match tipo {
        TipoBaixavel::Imagem => &m.image_message.as_option()?.media_key,
        TipoBaixavel::Video => &m.video_message.as_option()?.media_key,
        TipoBaixavel::VideoRedondo => &m.ptv_message.as_option()?.media_key,
        TipoBaixavel::Audio => &m.audio_message.as_option()?.media_key,
        TipoBaixavel::Documento => &m.document_message.as_option()?.media_key,
        TipoBaixavel::Figurinha => &m.sticker_message.as_option()?.media_key,
        TipoBaixavel::ImagemLink => &m.extended_text_message.as_option()?.media_key,
    };
    chave.as_deref()
}

/// Troca o caminho direto da parte baixável.
fn trocar_caminho(mensagem: &mut wa::Message, tipo: TipoBaixavel, caminho: String) {
    let m = mensagem;
    let direto = match tipo {
        TipoBaixavel::Imagem => m.image_message.as_option_mut().map(|x| &mut x.direct_path),
        TipoBaixavel::Video => m.video_message.as_option_mut().map(|x| &mut x.direct_path),
        TipoBaixavel::VideoRedondo => m.ptv_message.as_option_mut().map(|x| &mut x.direct_path),
        TipoBaixavel::Audio => m.audio_message.as_option_mut().map(|x| &mut x.direct_path),
        TipoBaixavel::Documento => m
            .document_message
            .as_option_mut()
            .map(|x| &mut x.direct_path),
        TipoBaixavel::Figurinha => m
            .sticker_message
            .as_option_mut()
            .map(|x| &mut x.direct_path),
        TipoBaixavel::ImagemLink => m
            .extended_text_message
            .as_option_mut()
            .map(|x| &mut x.thumbnail_direct_path),
    };
    if let Some(direto) = direto {
        *direto = Some(caminho);
    }
}
