//! Classificação do conteúdo de uma mensagem para o histórico.

use waproto::protobuf::{Message as _, MessageField};
use waproto::whatsapp as wa;
use waproto::whatsapp::message::interactive_message::InteractiveMessage as TipoInterativo;

/// Tipo, texto e citação de uma mensagem gravável.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Conteudo {
    pub(super) tipo: &'static str,
    pub(super) texto: String,
    pub(super) cita: String,
}

/// Limite do JSON dos botões nativos que é lido: o resto é ignorado.
const LIMITE_JSON_BOTAO: usize = 65_536;

/// Classifica a mensagem para o histórico. `None` é "não gravar": reações, protocolo, votos e
/// mensagens só de controle (distribuição de chave, fixar, contexto).
pub(super) fn extrair_conteudo(mensagem: &wa::Message) -> Option<Conteudo> {
    if mensagem.protocol_message.is_set() || mensagem.reaction_message.is_set() {
        return None;
    }
    if let Some((texto, cita)) = conteudo_interativo(mensagem) {
        return Some(Conteudo {
            tipo: "interativo",
            texto,
            cita,
        });
    }
    let conteudo = |tipo, texto: &Option<String>, contexto: &MessageField<wa::ContextInfo>| {
        Some(Conteudo {
            tipo,
            texto: texto.clone().unwrap_or_default(),
            cita: cita_de(contexto),
        })
    };
    if let Some(texto) = mensagem.conversation.as_ref().filter(|t| !t.is_empty()) {
        return Some(Conteudo {
            tipo: "texto",
            texto: texto.clone(),
            cita: String::new(),
        });
    }
    if let Some(m) = mensagem.extended_text_message.as_option() {
        return conteudo("texto", &m.text, &m.context_info);
    }
    if let Some(m) = mensagem.image_message.as_option() {
        return conteudo("imagem", &m.caption, &m.context_info);
    }
    if let Some(m) = mensagem.video_message.as_option() {
        return conteudo("video", &m.caption, &m.context_info);
    }
    if let Some(m) = mensagem.ptv_message.as_option() {
        return conteudo("video", &m.caption, &m.context_info);
    }
    if let Some(m) = mensagem.audio_message.as_option() {
        return conteudo("audio", &None, &m.context_info);
    }
    if let Some(m) = mensagem.document_message.as_option() {
        let texto = m
            .caption
            .clone()
            .filter(|t| !t.is_empty())
            .or_else(|| m.file_name.clone());
        return conteudo("documento", &texto, &m.context_info);
    }
    if let Some(m) = mensagem.sticker_message.as_option() {
        return conteudo("figurinha", &None, &m.context_info);
    }
    // "outro" só para conteúdo que alguém de fato mandou; mensagens de controle (votos, fixar,
    // chaves, contexto) não entram no histórico.
    if let Some(m) = mensagem.contact_message.as_option() {
        return conteudo("contato", &m.display_name, &m.context_info);
    }
    if let Some(m) = mensagem.contacts_array_message.as_option() {
        return conteudo("contato", &m.display_name, &m.context_info);
    }
    if let Some(m) = mensagem.location_message.as_option() {
        return conteudo("outro", &m.name, &m.context_info);
    }
    if let Some(m) = mensagem.live_location_message.as_option() {
        return conteudo("outro", &m.caption, &m.context_info);
    }
    let enquetes = [
        &mensagem.poll_creation_message,
        &mensagem.poll_creation_message_v2,
        &mensagem.poll_creation_message_v3,
        &mensagem.poll_creation_message_v5,
        &mensagem.poll_creation_message_v6,
    ];
    if let Some(m) = enquetes.into_iter().find_map(MessageField::as_option) {
        return conteudo("enquete", &m.name, &m.context_info);
    }
    if let Some(m) = mensagem.event_message.as_option() {
        return conteudo("outro", &m.name, &m.context_info);
    }
    None
}

/// Se vale guardar a mensagem serializada: tudo que não é texto simples (mídia, prévia de link,
/// citação, figurinha) precisa dela para as próximas etapas.
pub(crate) fn precisa_bruto(mensagem: &wa::Message) -> bool {
    mensagem
        .conversation
        .as_deref()
        .unwrap_or_default()
        .is_empty()
}

/// A mensagem serializada em protobuf.
pub(crate) fn serializar(mensagem: &wa::Message) -> Vec<u8> {
    mensagem.encode_to_vec()
}

