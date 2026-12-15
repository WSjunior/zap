//! Montagem do que o motor manda: opções de envio, resultado, enquete, referência de mensagem e o
//! valor da lista de favoritas.
//!
//! O conteúdo das mensagens (texto, menções, citação, mídia, cartão de contato, lista de
//! aprovação) chega pronto do serviço; aqui ficam só as partes que o `zap-motor` monta ou traduz.

use std::collections::HashSet;
use std::sync::Arc;

use wacore_binary::builder::NodeBuilder;
use wacore_binary::{Jid, JidExt, Node};
use waproto::protobuf::{Enumeration, MessageField};
use waproto::whatsapp as wa;
use whatsapp_rust::proto_helpers::MessageExt;
use whatsapp_rust::{
    ClearChatOptions, MediaDeletion, MessageId, MessageRef, MessageSecret, PollVoteCiphertext,
    ReceiptVisibility, SendOptions, SendResult, StarredMessages,
};

use zap_motor_contrato::{
    ErroMotor, PedidoEnvio, RefEnquete, RefMensagem, ResultadoEnvio, TipoLeitura,
};

use crate::traducao::erro_referencia;

/// Menor número de opções de uma enquete, como o WhatsApp exige.
const MINIMO_OPCOES: usize = 2;

/// Maior número de opções de uma enquete.
const MAXIMO_OPCOES: usize = 12;

/// O recibo a mandar e a quem ele aparece.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Recibo {
    /// `read` ou `read-self`.
    Leitura(ReceiptVisibility),
    /// `played` ou `played-self`.
    Reproducao(ReceiptVisibility),
}

/// Destino que não é criação de ponta a ponta: canal, lista de transmissão e status. A
/// whatsapp-rust só devolve a identidade que assinou nas criações E2E
/// (`send_creation_message_with_options`, que recusa os três).
pub(crate) fn sem_cifra_de_conversa(para: &Jid) -> bool {
    para.is_newsletter() || para.is_broadcast_list() || para.is_status_broadcast()
}

/// As opções de envio do pedido: o ID escolhido pelo serviço, o temporizador da conversa e o nó
/// `<biz>` de uma lista.
///
/// O temporizador vai em `ephemeral_expiration`, que a whatsapp-rust põe no `contextInfo` do
/// conteúdo e, num texto simples, troca o `conversation` por `extendedTextMessage`.
///
/// A whatsapp-rust só deriva o `<biz>` de `interactive_message`
/// (`vendor/whatsapp-rust/src/send/mod.rs:1585-1592`); toda ListMessage leva o dela pelos nós
/// extras (ver [`no_biz_da_lista`]).
///
/// # Errors
///
/// [`ErroMotor::ReferenciaInvalida`] quando o ID pedido é vazio.
pub(crate) fn opcoes_envio(pedido: &PedidoEnvio) -> Result<SendOptions, ErroMotor> {
    let mut opcoes = SendOptions::default();
    if let Some(id) = &pedido.id {
        opcoes = opcoes.with_message_id(MessageId::new(id).map_err(erro_referencia)?);
    }
    if let Some(segundos) = pedido.expiracao_efemera {
        opcoes = opcoes.with_ephemeral_expiration(segundos);
    }
    if let Some(biz) = no_biz_da_lista(&pedido.mensagem) {
        opcoes = opcoes.with_extra_stanza_nodes(vec![biz]);
    }
    Ok(opcoes)
}

/// O `<biz><list v="2" type="..."/></biz>` de uma ListMessage, já desembrulhada (efêmera,
/// visualização única, documento com legenda), com o tipo da lista em minúsculas. Sem tipo, sai
/// `unknown`.
fn no_biz_da_lista(mensagem: &wa::Message) -> Option<Node> {
    let lista = mensagem.get_base_message().list_message.as_option()?;
    let tipo = lista
        .list_type
        .unwrap_or_default()
        .proto_name()
        .to_lowercase();
    Some(
        NodeBuilder::new("biz")
            .children([NodeBuilder::new("list")
                .attr("v", "2")
                .attr("type", tipo)
                .build()])
            .build(),
    )
}

