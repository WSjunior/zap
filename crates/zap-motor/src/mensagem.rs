//! Conversão das mensagens recebidas da whatsapp-rust para o contrato.
//!
//! Vale para os dois caminhos ao vivo (o gancho de durabilidade e o `Event::Messages` sem
//! gancho) e para o conteúdo das mensagens do histórico, que passa pelo mesmo desembrulho.

use std::sync::Arc;

use wacore_binary::{Jid, JidExt};
use waproto::protobuf::MessageField;
use waproto::whatsapp as wa;
use whatsapp_rust::types::events::InboundMessage;
use whatsapp_rust::types::message::{MessageInfo, MessageSource};

use zap_motor_contrato::{InfoMensagem, MensagemRecebida, OrigemMensagem};

/// Os embrulhos `FutureProofMessage` que o desembrulho tira depois do `deviceSentMessage`, na
/// ordem em que são tirados.
///
/// O `editedMessage`, último da ordem, fica fora da lista: é o único que deixa marca
/// ([`Desembrulhada::editada`]).
const EMBRULHOS: [Embrulho; 11] = [
    |m| &m.bot_invoke_message,
    |m| &m.ephemeral_message,
    |m| &m.view_once_message,
    |m| &m.view_once_message_v2,
    |m| &m.view_once_message_v2_extension,
    |m| &m.spoiler_message,
    |m| &m.bot_forwarded_message,
    |m| &m.group_mentioned_message,
    |m| &m.audio_sticker_message,
    |m| &m.lottie_sticker_message,
    |m| &m.document_with_caption_message,
];

/// Acesso a um campo de embrulho da mensagem.
type Embrulho = fn(&wa::Message) -> &MessageField<wa::message::FutureProofMessage>;

/// O conteúdo tirado dos embrulhos por [`desembrulhar`].
pub(crate) struct Desembrulhada {
    /// O conteúdo.
    pub(crate) mensagem: Arc<wa::Message>,
    /// O conteúdo veio de dentro de um `editedMessage`.
    pub(crate) editada: bool,
}

/// Converte uma mensagem decifrada da whatsapp-rust na [`MensagemRecebida`] do contrato, com o
/// conteúdo desembrulhado por [`desembrulhar`].
pub(crate) fn converter_mensagem(entrada: &InboundMessage) -> MensagemRecebida {
    let Desembrulhada { mensagem, editada } = desembrulhar(&entrada.message);
    let mut info = converter_info(&entrada.info);
    info.editada = editada;
    MensagemRecebida {
        mensagem,
        info,
        expiracao_efemera: entrada.ephemeral_expiration,
    }
}

/// Converte a origem de uma mensagem, recibo ou presença (`MessageSource`), com o remetente e os
/// endereços alternativos sem aparelho.
pub(crate) fn converter_origem(origem: &MessageSource) -> OrigemMensagem {
    OrigemMensagem {
        chat: origem.chat.clone(),
        remetente: origem.sender.to_non_ad(),
        de_mim: origem.is_from_me,
        // A whatsapp-rust não preenche o `is_group` do recibo: o grupo também sai do JID da
        // conversa.
        grupo: origem.is_group || origem.chat.is_group(),
        remetente_alt: origem.sender_alt.as_ref().map(Jid::to_non_ad),
        destinatario_alt: origem.recipient_alt.as_ref().map(Jid::to_non_ad),
    }
}

