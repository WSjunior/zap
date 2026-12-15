//! Referências a mensagens, pedidos de envio e recibos de leitura.

use std::sync::Arc;

use wacore_binary::{Jid, JidExt};
use waproto::whatsapp as wa;

use crate::erro::ErroMotor;

/// Endereço de uma mensagem já existente: conversa, ID, autor e se foi enviada por esta conta.
///
/// É o `MessageRef` da whatsapp-rust sem o tempo de vida emprestado. O construtor aplica as mesmas
/// regras do `MessageRef::new` (`wacore/src/types/message_ref.rs:204-229`), para o serviço receber
/// o erro antes de chamar o motor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefMensagem {
    chat: Jid,
    id: String,
    remetente: Option<Jid>,
    de_mim: bool,
}

impl RefMensagem {
    /// Monta a referência.
    ///
    /// `remetente` é o autor da mensagem; em grupo (e em lista de transmissão e status) ele é
    /// obrigatório quando a mensagem não é desta conta.
    ///
    /// # Errors
    ///
    /// [`ErroMotor::ReferenciaInvalida`] quando o ID é vazio, quando a conversa é um canal (canal
    /// não usa esta referência), quando o remetente tem usuário vazio ou quando falta o remetente
    /// de uma mensagem alheia em grupo.
    pub fn nova(
        chat: Jid,
        id: impl Into<String>,
        remetente: Option<Jid>,
        de_mim: bool,
    ) -> Result<Self, ErroMotor> {
        let id = id.into();
        if id.is_empty() {
            return Err(ErroMotor::ReferenciaInvalida("ID da mensagem vazio"));
        }
        if chat.is_newsletter() {
            return Err(ErroMotor::ReferenciaInvalida(
                "canal não usa referência de conversa",
            ));
        }
        if remetente.as_ref().is_some_and(|r| r.user.is_empty()) {
            return Err(ErroMotor::ReferenciaInvalida("remetente sem usuário"));
        }
        let conversa_coletiva =
            chat.is_group() || chat.is_status_broadcast() || chat.is_broadcast_list();
        if conversa_coletiva && !de_mim && remetente.is_none() {
            return Err(ErroMotor::ReferenciaInvalida(
                "falta o remetente da mensagem em grupo",
            ));
        }
        Ok(Self {
            chat,
            id,
            remetente,
            de_mim,
        })
    }

    /// Conversa da mensagem.
    pub fn chat(&self) -> &Jid {
        &self.chat
    }

    /// ID da mensagem.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Autor da mensagem, quando informado.
    pub fn remetente(&self) -> Option<&Jid> {
        self.remetente.as_ref()
    }

    /// Se a mensagem foi enviada por esta conta.
    pub fn de_mim(&self) -> bool {
        self.de_mim
    }
}

/// Enquete existente, com o que a criptografia do voto precisa: a mensagem, o criador e o segredo
/// de 32 bytes da criação (`message_context_info.message_secret` da `PollCreationMessage`).
///
/// A whatsapp-rust não devolve o segredo nem o criador ao chamador (o `PollRef` recebe os dois
/// prontos, `src/features/creation.rs:85-99`) e não guarda os segredos para achar o remetente
/// real. O serviço monta esta referência só com o que gravou no histórico:
///
/// - `segredo`: o `message_context_info.message_secret` do bruto da enquete;
/// - `criador`: o remetente gravado junto do bruto. Na enquete recebida é o
///   [`OrigemMensagem::remetente`](crate::OrigemMensagem::remetente) da mensagem; na enviada por
///   esta conta é o [`ResultadoEnvio::remetente`] do envio, que o serviço grava em vez do telefone
///   da conta.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefEnquete {
    /// Mensagem de criação da enquete.
    pub mensagem: RefMensagem,
    /// Identidade com que a enquete saiu (`@lid` ou telefone, sem aparelho): o voto é cifrado
    /// com ela, e trocar uma pela outra faz os outros não conseguirem ler o voto.
    pub criador: Jid,
    /// Segredo da mensagem de criação.
    pub segredo: Vec<u8>,
}

/// Mensagem a enviar.
#[derive(Debug, Clone, PartialEq)]
pub struct PedidoEnvio {
    /// Destino: contato, grupo ou canal.
    pub para: Jid,
    /// Conteúdo já montado (texto, mídia, reação, enquete, lista de aprovação...).
    pub mensagem: wa::Message,
    /// ID escolhido pelo serviço (`SendOptions::with_message_id`), como no menu de aprovação do
    /// Hermes. `None` deixa o motor gerar.
    pub id: Option<String>,
    /// Temporizador de mensagens temporárias da conversa, em segundos
    /// (`SendOptions::ephemeral_expiration`).
    pub expiracao_efemera: Option<u32>,
}