/// O resultado do envio no formato do contrato, com a identidade que assinou.
pub(crate) fn resultado_envio(resultado: SendResult, remetente: Jid) -> ResultadoEnvio {
    ResultadoEnvio {
        id: resultado.message_id.as_str().to_owned(),
        para: resultado.to,
        remetente: remetente.to_non_ad(),
        mensagem: Arc::clone(&resultado.message),
    }
}

/// A referência da whatsapp-rust para uma mensagem do contrato.
///
/// # Errors
///
/// [`ErroMotor::ReferenciaInvalida`] quando a biblioteca recusa a referência (as mesmas regras
/// que [`RefMensagem::nova`] já confere).
pub(crate) fn referencia(alvo: &RefMensagem) -> Result<MessageRef<'_>, ErroMotor> {
    let id = MessageId::new(alvo.id()).map_err(erro_referencia)?;
    MessageRef::new(alvo.chat(), id, alvo.remetente(), alvo.de_mim()).map_err(erro_referencia)
}

/// Monta a criação de enquete: `pollCreationMessage` com a pergunta, as opções e o número de
/// escolhas (0 = quantas quiser), e o segredo de 32 bytes em `messageContextInfo.messageSecret`.
///
/// # Errors
///
/// [`ErroMotor::PedidoInvalido`] com menos de 2 ou mais de 12 opções, opção repetida (as duas
/// teriam o mesmo hash, e os votos ficariam iguais) ou mais escolhas que opções.
pub(crate) fn montar_enquete(
    pergunta: &str,
    opcoes: &[String],
    escolhas: u32,
    segredo: [u8; 32],
) -> Result<wa::Message, ErroMotor> {
    validar_enquete(opcoes, escolhas)?;
    let mut enquete = wa::message::PollCreationMessage::default();
    enquete.name = Some(pergunta.to_owned());
    enquete.options = opcoes
        .iter()
        .map(|nome| {
            let mut opcao = wa::message::poll_creation_message::Option::default();
            opcao.option_name = Some(nome.clone());
            opcao
        })
        .collect();
    enquete.selectable_options_count = Some(escolhas);
    let mut contexto = wa::MessageContextInfo::default();
    contexto.message_secret = Some(segredo.to_vec());
    let mut mensagem = wa::Message::default();
    mensagem.poll_creation_message = MessageField::some(enquete);
    mensagem.message_context_info = MessageField::some(contexto);
    Ok(mensagem)
}

/// O valor da mutação de favoritas com a lista inteira e o horário da mutação.
pub(crate) fn valor_favoritas(conversas: &[Jid], agora_ms: i64) -> wa::SyncActionValue {
    let mut acao = wa::sync_action_value::FavoritesAction::default();
    acao.favorites = conversas
        .iter()
        .map(|conversa| {
            let mut favorita = wa::sync_action_value::favorites_action::Favorite::default();
            favorita.id = Some(conversa.to_string());
            favorita
        })
        .collect();
    let mut valor = wa::SyncActionValue::default();
    valor.favorites_action = MessageField::some(acao);
    valor.timestamp = Some(agora_ms);
    valor
}

/// O segredo de 32 bytes da criação da enquete.
///
/// # Errors
///
/// [`ErroMotor::PedidoInvalido`] quando o segredo gravado não tem o tamanho certo.
pub(crate) fn segredo_da_enquete(enquete: &RefEnquete) -> Result<MessageSecret, ErroMotor> {
    MessageSecret::try_from(enquete.segredo.as_slice())
        .map_err(|erro| ErroMotor::PedidoInvalido(format!("segredo da enquete: {erro}")))
}

