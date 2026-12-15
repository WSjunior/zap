//! Envio de texto com citação, menções e expiração.

use std::collections::HashSet;

use wacore_binary::jid::JidExt as _;
use waproto::protobuf::MessageField;
use waproto::whatsapp as wa;

use zap_api::MensagemUI;
use zap_historico::{Mensagem, TIPO_CHAMADA};

use super::conversa::SO_NESTE_APARELHO;
use super::erro::invalido;
use super::{Acoes, ErroAcao, parse_jid};

/// Na lista de menções, o `@todos` do WhatsApp (notifica todos os membros).
pub const MENCAO_TODOS: &str = "todos";

impl Acoes {
    /// Envia texto, citando `cita_id` quando informado e mencionando `mencoes` (JIDs de pessoas
    /// ou [`MENCAO_TODOS`]), grava como "enviada" e publica. A gravação termina mesmo que quem
    /// pediu desista depois de a mensagem sair.
    ///
    /// # Errors
    ///
    /// [`ErroAcao::Invalido`] com texto vazio, JID inválido, menção inválida ou `@todos` fora de
    /// grupo; [`ErroAcao::NaoEncontrado`] sem a mensagem citada; [`ErroAcao::SemConexao`];
    /// [`ErroAcao::Prazo`] e [`ErroAcao::Motor`] quando o envio pode ter saído.
    pub async fn enviar_texto(
        &self,
        conversa: &str,
        texto: &str,
        cita_id: &str,
        mencoes: &[String],
    ) -> Result<MensagemUI, ErroAcao> {
        if texto.trim().is_empty() {
            return Err(invalido("texto vazio"));
        }
        let jid = parse_jid(conversa)?;
        let (mencionados, todos) = validar_mencoes(mencoes)?;
        if todos && !jid.is_group() {
            return Err(invalido("@todos só vale em grupo"));
        }
        self.garantir_conexao().await?;
        let conversa = jid.to_non_ad().to_string();
        let mut mensagem = if cita_id.is_empty() {
            texto_simples(texto)
        } else {
            texto_estendido(texto, self.contexto_citacao(&conversa, cita_id).await?)
        };
        if !mencionados.is_empty() || todos {
            // Menção precisa do texto estendido; o @usuário do texto casa com o `mentioned_jid`.
            if !mensagem.extended_text_message.is_set() {
                mensagem = texto_estendido(texto, wa::ContextInfo::default());
            }
            let estendido = mensagem.extended_text_message.get_or_insert_default();
            let contexto = estendido.context_info.get_or_insert_default();
            contexto.mentioned_jid = mencionados;
            if todos {
                contexto.non_jid_mentions = Some(1);
            }
        }
        let resultado = self.enviar_nova(jid, mensagem, super::PRAZO_ENVIO).await?;
        let gravar = Mensagem {
            conversa,
            id: resultado.id.clone(),
            remetente: self.eu(),
            de_mim: true,
            em: self.agora(),
            tipo: "texto".to_owned(),
            texto: texto.to_owned(),
            cita_id: cita_id.to_owned(),
            estado: "enviada".to_owned(),
            bruto: Vec::new(),
        };
        Ok(self.registrar_enviada(gravar, &resultado.mensagem).await)
    }

    /// O contexto que o WhatsApp usa para mostrar a citação.
    pub(super) async fn contexto_citacao(
        &self,
        conversa: &str,
        cita_id: &str,
    ) -> Result<wa::ContextInfo, ErroAcao> {
        let (c, i) = (conversa.to_owned(), cita_id.to_owned());
        let lida = self
            .servico
            .banco()
            .ler(move |h| Ok((h.mensagem_por_id(&c, &i), h.bruto_de(&c, &i))))
            .await?;
        let original = match lida.0 {
            Ok(original) => original,
            Err(_) => {
                return Err(ErroAcao::NaoEncontrado(format!(
                    "mensagem citada {cita_id} não encontrada"
                )));
            }
        };
        if original.tipo == TIPO_CHAMADA {
            return Err(invalido(SO_NESTE_APARELHO));
        }
        let citada = lida
            .1
            .ok()
            .flatten()
            .and_then(|b| decodificar(&b))
            .unwrap_or_else(|| texto_simples(&original.texto));
        let participante = if original.de_mim {
            self.eu()
        } else {
            original.remetente
        };
        let mut contexto = wa::ContextInfo::default();
        contexto.stanza_id = Some(cita_id.to_owned());
        contexto.participant = Some(participante);
        contexto.quoted_message = MessageField::some(citada);
        Ok(contexto)
    }
}

/// Confere os JIDs mencionados (pessoas, sem repetição, na ordem) e o `@todos`.
pub(crate) fn validar_mencoes(mencoes: &[String]) -> Result<(Vec<String>, bool), ErroAcao> {
    let mut saida = Vec::new();
    let mut todos = false;
    let mut vistos = HashSet::new();
    for mencao in mencoes {
        if mencao == MENCAO_TODOS {
            todos = true;
            continue;
        }
        let jid = parse_jid(mencao)
            .ok()
            .filter(|j| j.is_pn() || j.is_lid())
            .ok_or_else(|| invalido(format!("menção inválida: {mencao}")))?;
        let chave = jid.to_non_ad().to_string();
        if vistos.insert(chave.clone()) {
            saida.push(chave);
        }
    }
    Ok((saida, todos))
}

/// Texto simples (`conversation`).
pub(crate) fn texto_simples(texto: &str) -> wa::Message {
    let mut mensagem = wa::Message::default();
    mensagem.conversation = Some(texto.to_owned());
    mensagem
}

/// Texto estendido com o contexto.
pub(crate) fn texto_estendido(texto: &str, contexto: wa::ContextInfo) -> wa::Message {
    let mut estendido = wa::message::ExtendedTextMessage::default();
    estendido.text = Some(texto.to_owned());
    estendido.context_info = MessageField::some(contexto);
    let mut mensagem = wa::Message::default();
    mensagem.extended_text_message = MessageField::some(estendido);
    mensagem
}

/// A mensagem serializada no histórico, quando decodifica.
pub(crate) fn decodificar(bruto: &[u8]) -> Option<wa::Message> {
    use waproto::protobuf::Message as _;
    wa::Message::decode_from_slice(bruto).ok()
}