/// O texto exibível de uma lista, de botões ou de uma mensagem interativa, com a citação.
///
/// Interativos recebidos são conteúdo, não consentimento: só os rótulos públicos vão para a
/// interface, nunca ID, nonce, JSON arbitrário ou ação executável.
fn conteudo_interativo(mensagem: &wa::Message) -> Option<(String, String)> {
    let mut partes = Vec::new();
    if let Some(m) = mensagem.list_message.as_option() {
        acrescentar(&mut partes, m.title.as_deref());
        acrescentar(&mut partes, m.description.as_deref());
        acrescentar(&mut partes, m.footer_text.as_deref());
        for secao in &m.sections {
            acrescentar(&mut partes, secao.title.as_deref());
            for linha in &secao.rows {
                opcao(&mut partes, linha.title.as_deref());
                acrescentar(&mut partes, linha.description.as_deref());
            }
        }
        return Some((partes.join("\n"), cita_de(&m.context_info)));
    }
    if let Some(m) = mensagem.buttons_message.as_option() {
        if let Some(wa::message::buttons_message::Header::Text(texto)) = &m.header {
            acrescentar(&mut partes, Some(texto));
        }
        acrescentar(&mut partes, m.content_text.as_deref());
        acrescentar(&mut partes, m.footer_text.as_deref());
        for botao in &m.buttons {
            let rotulo = botao
                .button_text
                .as_option()
                .and_then(|t| t.display_text.as_deref());
            opcao(&mut partes, rotulo);
        }
        return Some((partes.join("\n"), cita_de(&m.context_info)));
    }
    if let Some(m) = mensagem.interactive_message.as_option() {
        if let Some(cabecalho) = m.header.as_option() {
            acrescentar(&mut partes, cabecalho.title.as_deref());
            acrescentar(&mut partes, cabecalho.subtitle.as_deref());
        }
        acrescentar(
            &mut partes,
            m.body.as_option().and_then(|c| c.text.as_deref()),
        );
        acrescentar(
            &mut partes,
            m.footer.as_option().and_then(|r| r.text.as_deref()),
        );
        if let Some(TipoInterativo::NativeFlowMessage(fluxo)) = &m.interactive_message {
            for botao in &fluxo.buttons {
                botao_nativo(
                    &mut partes,
                    botao.name.as_deref(),
                    botao.button_params_json.as_deref(),
                );
            }
        }
        return Some((partes.join("\n"), cita_de(&m.context_info)));
    }
    None
}

/// Os rótulos de um botão nativo (`quick_reply` e `single_select`), lidos só dos campos de
/// exibição do JSON.
fn botao_nativo(partes: &mut Vec<String>, nome: Option<&str>, json: Option<&str>) {
    let json = json.unwrap_or_default();
    if json.len() > LIMITE_JSON_BOTAO {
        return;
    }
    let Ok(parametros) = serde_json::from_str::<serde_json::Value>(json) else {
        return;
    };
    let texto = |valor: &serde_json::Value, campo: &str| -> Option<String> {
        valor.get(campo)?.as_str().map(str::to_owned)
    };
    match nome {
        Some("quick_reply") => opcao(partes, texto(&parametros, "display_text").as_deref()),
        Some("single_select") => {
            acrescentar(partes, texto(&parametros, "title").as_deref());
            let secoes = parametros
                .get("sections")
                .and_then(serde_json::Value::as_array);
            for secao in secoes.into_iter().flatten() {
                acrescentar(partes, texto(secao, "title").as_deref());
                let linhas = secao.get("rows").and_then(serde_json::Value::as_array);
                for linha in linhas.into_iter().flatten() {
                    opcao(partes, texto(linha, "title").as_deref());
                    acrescentar(partes, texto(linha, "description").as_deref());
                }
            }
        }
        _ => {}
    }
}

fn acrescentar(partes: &mut Vec<String>, texto: Option<&str>) {
    if let Some(texto) = texto.filter(|t| !t.is_empty()) {
        partes.push(texto.to_owned());
    }
}

fn opcao(partes: &mut Vec<String>, texto: Option<&str>) {
    if let Some(texto) = texto.filter(|t| !t.is_empty()) {
        partes.push(format!("• {texto}"));
    }
}