/// Tira o conteúdo de dentro dos embrulhos: primeiro o `deviceSentMessage`, depois os de
/// `EMBRULHOS`, na ordem da lista, e por fim o `editedMessage`.
///
/// A whatsapp-rust já tira o `deviceSentMessage` no caminho ao vivo (`unwrap_device_sent`,
/// `wacore/src/messages.rs:1301`), mas entrega efêmera, visualização única e os demais embrulhos
/// como vieram. O serviço grava sempre o conteúdo desembrulhado; o histórico também passa por
/// aqui.
///
/// Sem embrulho, devolve o mesmo `Arc`, sem copiar a mensagem. Quando o conteúdo desembrulhado
/// não tem `messageContextInfo` e a mensagem bruta tem, ele vem da bruta.
///
/// Das marcas do desembrulho, só a edição sai, em [`Desembrulhada::editada`]: é a única que o
/// serviço lê. Visualização única, efêmera e as demais se perdem aqui.
pub(crate) fn desembrulhar(bruta: &Arc<wa::Message>) -> Desembrulhada {
    let mut atual: &wa::Message = bruta;
    if let Some(conteudo) = atual
        .device_sent_message
        .as_option()
        .and_then(|enviada| enviada.message.as_option())
    {
        atual = conteudo;
    }
    for embrulho in EMBRULHOS {
        if let Some(conteudo) = embrulho(atual)
            .as_option()
            .and_then(|futuro| futuro.message.as_option())
        {
            atual = conteudo;
        }
    }
    let editada = match atual
        .edited_message
        .as_option()
        .and_then(|futuro| futuro.message.as_option())
    {
        Some(conteudo) => {
            atual = conteudo;
            true
        }
        None => false,
    };
    if std::ptr::eq(atual, &**bruta) {
        return Desembrulhada {
            mensagem: Arc::clone(bruta),
            editada,
        };
    }
    let mut conteudo = atual.clone();
    if !conteudo.message_context_info.is_set() && bruta.message_context_info.is_set() {
        conteudo.message_context_info = bruta.message_context_info.clone();
    }
    Desembrulhada {
        mensagem: Arc::new(conteudo),
        editada,
    }
}