/// O voto cifrado de uma atualização de enquete.
///
/// # Errors
///
/// [`ErroMotor::PedidoInvalido`] quando a atualização não traz o voto cifrado e o IV.
pub(crate) fn voto_cifrado(
    voto: &wa::message::PollUpdateMessage,
) -> Result<PollVoteCiphertext<'_>, ErroMotor> {
    let cifrado = voto.vote.as_option();
    match (
        cifrado.and_then(|valor| valor.enc_payload.as_deref()),
        cifrado.and_then(|valor| valor.enc_iv.as_deref()),
    ) {
        (Some(enc_payload), Some(enc_iv)) => Ok(PollVoteCiphertext {
            enc_payload,
            enc_iv,
        }),
        _ => Err(ErroMotor::PedidoInvalido(
            "voto de enquete sem o conteúdo cifrado".to_owned(),
        )),
    }
}

/// O recibo de leitura: `read` segue a privacidade da conta (vira `read-self` com a confirmação
/// de leitura desligada), `played` sai sempre visível, e as variantes "só para mim" vão só aos
/// outros aparelhos da conta.
pub(crate) fn recibo(tipo: TipoLeitura) -> Recibo {
    match tipo {
        TipoLeitura::Lida => Recibo::Leitura(ReceiptVisibility::AccountPrivacy),
        TipoLeitura::LidaSoParaMim => Recibo::Leitura(ReceiptVisibility::SelfOnly),
        TipoLeitura::Tocada => Recibo::Reproducao(ReceiptVisibility::Visible),
        TipoLeitura::TocadaSoParaMim => Recibo::Reproducao(ReceiptVisibility::SelfOnly),
    }
}

/// O que a limpeza da conversa apaga além das mensagens comuns.
pub(crate) fn opcoes_limpeza(apagar_estreladas: bool, apagar_midia: bool) -> ClearChatOptions {
    let estreladas = if apagar_estreladas {
        StarredMessages::Delete
    } else {
        StarredMessages::Keep
    };
    let midia = if apagar_midia {
        MediaDeletion::Delete
    } else {
        MediaDeletion::Keep
    };
    ClearChatOptions::default()
        .with_starred_messages(estreladas)
        .with_media(midia)
}

