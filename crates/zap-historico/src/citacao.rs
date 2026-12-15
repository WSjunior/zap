//! Citação de reserva tirada do próprio evento, quando a mensagem citada não está no histórico.
//!
//! Lê só o conteúdo da mensagem atual: não consulta histórico, conta nem rede.

use waproto::protobuf::Message as _;
use waproto::whatsapp as wa;

use zap_api::Citacao;
use zap_regras::midia;

/// Maior citação, em caracteres.
const LIMITE_CITACAO: usize = 5000;

/// Maior bruto lido para a citação (2 MiB).
const LIMITE_BRUTO: usize = 2 << 20;

/// Embrulhos desfeitos no máximo, contra mensagem aninhada sem fim.
const PROFUNDIDADE_MAXIMA: usize = 8;

/// Corta a citação em [`LIMITE_CITACAO`] caracteres, com reticências no fim.
pub(crate) fn limitar_citacao(texto: &str) -> String {
    if texto.chars().count() > LIMITE_CITACAO {
        let mut cortado: String = texto.chars().take(LIMITE_CITACAO - 1).collect();
        cortado.push('…');
        cortado
    } else {
        texto.to_owned()
    }
}

/// Resumo da mensagem citada `id` que vem dentro do bruto da mensagem que a cita, marcado como
/// não verificado. `None` quando o bruto não decodifica, não cita esse ID ou a citação não tem
/// texto nem mídia. Menus e respostas de menu viram "[Aprovação]", sem expor IDs nem
/// o corpo.
pub(crate) fn citacao_do_payload(bruto: &[u8], id: &str) -> Option<Citacao> {
    if bruto.is_empty() || bruto.len() > LIMITE_BRUTO {
        return None;
    }
    let bruta = wa::Message::decode_from_slice(bruto).ok()?;
    let m = conteudo(&bruta, 0)?;
    let contextos = [
        m.extended_text_message
            .as_option()
            .and_then(|x| x.context_info.as_option()),
        m.image_message
            .as_option()
            .and_then(|x| x.context_info.as_option()),
        m.video_message
            .as_option()
            .and_then(|x| x.context_info.as_option()),
        m.audio_message
            .as_option()
            .and_then(|x| x.context_info.as_option()),
        m.document_message
            .as_option()
            .and_then(|x| x.context_info.as_option()),
        m.sticker_message
            .as_option()
            .and_then(|x| x.context_info.as_option()),
        m.ptv_message
            .as_option()
            .and_then(|x| x.context_info.as_option()),
    ];
    let contexto = contextos
        .into_iter()
        .flatten()
        .find(|ci| ci.stanza_id.as_deref().unwrap_or_default() == id)?;
    let citada = conteudo(contexto.quoted_message.as_option()?, 0)?;
    resumo(citada, id)
}

/// Desfaz os embrulhos (enviada por outro aparelho, efêmera, visualização única, documento com
/// legenda) até o conteúdo.
fn conteudo(m: &wa::Message, profundidade: usize) -> Option<&wa::Message> {
    if profundidade > PROFUNDIDADE_MAXIMA {
        return None;
    }
    let embrulhada = [
        m.device_sent_message
            .as_option()
            .map(|x| x.message.as_option()),
        m.ephemeral_message
            .as_option()
            .map(|x| x.message.as_option()),
        m.view_once_message
            .as_option()
            .map(|x| x.message.as_option()),
        m.view_once_message_v2
            .as_option()
            .map(|x| x.message.as_option()),
        m.document_with_caption_message
            .as_option()
            .map(|x| x.message.as_option()),
    ]
    .into_iter()
    .flatten()
    .next();
    match embrulhada {
        Some(interna) => conteudo(interna?, profundidade + 1),
        None => Some(m),
    }
}