impl PedidoEnvio {
    /// Pedido com o ID e a expiração escolhidos pelo motor.
    pub fn new(para: Jid, mensagem: wa::Message) -> Self {
        Self {
            para,
            mensagem,
            id: None,
            expiracao_efemera: None,
        }
    }

    /// Envia com este ID.
    #[must_use]
    pub fn com_id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }

    /// Envia com este temporizador de mensagens temporárias, em segundos.
    #[must_use]
    pub fn com_expiracao(mut self, segundos: u32) -> Self {
        self.expiracao_efemera = Some(segundos);
        self
    }
}

/// O que o motor enviou (`SendResult`, `src/send/mod.rs:1279`).
#[derive(Debug, Clone, PartialEq)]
pub struct ResultadoEnvio {
    /// ID da mensagem enviada. Na revogação é o ID da própria revogação.
    pub id: String,
    /// Destino efetivo.
    pub para: Jid,
    /// Identidade com que esta conta assinou o envio (`@lid` ou telefone, sem aparelho): a que o
    /// ramo de cifra escolheu, não uma consulta posterior que pode trocar de endereçamento. É o
    /// que o serviço grava como remetente da enquete.
    ///
    /// O `zap-motor` o preenche com o `creator` que o envio de criação devolve
    /// (`send_creation_message`, capturado nos dois ramos de cifra, grupos e conversas diretas).
    /// No commit fixado essa função é `pub(crate)` e o `SendResult` público não traz o campo; a
    /// cópia da whatsapp-rust em `vendor/whatsapp-rust` acrescenta a variante pública
    /// `send_creation_message_with_options`, com o ID e a expiração do pedido (motivo e diff no
    /// `ORIGEM.md` dela). Canal, lista de transmissão e status não passam por ela, e edição,
    /// revogação e voto não devolvem a identidade: nesses o remetente é o telefone da conta.
    pub remetente: Jid,
    /// A mensagem como foi cifrada, depois dos ajustes do motor.
    pub mensagem: Arc<wa::Message>,
}

/// Recibo que esta conta manda ao ler ou ouvir mensagens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TipoLeitura {
    /// `read`: o remetente vê os dois tiques azuis, se a privacidade da conta deixar.
    Lida,
    /// `read-self`: só os outros aparelhos desta conta ficam sabendo (modo anônimo).
    LidaSoParaMim,
    /// `played`: áudio ou vídeo reproduzido.
    Tocada,
    /// `played-self`: reprodução avisada só aos outros aparelhos desta conta.
    TocadaSoParaMim,
}

/// Atividade desta conta numa conversa.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EstadoConversa {
    /// Digitando.
    Digitando,
    /// Gravando áudio (`composing` com `media="audio"`).
    GravandoAudio,
    /// Parou de digitar ou gravar.
    Pausado,
}

/// Presença global desta conta.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Presenca {
    /// Online.
    Disponivel,
    /// Offline.
    Indisponivel,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grupo() -> Jid {
        "120363000000000001@g.us".parse().expect("JID de grupo")
    }

    fn contato() -> Jid {
        "5562900000001@s.whatsapp.net"
            .parse()
            .expect("JID de contato")
    }

    #[test]
    fn referencia_recusa_id_vazio() {
        assert_eq!(
            RefMensagem::nova(contato(), "", None, true),
            Err(ErroMotor::ReferenciaInvalida("ID da mensagem vazio"))
        );
    }

    #[test]
    fn referencia_de_mensagem_alheia_em_grupo_exige_remetente() {
        assert_eq!(
            RefMensagem::nova(grupo(), "3EB0AAAA", None, false),
            Err(ErroMotor::ReferenciaInvalida(
                "falta o remetente da mensagem em grupo"
            ))
        );
    }

    #[test]
    fn referencia_de_mensagem_propria_em_grupo_dispensa_remetente() {
        let r = RefMensagem::nova(grupo(), "3EB0AAAA", None, true).expect("referência");
        assert_eq!(
            (r.chat(), r.id(), r.remetente(), r.de_mim()),
            (&grupo(), "3EB0AAAA", None, true)
        );
    }

    #[test]
    fn referencia_de_conversa_direta_dispensa_remetente() {
        assert!(RefMensagem::nova(contato(), "3EB0AAAA", None, false).is_ok());
    }

    #[test]
    fn referencia_recusa_remetente_com_usuario_vazio() {
        let vazio = Jid::pn("");
        assert_eq!(
            RefMensagem::nova(grupo(), "3EB0AAAA", Some(vazio), false),
            Err(ErroMotor::ReferenciaInvalida("remetente sem usuário"))
        );
    }

    #[test]
    fn referencia_recusa_canal() {
        let canal: Jid = "120363000000000002@newsletter"
            .parse()
            .expect("JID de canal");
        assert_eq!(
            RefMensagem::nova(canal, "3EB0AAAA", None, true),
            Err(ErroMotor::ReferenciaInvalida(
                "canal não usa referência de conversa"
            ))
        );
    }
}