fn cita_de(contexto: &MessageField<wa::ContextInfo>) -> String {
    contexto
        .as_option()
        .and_then(|c| c.stanza_id.clone())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conteudo(tipo: &'static str, texto: &str, cita: &str) -> Option<Conteudo> {
        Some(Conteudo {
            tipo,
            texto: texto.to_owned(),
            cita: cita.to_owned(),
        })
    }

    fn com(montar: impl FnOnce(&mut wa::Message)) -> wa::Message {
        let mut mensagem = wa::Message::default();
        montar(&mut mensagem);
        mensagem
    }

    #[test]
    fn extrair_conteudo_classifica_como_o_go() {
        let mut cita = wa::ContextInfo::default();
        cita.stanza_id = Some("Q1".to_owned());
        let casos: Vec<(&str, wa::Message, Option<Conteudo>)> = vec![
            ("vazia", wa::Message::default(), None),
            (
                "texto simples",
                com(|m| m.conversation = Some("oi".to_owned())),
                conteudo("texto", "oi", ""),
            ),
            (
                "texto estendido com citação",
                com(|m| {
                    let mut t = wa::message::ExtendedTextMessage::default();
                    t.text = Some("resposta".to_owned());
                    t.context_info = MessageField::some(cita.clone());
                    m.extended_text_message = MessageField::some(t);
                }),
                conteudo("texto", "resposta", "Q1"),
            ),
            (
                "imagem com legenda",
                com(|m| {
                    let mut i = wa::message::ImageMessage::default();
                    i.caption = Some("foto".to_owned());
                    m.image_message = MessageField::some(i);
                }),
                conteudo("imagem", "foto", ""),
            ),
            (
                "vídeo",
                com(|m| m.video_message = MessageField::some(Default::default())),
                conteudo("video", "", ""),
            ),
            (
                "áudio",
                com(|m| m.audio_message = MessageField::some(Default::default())),
                conteudo("audio", "", ""),
            ),
            (
                "documento sem legenda usa nome do arquivo",
                com(|m| {
                    let mut d = wa::message::DocumentMessage::default();
                    d.file_name = Some("nota.pdf".to_owned());
                    m.document_message = MessageField::some(d);
                }),
                conteudo("documento", "nota.pdf", ""),
            ),
            (
                "figurinha",
                com(|m| m.sticker_message = MessageField::some(Default::default())),
                conteudo("figurinha", "", ""),
            ),
            (
                "reação é ignorada",
                com(|m| {
                    let mut r = wa::message::ReactionMessage::default();
                    r.text = Some("x".to_owned());
                    m.reaction_message = MessageField::some(r);
                }),
                None,
            ),
            (
                "protocolo (apagar) é ignorado",
                com(|m| m.protocol_message = MessageField::some(Default::default())),
                None,
            ),
            (
                "só distribuição de chave é ignorada",
                com(|m| {
                    m.sender_key_distribution_message = MessageField::some(Default::default());
                }),
                None,
            ),
            (
                "texto com distribuição de chave é texto",
                com(|m| {
                    m.conversation = Some("oi".to_owned());
                    m.sender_key_distribution_message = MessageField::some(Default::default());
                }),
                conteudo("texto", "oi", ""),
            ),
            (
                "localização vira outro",
                com(|m| m.location_message = MessageField::some(Default::default())),
                conteudo("outro", "", ""),
            ),
            (
                "contato com o nome",
                com(|m| {
                    let mut c = wa::message::ContactMessage::default();
                    c.display_name = Some("Ana".to_owned());
                    m.contact_message = MessageField::some(c);
                }),
                conteudo("contato", "Ana", ""),
            ),
            (
                "enquete criada vira enquete com a pergunta",
                com(|m| {
                    let mut e = wa::message::PollCreationMessage::default();
                    e.name = Some("Pizza sexta?".to_owned());
                    m.poll_creation_message_v3 = MessageField::some(e);
                }),
                conteudo("enquete", "Pizza sexta?", ""),
            ),
            (
                "vídeo redondo (ptv) é vídeo",
                com(|m| m.ptv_message = MessageField::some(Default::default())),
                conteudo("video", "", ""),
            ),
            (
                "voto em enquete é ignorado",
                com(|m| m.poll_update_message = MessageField::some(Default::default())),
                None,
            ),
            (
                "fixar mensagem é ignorado",
                com(|m| m.pin_in_chat_message = MessageField::some(Default::default())),
                None,
            ),
            (
                "só contexto de mensagem é ignorado",
                com(|m| m.message_context_info = MessageField::some(Default::default())),
                None,
            ),
        ];
        for (nome, mensagem, esperado) in casos {
            assert_eq!(extrair_conteudo(&mensagem), esperado, "{nome}");
        }
    }
}