fn resumo(q: &wa::Message, id: &str) -> Option<Citacao> {
    let mut citacao = Citacao {
        id: id.to_owned(),
        tipo: "texto".to_owned(),
        ..Citacao::default()
    };
    let menu = q.list_message.as_option().is_some()
        || q.list_response_message.as_option().is_some()
        || q.buttons_message.as_option().is_some()
        || q.buttons_response_message.as_option().is_some()
        || q.interactive_message.as_option().is_some()
        || q.interactive_response_message.as_option().is_some();
    if menu {
        citacao.texto = "[Aprovação]".to_owned();
        return Some(citacao);
    }
    if q.protocol_message.as_option().is_some() {
        return None;
    }
    let mut texto = match q.extended_text_message.as_option() {
        Some(x) => x.text.clone().unwrap_or_default(),
        None => q.conversation.clone().unwrap_or_default(),
    };
    if let Some(info) = midia::descrever_mensagem(q).filter(|i| !i.tipo.is_empty()) {
        let legenda = match info.tipo.as_str() {
            "imagem" => q.image_message.as_option().and_then(|x| x.caption.clone()),
            "video" => q.video_message.as_option().and_then(|x| x.caption.clone()),
            "documento" => q
                .document_message
                .as_option()
                .and_then(|x| x.caption.clone()),
            _ => None,
        };
        texto = format!("[{}] {}", info.tipo, legenda.unwrap_or_default());
        citacao.tipo = info.tipo;
    }
    if texto.is_empty() {
        return None;
    }
    citacao.texto = limitar_citacao(&format!(
        "[Resumo citado não verificado; original ausente do histórico] {texto}"
    ));
    Some(citacao)
}

#[cfg(test)]
mod tests {
    use waproto::protobuf::{Message as _, MessageField};
    use waproto::whatsapp as wa;

    use super::{citacao_do_payload, limitar_citacao};

    #[test]
    fn citacao_limite() {
        assert!(
            limitar_citacao(&"á".repeat(6000)).chars().count() <= 5000,
            "citação ultrapassa 5k"
        );
    }

    #[test]
    fn citacao_payload_midia_e_menu() {
        let mut imagem = wa::Message::default();
        imagem.image_message.get_or_insert_default().caption = Some("legenda".to_owned());
        let mut audio = wa::Message::default();
        audio.audio_message.get_or_insert_default().ptt = Some(true);
        let mut menu = wa::Message::default();
        menu.list_message.get_or_insert_default().description = Some("SEGREDO nonce".to_owned());
        let mut callback = wa::Message::default();
        callback.list_response_message.get_or_insert_default().title =
            Some("SEGREDO nonce".to_owned());
        let casos = [
            ("imagem", imagem, "[imagem] legenda"),
            ("audio", audio, "[audio]"),
            ("menu", menu, "[Aprovação]"),
            ("callback", callback, "[Aprovação]"),
        ];
        for (nome, citada, quer) in casos {
            let mut contexto = wa::ContextInfo::default();
            contexto.stanza_id = Some("Q".to_owned());
            contexto.quoted_message = MessageField::some(citada);
            let mut interna = wa::Message::default();
            interna.audio_message.get_or_insert_default().context_info =
                MessageField::some(contexto);
            let mut bruta = wa::Message::default();
            bruta.device_sent_message.get_or_insert_default().message = MessageField::some(interna);
            let bruto = bruta.encode_to_vec();
            let veio =
                citacao_do_payload(&bruto, "Q").unwrap_or_else(|| panic!("{nome}: sem citação"));
            assert!(veio.texto.contains(quer), "{nome}: {veio:?}");
            assert!(!veio.texto.contains("SEGREDO"), "{nome}: {veio:?}");
            assert!(
                citacao_do_payload(&bruto, "OUTRO").is_none(),
                "{nome}: ID diferente aceito"
            );
        }
        assert!(
            citacao_do_payload(b"invalid", "Q").is_none(),
            "protobuf inválido aceito"
        );
    }
}
