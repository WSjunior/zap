//! Mensagens anteriores pedidas ao celular.

use zap_motor_contrato::RefMensagem;

use super::erro::invalido;
use super::{Acoes, ErroAcao, parse_jid};

/// Tamanho de cada pedido ao celular.
const QUANTAS_ANTERIORES: i32 = 50;

impl Acoes {
    /// Pede ao celular as mensagens anteriores à mais antiga do histórico, como o "carregar
    /// mensagens mais antigas" do WhatsApp Web. A resposta chega depois, como um lote de
    /// histórico sob demanda, e o gravador avisa a janela com o evento `antigas`.
    ///
    /// # Errors
    ///
    /// [`ErroAcao::Invalido`] com JID inválido ou sem mensagem de referência (400);
    /// [`ErroAcao::SemConexao`]; [`ErroAcao::Recusado`], [`ErroAcao::Motor`] e [`ErroAcao::Prazo`]
    /// quando o pedido falha.
    pub async fn carregar_anteriores(&self, conversa: &str) -> Result<(), ErroAcao> {
        let jid = parse_jid(conversa)?.to_non_ad();
        let c = jid.to_string();
        let Some(chave) = self
            .servico
            .banco()
            .ler(move |h| h.primeira_mensagem(&c))
            .await?
        else {
            return Err(invalido(
                "a conversa não tem mensagens a partir das quais pedir as anteriores",
            ));
        };
        self.garantir_conexao().await?;
        // O celular guarda as conversas diretas pelo @lid (é assim que elas vêm no app state).
        let mut chat = jid;
        if chat.is_pn()
            && let Ok(Some(par)) = self.motor().par_lid(&chat).await
        {
            chat = par.lid.to_non_ad();
        }
        let remetente = if chave.de_mim || chave.remetente.is_empty() {
            None
        } else {
            chave.remetente.parse().ok()
        };
        let referencia = RefMensagem::nova(chat, chave.id, remetente, chave.de_mim)?;
        // O horário vai em segundos, mesmo no campo `OldestMsgTimestampMS`, o que o celular
        // aceita.
        self.prazo(
            self.motor()
                .pedir_mensagens_antigas(&referencia, chave.em, QUANTAS_ANTERIORES),
        )
        .await?;
        Ok(())
    }
}