fn validar_enquete(opcoes: &[String], escolhas: u32) -> Result<(), ErroMotor> {
    if !(MINIMO_OPCOES..=MAXIMO_OPCOES).contains(&opcoes.len()) {
        return Err(ErroMotor::PedidoInvalido(format!(
            "a enquete precisa de {MINIMO_OPCOES} a {MAXIMO_OPCOES} opções (veio {})",
            opcoes.len()
        )));
    }
    let mut vistas = HashSet::new();
    if let Some(repetida) = opcoes.iter().find(|opcao| !vistas.insert(opcao.as_str())) {
        return Err(ErroMotor::PedidoInvalido(format!(
            "opção repetida na enquete: {repetida}"
        )));
    }
    if usize::try_from(escolhas).map_or(true, |escolhas| escolhas > opcoes.len()) {
        return Err(ErroMotor::PedidoInvalido(format!(
            "a enquete tem {} opções e não aceita {escolhas} escolhas",
            opcoes.len()
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use wacore_binary::Jid;
    use waproto::protobuf::MessageField;
    use waproto::whatsapp as wa;
    use whatsapp_rust::proto_helpers::MessageExt;
    use whatsapp_rust::schemas::{Collection, FAVORITES, IndexPart};

    use whatsapp_rust::{MediaDeletion, ReceiptVisibility, SendOptions, StarredMessages};

    use zap_motor_contrato::{ErroMotor, PedidoEnvio, RefMensagem, TipoLeitura};

    use super::{
        Recibo, montar_enquete, opcoes_envio, opcoes_limpeza, recibo, referencia,
        sem_cifra_de_conversa, valor_favoritas, voto_cifrado,
    };

    fn contato() -> Jid {
        "5562900000001@s.whatsapp.net".parse().expect("JID")
    }

    fn grupo() -> Jid {
        "120363000000000001@g.us".parse().expect("JID de grupo")
    }

    fn opcoes(nomes: &[&str]) -> Vec<String> {
        nomes.iter().map(|nome| (*nome).to_owned()).collect()
    }

    fn texto(conteudo: &str) -> wa::Message {
        let mut mensagem = wa::Message::default();
        mensagem.conversation = Some(conteudo.to_owned());
        mensagem
    }

    fn contexto_com_expiracao(segundos: u32) -> MessageField<wa::ContextInfo> {
        let mut contexto = wa::ContextInfo::default();
        contexto.expiration = Some(segundos);
        MessageField::some(contexto)
    }

    /// A enquete "Almoço?" com as opções "Sim" e "Não" e uma escolha só, montada campo a campo,
    /// com o segredo fixado.
    fn enquete_do_go(segredo: [u8; 32]) -> wa::Message {
        let mut enquete = wa::message::PollCreationMessage::default();
        enquete.name = Some("Almoço?".to_owned());
        enquete.options = ["Sim", "Não"]
            .iter()
            .map(|nome| {
                let mut opcao = wa::message::poll_creation_message::Option::default();
                opcao.option_name = Some((*nome).to_owned());
                opcao
            })
            .collect();
        enquete.selectable_options_count = Some(1);
        let mut contexto = wa::MessageContextInfo::default();
        contexto.message_secret = Some(segredo.to_vec());
        let mut mensagem = wa::Message::default();
        mensagem.poll_creation_message = MessageField::some(enquete);
        mensagem.message_context_info = MessageField::some(contexto);
        mensagem
    }

    #[test]
    fn enquete_sai_com_os_campos_do_build_poll_creation_do_go() {
        let segredo = [7; 32];

        let montada = montar_enquete("Almoço?", &opcoes(&["Sim", "Não"]), 1, segredo);

        assert_eq!(montada, Ok(enquete_do_go(segredo)));
    }

    #[test]
    fn enquete_de_varias_escolhas_leva_zero_como_no_go() {
        let montada = montar_enquete("Quando?", &opcoes(&["Seg", "Ter", "Qua"]), 0, [1; 32])
            .expect("enquete válida");

        let enquete = montada
            .poll_creation_message
            .as_option()
            .expect("pollCreationMessage");
        assert_eq!(enquete.selectable_options_count, Some(0));
        assert!(montada.poll_creation_message_v3.is_unset());
    }

    #[test]
    fn enquete_recusa_opcoes_fora_do_limite_repetidas_e_escolhas_demais() {
        let uma = montar_enquete("?", &opcoes(&["Sim"]), 1, [0; 32]);
        let treze: Vec<String> = (1..=13).map(|n| n.to_string()).collect();
        let demais = montar_enquete("?", &treze, 1, [0; 32]);
        let repetida = montar_enquete("?", &opcoes(&["Sim", "Sim"]), 1, [0; 32]);
        let escolhas = montar_enquete("?", &opcoes(&["Sim", "Não"]), 3, [0; 32]);

        for resultado in [uma, demais, repetida, escolhas] {
            assert!(
                matches!(resultado, Err(ErroMotor::PedidoInvalido(_))),
                "{resultado:?}"
            );
        }
    }

    #[test]
    fn lista_de_aprovacao_sai_com_o_id_escolhido_pelo_servico() {
        // O menu de aprovação do Hermes: ListMessage SINGLE_SELECT enviada com o ID escolhido
        // pelo serviço.
        let mut lista = wa::message::ListMessage::default();
        lista.title = Some("Aprovação".to_owned());
        lista.list_type = Some(wa::message::list_message::ListType::SingleSelect);
        let mut mensagem = wa::Message::default();
        mensagem.list_message = MessageField::some(lista);
        let pedido = PedidoEnvio::new(grupo(), mensagem).com_id("3EB0APROVACAO");

        let opcoes = opcoes_envio(&pedido).expect("opções válidas");

        assert_eq!(
            opcoes.message_id.as_ref().map(|id| id.as_str()),
            Some("3EB0APROVACAO")
        );
        assert_eq!(opcoes.ephemeral_expiration, None);
    }

    /// A lista com o tipo pedido, como o serviço monta.
    fn lista(tipo: Option<wa::message::list_message::ListType>) -> wa::Message {
        let mut lista = wa::message::ListMessage::default();
        lista.title = Some("Aprovação".to_owned());
        lista.list_type = tipo;
        let mut mensagem = wa::Message::default();
        mensagem.list_message = MessageField::some(lista);
        mensagem
    }

    /// Um filho de nó extra: tag, `v` e `type`.
    type Filho = (String, String, String);

    /// Um nó extra da estrofe: tag e filhos.
    type NoExtra = (String, Vec<Filho>);

    /// Os nós extras da estrofe.
    fn nos_extras(opcoes: &SendOptions) -> Vec<NoExtra> {
        opcoes
            .extra_stanza_nodes
            .iter()
            .map(|no| {
                let filhos = no
                    .children()
                    .unwrap_or_default()
                    .iter()
                    .map(|filho| {
                        let mut atributos = filho.attrs();
                        let versao = atributos.optional_string("v").unwrap_or_default();
                        let tipo = atributos.optional_string("type").unwrap_or_default();
                        (
                            filho.tag.to_string(),
                            versao.into_owned(),
                            tipo.into_owned(),
                        )
                    })
                    .collect();
                (no.tag.to_string(), filhos)
            })
            .collect()
    }

    /// O `<biz><list v="2" type="..."/></biz>` esperado de uma lista do `tipo` dado.
    fn biz_da_lista(tipo: &str) -> Vec<NoExtra> {
        vec![(
            "biz".to_owned(),
            vec![("list".to_owned(), "2".to_owned(), tipo.to_owned())],
        )]
    }

    #[test]
    fn lista_sai_com_o_no_biz_do_whatsmeow() {
        // Toda ListMessage leva `<biz><list v="2" type="single_select"/></biz>`, com o tipo em
        // minúsculas.
        let unica = PedidoEnvio::new(
            grupo(),
            lista(Some(wa::message::list_message::ListType::SingleSelect)),
        );
        let produtos = PedidoEnvio::new(
            contato(),
            lista(Some(wa::message::list_message::ListType::PRODUCT_LIST)),
        );
        let sem_tipo = PedidoEnvio::new(contato(), lista(None));

        let unica = opcoes_envio(&unica).expect("opções válidas");
        let produtos = opcoes_envio(&produtos).expect("opções válidas");
        let sem_tipo = opcoes_envio(&sem_tipo).expect("opções válidas");

        assert_eq!(nos_extras(&unica), biz_da_lista("single_select"));
        assert_eq!(nos_extras(&produtos), biz_da_lista("product_list"));
        assert_eq!(nos_extras(&sem_tipo), biz_da_lista("unknown"));
    }

    #[test]
    fn lista_dentro_da_efemera_tambem_leva_o_no_biz() {
        // A lista é desembrulhada antes de ler o tipo.
        let mut efemera = wa::message::FutureProofMessage::default();
        efemera.message = MessageField::some(lista(Some(
            wa::message::list_message::ListType::SingleSelect,
        )));
        let mut mensagem = wa::Message::default();
        mensagem.ephemeral_message = MessageField::some(efemera);
        let pedido = PedidoEnvio::new(contato(), mensagem);

        let opcoes = opcoes_envio(&pedido).expect("opções válidas");

        assert_eq!(nos_extras(&opcoes), biz_da_lista("single_select"));
    }

    #[test]
    fn texto_nao_leva_no_extra() {
        let pedido = PedidoEnvio::new(contato(), texto("oi"));

        let opcoes = opcoes_envio(&pedido).expect("opções válidas");

        assert!(nos_extras(&opcoes).is_empty());
    }

    #[test]
    fn id_vazio_no_pedido_e_recusado_antes_do_envio() {
        let pedido = PedidoEnvio::new(contato(), texto("oi")).com_id("");

        assert_eq!(
            opcoes_envio(&pedido).map(|_| ()),
            Err(ErroMotor::ReferenciaInvalida("ID da mensagem vazio"))
        );
    }

    #[test]
    fn expiracao_do_pedido_vai_para_as_opcoes_de_envio() {
        let pedido = PedidoEnvio::new(contato(), texto("oi")).com_expiracao(86_400);

        let opcoes = opcoes_envio(&pedido).expect("opções válidas");

        assert_eq!(opcoes.ephemeral_expiration, Some(86_400));
        assert!(opcoes.message_id.is_none());
    }

    #[test]
    fn expiracao_no_texto_simples_vira_texto_estendido_como_no_go() {
        // Conversation "oi" vira ExtendedTextMessage{Text: "oi", ContextInfo{Expiration: 86400}}.
        let mut esperado = wa::Message::default();
        esperado.extended_text_message = MessageField::some({
            let mut estendido = wa::message::ExtendedTextMessage::default();
            estendido.text = Some("oi".to_owned());
            estendido.context_info = contexto_com_expiracao(86_400);
            estendido
        });
        let mut mensagem = texto("oi");

        // É o passo que a whatsapp-rust aplica com o `ephemeral_expiration` das opções
        // (`src/send/mod.rs:1929-1937`).
        assert!(mensagem.set_ephemeral_expiration(86_400));

        assert_eq!(mensagem, esperado);
    }

    #[test]
    fn expiracao_na_imagem_no_contato_e_na_enquete_vai_no_contexto_como_no_go() {
        let mut imagem = wa::Message::default();
        imagem.image_message = MessageField::some({
            let mut parte = wa::message::ImageMessage::default();
            parte.caption = Some("legenda".to_owned());
            parte
        });
        let mut cartao = wa::Message::default();
        cartao.contact_message = MessageField::some({
            let mut parte = wa::message::ContactMessage::default();
            parte.display_name = Some("Fulano".to_owned());
            parte.vcard = Some("BEGIN:VCARD\nEND:VCARD".to_owned());
            parte
        });
        let mut enquete = enquete_do_go([3; 32]);

        for mensagem in [&mut imagem, &mut cartao, &mut enquete] {
            assert!(mensagem.set_ephemeral_expiration(604_800));
        }

        let contexto = contexto_com_expiracao(604_800);
        assert_eq!(
            imagem
                .image_message
                .as_option()
                .map(|p| (&p.caption, &p.context_info)),
            Some((&Some("legenda".to_owned()), &contexto))
        );
        assert_eq!(
            cartao.contact_message.as_option().map(|p| &p.context_info),
            Some(&contexto)
        );
        assert_eq!(
            enquete
                .poll_creation_message
                .as_option()
                .map(|p| &p.context_info),
            Some(&contexto)
        );
    }

    #[test]
    fn favoritas_saem_como_o_patch_index_favorites_do_go() {
        let favoritas = [contato(), grupo()];

        let valor = valor_favoritas(&favoritas, 1_700_000_000_000);

        let mut esperado = wa::SyncActionValue::default();
        esperado.timestamp = Some(1_700_000_000_000);
        esperado.favorites_action = MessageField::some({
            let mut acao = wa::sync_action_value::FavoritesAction::default();
            acao.favorites = ["5562900000001@s.whatsapp.net", "120363000000000001@g.us"]
                .iter()
                .map(|id| {
                    let mut favorita = wa::sync_action_value::favorites_action::Favorite::default();
                    favorita.id = Some((*id).to_owned());
                    favorita
                })
                .collect();
            acao
        });
        assert_eq!(valor, esperado);
        // Índice, versão e coleção do patch de favoritas: ["favorites"], 1, regular_high.
        assert_eq!(
            (FAVORITES.version, FAVORITES.collection),
            (1, Collection::RegularHigh)
        );
        assert!(matches!(
            FAVORITES.index_parts,
            [IndexPart::Literal { value: "favorites" }]
        ));
    }

    #[test]
    fn referencia_leva_conversa_id_autor_e_origem() {
        let autor: Jid = "5562900000002@s.whatsapp.net".parse().expect("JID");
        let alvo = RefMensagem::nova(grupo(), "3EB0AAAA", Some(autor.clone()), false).expect("ref");

        let convertida = referencia(&alvo).expect("referência aceita");

        assert_eq!(
            (
                convertida.chat(),
                convertida.id().as_str(),
                convertida.sender(),
                convertida.from_me()
            ),
            (&grupo(), "3EB0AAAA", Some(&autor), false)
        );
    }

    #[test]
    fn recibos_seguem_o_mark_read_do_whatsmeow() {
        assert_eq!(
            [
                TipoLeitura::Lida,
                TipoLeitura::LidaSoParaMim,
                TipoLeitura::Tocada,
                TipoLeitura::TocadaSoParaMim,
            ]
            .map(recibo),
            [
                Recibo::Leitura(ReceiptVisibility::AccountPrivacy),
                Recibo::Leitura(ReceiptVisibility::SelfOnly),
                Recibo::Reproducao(ReceiptVisibility::Visible),
                Recibo::Reproducao(ReceiptVisibility::SelfOnly),
            ]
        );
    }

    #[test]
    fn limpeza_leva_as_duas_escolhas_do_pedido() {
        let tudo = opcoes_limpeza(true, true);
        let so_mensagens = opcoes_limpeza(false, false);

        assert_eq!(
            (tudo.starred_messages, tudo.media),
            (StarredMessages::Delete, MediaDeletion::Delete)
        );
        assert_eq!(
            (so_mensagens.starred_messages, so_mensagens.media),
            (StarredMessages::Keep, MediaDeletion::Keep)
        );
    }

    #[test]
    fn canal_lista_e_status_nao_sao_criacao_de_ponta_a_ponta() {
        let destinos = [
            "120363000000000002@newsletter",
            "1700000000@broadcast",
            "status@broadcast",
            "5562900000001@s.whatsapp.net",
            "120363000000000001@g.us",
        ];

        let sem_cifra: Vec<bool> = destinos
            .iter()
            .map(|destino| sem_cifra_de_conversa(&destino.parse().expect("JID")))
            .collect();

        assert_eq!(sem_cifra, [true, true, true, false, false]);
    }

    #[test]
    fn voto_sem_conteudo_cifrado_e_recusado() {
        let mut vazio = wa::message::PollUpdateMessage::default();
        let mut sem_iv = wa::message::PollEncValue::default();
        sem_iv.enc_payload = Some(vec![1, 2, 3]);
        let mut so_payload = wa::message::PollUpdateMessage::default();
        so_payload.vote = MessageField::some(sem_iv);
        let mut completo = wa::message::PollEncValue::default();
        completo.enc_payload = Some(vec![1, 2, 3]);
        completo.enc_iv = Some(vec![9; 12]);
        vazio.sender_timestamp_ms = Some(1);
        let mut voto = wa::message::PollUpdateMessage::default();
        voto.vote = MessageField::some(completo);

        assert!(matches!(
            voto_cifrado(&vazio),
            Err(ErroMotor::PedidoInvalido(_))
        ));
        assert!(matches!(
            voto_cifrado(&so_payload),
            Err(ErroMotor::PedidoInvalido(_))
        ));
        let cifrado = voto_cifrado(&voto).expect("voto completo");
        assert_eq!(
            (cifrado.enc_payload, cifrado.enc_iv),
            (&[1_u8, 2, 3][..], &[9_u8; 12][..])
        );
    }
}