fn converter_info(info: &MessageInfo) -> InfoMensagem {
    InfoMensagem {
        origem: converter_origem(&info.source),
        id: info.id.to_string(),
        push_name: info.push_name.to_string(),
        em: info.timestamp.as_secs(),
        offline: info.is_offline,
        editada: false,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::Arc;

    use wacore_binary::Jid;
    use waproto::whatsapp as wa;
    use whatsapp_rust::types::events::InboundMessage;
    use whatsapp_rust::types::message::{MessageInfo, MessageSource};

    use zap_motor_contrato::{InfoMensagem, MensagemRecebida, OrigemMensagem};

    use super::{converter_mensagem, converter_origem, desembrulhar};

    /// Mensagem de texto simples.
    pub(crate) fn texto(conteudo: &str) -> wa::Message {
        let mut mensagem = wa::Message::default();
        mensagem.conversation = Some(conteudo.to_owned());
        mensagem
    }

    /// Embrulho `FutureProofMessage` com o conteúdo dentro.
    pub(crate) fn embrulho(conteudo: wa::Message) -> wa::message::FutureProofMessage {
        let mut embrulho = wa::message::FutureProofMessage::default();
        embrulho.message = waproto::protobuf::MessageField::some(conteudo);
        embrulho
    }

    /// Mensagem decifrada de um contato numa conversa direta, como a whatsapp-rust entrega.
    pub(crate) fn recebida(id: &str, mensagem: wa::Message) -> InboundMessage {
        let info = MessageInfo {
            source: MessageSource {
                chat: Jid::pn("5511988887777"),
                sender: Jid::pn("5511988887777"),
                sender_alt: Some(Jid::lid("123456789")),
                ..MessageSource::default()
            },
            id: id.into(),
            push_name: "Fulano".into(),
            timestamp: whatsapp_rust::time::Timestamp::from_secs(1_765_000_000)
                .expect("horário de teste no intervalo"),
            ..MessageInfo::default()
        };
        InboundMessage::builder()
            .message(Arc::new(mensagem))
            .info(Arc::new(info))
            .build()
    }

    #[test]
    fn mensagem_sem_embrulho_sai_no_mesmo_arc() {
        let bruta = Arc::new(texto("oi"));

        let resultado = desembrulhar(&bruta);

        assert!(Arc::ptr_eq(&bruta, &resultado.mensagem));
        assert!(!resultado.editada);
    }

    #[test]
    fn efemera_com_visualizacao_unica_vira_o_conteudo() {
        // Conteúdo não vazio: o `PartialEq` do `MessageField` iguala submensagem padrão a
        // ausente (`waproto/src/protobuf/message_field.rs:161-165`).
        let mut foto = wa::message::ImageMessage::default();
        foto.caption = Some("foto".to_owned());
        let mut imagem = wa::Message::default();
        imagem.image_message = waproto::protobuf::MessageField::some(foto);
        let mut visualizacao_unica = wa::Message::default();
        visualizacao_unica.view_once_message_v2 =
            waproto::protobuf::MessageField::some(embrulho(imagem.clone()));
        let mut bruta = wa::Message::default();
        bruta.ephemeral_message =
            waproto::protobuf::MessageField::some(embrulho(visualizacao_unica));

        let resultado = desembrulhar(&Arc::new(bruta));

        assert_eq!(*resultado.mensagem, imagem);
        assert!(!resultado.editada);
    }

    #[test]
    fn enviada_de_outro_aparelho_vira_o_conteudo() {
        let mut enviada = wa::message::DeviceSentMessage::default();
        enviada.destination_jid = Some("5511988887777@s.whatsapp.net".to_owned());
        enviada.message = waproto::protobuf::MessageField::some(texto("de outro aparelho"));
        let mut bruta = wa::Message::default();
        bruta.device_sent_message = waproto::protobuf::MessageField::some(enviada);

        let resultado = desembrulhar(&Arc::new(bruta));

        assert_eq!(*resultado.mensagem, texto("de outro aparelho"));
    }

    #[test]
    fn contexto_da_mensagem_bruta_passa_para_o_conteudo_sem_contexto() {
        let mut contexto = wa::MessageContextInfo::default();
        contexto.message_secret = Some(vec![7; 32]);
        let mut bruta = wa::Message::default();
        bruta.message_context_info = waproto::protobuf::MessageField::some(contexto.clone());
        bruta.document_with_caption_message =
            waproto::protobuf::MessageField::some(embrulho(texto("legenda")));

        let resultado = desembrulhar(&Arc::new(bruta));

        let mut esperado = texto("legenda");
        esperado.message_context_info = waproto::protobuf::MessageField::some(contexto);
        assert_eq!(*resultado.mensagem, esperado);
    }

    #[test]
    fn mensagem_recebida_leva_origem_id_nome_e_horario() {
        let mut entrada = recebida("3EB0AAA", texto("oi"));
        entrada.ephemeral_expiration = Some(86_400);

        let convertida = converter_mensagem(&entrada);

        assert_eq!(
            convertida,
            MensagemRecebida {
                mensagem: Arc::new(texto("oi")),
                info: InfoMensagem {
                    origem: OrigemMensagem {
                        chat: Jid::pn("5511988887777"),
                        remetente: Jid::pn("5511988887777"),
                        de_mim: false,
                        grupo: false,
                        remetente_alt: Some(Jid::lid("123456789")),
                        destinatario_alt: None,
                    },
                    id: "3EB0AAA".to_owned(),
                    push_name: "Fulano".to_owned(),
                    em: 1_765_000_000,
                    offline: false,
                    editada: false,
                },
                expiracao_efemera: Some(86_400),
            }
        );
    }

    #[test]
    fn edicao_ao_vivo_vira_o_conteudo_novo_com_a_marca_de_editada() {
        let mut bruta = wa::Message::default();
        bruta.edited_message = waproto::protobuf::MessageField::some(embrulho(texto("corrigido")));

        let convertida = converter_mensagem(&recebida("3EB0CCC", bruta));

        assert_eq!(*convertida.mensagem, texto("corrigido"));
        assert!(convertida.info.editada);
    }

    #[test]
    fn remetente_e_enderecos_alternativos_chegam_sem_aparelho() {
        let origem = MessageSource {
            chat: "5511988887777@s.whatsapp.net"
                .parse()
                .expect("JID de teste"),
            sender: "5511988887777:5@s.whatsapp.net"
                .parse()
                .expect("JID de teste"),
            sender_alt: Some("123456789:5@lid".parse().expect("JID de teste")),
            recipient_alt: Some("987654321:7@lid".parse().expect("JID de teste")),
            is_from_me: true,
            ..MessageSource::default()
        };

        assert_eq!(
            converter_origem(&origem),
            OrigemMensagem {
                chat: "5511988887777@s.whatsapp.net"
                    .parse()
                    .expect("JID de teste"),
                remetente: "5511988887777@s.whatsapp.net"
                    .parse()
                    .expect("JID de teste"),
                de_mim: true,
                grupo: false,
                remetente_alt: Some("123456789@lid".parse().expect("JID de teste")),
                destinatario_alt: Some("987654321@lid".parse().expect("JID de teste")),
            }
        );
    }
}
