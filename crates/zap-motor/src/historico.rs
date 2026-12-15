//! Conversão dos lotes de histórico (`HistorySync`) para o [`LoteHistorico`] do contrato.
//!
//! A derivação de cada mensagem segue o que o rustdoc de [`LoteHistorico`] descreve; do lote
//! saem as conversas, as mensagens, os nomes e os pares `@lid` e telefone.

use std::sync::Arc;

use wacore_binary::{Jid, Server};
use waproto::whatsapp as wa;

use zap_motor_contrato::{
    ConversaHistorico, InfoMensagem, LoteHistorico, MensagemHistorico, MensagemRecebida,
    NomeHistorico, OrigemMensagem, ParLidTelefone,
};

use crate::mensagem::{Desembrulhada, desembrulhar};

/// A identidade da conta no momento da conversão, que o histórico usa como remetente das
/// mensagens desta conta.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Identidade {
    /// Telefone da conta (`Client::pn`).
    pub(crate) telefone: Option<Jid>,
    /// `@lid` da conta (`Client::lid`).
    pub(crate) lid: Option<Jid>,
}

/// Converte um `HistorySync` decodificado no lote do contrato.
///
/// Conversa com `id` que não é JID fica de fora, com as mensagens. Mensagem sem remetente
/// derivável também, com log.
pub(crate) fn converter_historico(
    sync: &wa::HistorySync,
    id_pedido: Option<&str>,
    eu: &Identidade,
) -> LoteHistorico {
    LoteHistorico {
        tipo: sync.sync_type,
        id_pedido: id_pedido.map(str::to_owned),
        conversas: sync
            .conversations
            .iter()
            .filter_map(|conversa| converter_conversa(conversa, eu))
            .collect(),
        nomes: sync
            .pushnames
            .iter()
            .filter_map(|nome| {
                Some(NomeHistorico {
                    jid: nome.id.as_deref()?.parse().ok()?,
                    nome: nome.pushname.clone().unwrap_or_default(),
                })
            })
            .collect(),
        pares_lid: pares_lid(sync),
    }
}

fn converter_conversa(conversa: &wa::Conversation, eu: &Identidade) -> Option<ConversaHistorico> {
    let Ok(chat) = conversa.id.parse::<Jid>() else {
        log::warn!("conversa do histórico descartada: id não é JID");
        return None;
    };
    let mensagens = conversa
        .messages
        .iter()
        .filter_map(|item| item.message.as_option())
        .filter_map(|web| {
            Some(MensagemHistorico {
                mensagem: converter_web(&chat, web, eu)?,
                estrelada: web.starred.unwrap_or(false),
                votos: web.poll_updates.clone(),
            })
        })
        .collect();
    Some(ConversaHistorico {
        jid: chat,
        nome: conversa.name.clone(),
        nome_exibicao: conversa.display_name.clone(),
        nao_lidas: conversa.unread_count,
        mensagens,
    })
}

/// A mensagem do histórico no formato da recebida: `None` quando o remetente não sai, e a
/// mensagem é pulada.
fn converter_web(
    chat: &Jid,
    web: &wa::WebMessageInfo,
    eu: &Identidade,
) -> Option<MensagemRecebida> {
    let chave = web.key.as_option();
    let de_mim = chave.and_then(|c| c.from_me).unwrap_or(false);
    let mut id = chave.and_then(|c| c.id.clone()).unwrap_or_default();
    let Some(remetente) = remetente(chat, web, de_mim, eu) else {
        log::warn!("mensagem {id} do histórico descartada: sem remetente");
        return None;
    };
    let bruta = Arc::new(web.message.as_option().cloned().unwrap_or_default());
    let Desembrulhada {
        mut mensagem,
        editada,
    } = desembrulhar(&bruta);
    if let Some(edicao) = mensagem.protocol_message.as_option().filter(|protocolo| {
        protocolo.r#type == Some(wa::message::protocol_message::Type::MESSAGE_EDIT)
    }) {
        id = edicao
            .key
            .as_option()
            .and_then(|c| c.id.clone())
            .unwrap_or_default();
        mensagem = Arc::new(
            edicao
                .edited_message
                .as_option()
                .cloned()
                .unwrap_or_default(),
        );
    }
    Some(MensagemRecebida {
        mensagem,
        info: InfoMensagem {
            origem: OrigemMensagem {
                chat: chat.clone(),
                remetente,
                de_mim,
                grupo: chat.server == Server::Group,
                remetente_alt: None,
                destinatario_alt: None,
            },
            id,
            push_name: web.push_name.clone().unwrap_or_default(),
            em: web
                .message_timestamp
                .map_or(0, |segundos| i64::try_from(segundos).unwrap_or(i64::MAX)),
            offline: false,
            editada,
        },
        expiracao_efemera: None,
    })
}

/// Remetente da mensagem, sem aparelho: de mim, o autor original ou a identidade da conta no
/// servidor da conversa; em conversa individual, canal ou bot, a própria conversa; em grupo, o
/// participante.
fn remetente(chat: &Jid, web: &wa::WebMessageInfo, de_mim: bool, eu: &Identidade) -> Option<Jid> {
    if de_mim {
        match web.original_self_author_user_jid_string.as_deref() {
            Some(autor) if !autor.is_empty() => autor.parse().ok().as_ref().map(Jid::to_non_ad),
            _ if chat.server == Server::Lid => eu.lid.as_ref().map(Jid::to_non_ad),
            _ => eu.telefone.as_ref().map(Jid::to_non_ad),
        }
    } else if matches!(
        chat.server,
        Server::Pn | Server::Lid | Server::Newsletter | Server::Bot
    ) {
        Some(chat.clone())
    } else {
        let participante = web
            .participant
            .as_deref()
            .filter(|p| !p.is_empty())
            .or_else(|| {
                web.key
                    .as_option()
                    .and_then(|c| c.participant.as_deref())
                    .filter(|p| !p.is_empty())
            })?;
        participante.parse().ok().as_ref().map(Jid::to_non_ad)
    }
}

/// Pares `@lid` e telefone do lote, nesta ordem: primeiro `phoneNumberToLidMappings`, depois o
/// `lidJid` (ou o `id`) e o `pnJid` de cada conversa. Só entram pares de `@lid` com telefone, os
/// dois sem aparelho.
fn pares_lid(sync: &wa::HistorySync) -> Vec<ParLidTelefone> {
    let dos_mapeamentos = sync
        .phone_number_to_lid_mappings
        .iter()
        .map(|par| (par.lid_jid.as_deref(), par.pn_jid.as_deref()));
    let das_conversas = sync.conversations.iter().map(|conversa| {
        let lid = conversa
            .lid_jid
            .as_deref()
            .filter(|lid| !lid.is_empty())
            .unwrap_or(&conversa.id);
        (Some(lid), conversa.pn_jid.as_deref())
    });
    dos_mapeamentos
        .chain(das_conversas)
        .filter_map(|(lid, telefone)| {
            let lid: Jid = lid?.parse().ok()?;
            let telefone: Jid = telefone?.parse().ok()?;
            (lid.server == Server::Lid && telefone.server == Server::Pn).then(|| ParLidTelefone {
                lid: lid.to_non_ad(),
                telefone: telefone.to_non_ad(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use wacore_binary::Jid;
    use waproto::protobuf::MessageField;
    use waproto::whatsapp as wa;

    use zap_motor_contrato::{
        ConversaHistorico, InfoMensagem, LoteHistorico, MensagemHistorico, MensagemRecebida,
        NomeHistorico, OrigemMensagem, ParLidTelefone,
    };

    use super::{Identidade, converter_historico};
    use crate::mensagem::tests::{embrulho, texto};

    const CONTATO: &str = "5511988887777@s.whatsapp.net";
    const GRUPO: &str = "120363000000000001@g.us";

    fn eu() -> Identidade {
        Identidade {
            telefone: Some(Jid::pn_device("5511900000009", 7)),
            lid: Some(Jid::lid_device("999", 7)),
        }
    }

    fn jid(texto: &str) -> Jid {
        texto.parse().expect("JID de teste válido")
    }

    fn web(id: &str, de_mim: bool, conteudo: wa::Message) -> wa::WebMessageInfo {
        let mut chave = wa::MessageKey::default();
        chave.id = Some(id.to_owned());
        chave.from_me = Some(de_mim);
        chave.remote_jid = Some("ignorado@s.whatsapp.net".to_owned());
        let mut mensagem = wa::WebMessageInfo::default();
        mensagem.key = MessageField::some(chave);
        mensagem.message = MessageField::some(conteudo);
        mensagem.message_timestamp = Some(1_765_000_000);
        mensagem.push_name = Some("Fulano".to_owned());
        mensagem
    }

    fn conversa(id: &str, mensagens: Vec<wa::WebMessageInfo>) -> wa::Conversation {
        let mut conversa = wa::Conversation::default();
        conversa.id = id.to_owned();
        conversa.messages = mensagens
            .into_iter()
            .map(|mensagem| {
                let mut item = wa::HistorySyncMsg::default();
                item.message = MessageField::some(mensagem);
                item
            })
            .collect();
        conversa
    }

    fn lote(conversas: Vec<wa::Conversation>) -> wa::HistorySync {
        let mut sync = wa::HistorySync::default();
        sync.sync_type = wa::history_sync::HistorySyncType::RECENT;
        sync.conversations = conversas;
        sync
    }

    fn recebida(
        chat: &str,
        remetente: Jid,
        de_mim: bool,
        id: &str,
        conteudo: wa::Message,
    ) -> MensagemRecebida {
        let chat = jid(chat);
        MensagemRecebida {
            mensagem: Arc::new(conteudo),
            info: InfoMensagem {
                origem: OrigemMensagem {
                    grupo: chat.server == wacore_binary::Server::Group,
                    chat,
                    remetente,
                    de_mim,
                    remetente_alt: None,
                    destinatario_alt: None,
                },
                id: id.to_owned(),
                push_name: "Fulano".to_owned(),
                em: 1_765_000_000,
                offline: false,
                editada: false,
            },
            expiracao_efemera: None,
        }
    }

    /// As mensagens convertidas da única conversa do lote.
    fn mensagens_de(sync: &wa::HistorySync, eu: &Identidade) -> Vec<MensagemRecebida> {
        let convertido = converter_historico(sync, None, eu);
        assert_eq!(convertido.conversas.len(), 1, "esperava uma conversa");
        convertido.conversas[0]
            .mensagens
            .iter()
            .map(|m| m.mensagem.clone())
            .collect()
    }

    #[test]
    fn conversa_direta_usa_o_chat_como_remetente() {
        let sync = lote(vec![conversa(CONTATO, vec![web("M1", false, texto("oi"))])]);

        assert_eq!(
            mensagens_de(&sync, &eu()),
            vec![recebida(CONTATO, jid(CONTATO), false, "M1", texto("oi"))]
        );
    }

    #[test]
    fn chat_lid_canal_e_bot_tambem_usam_o_chat_como_remetente() {
        for chat in ["123456@lid", "120363999@newsletter", "13135550002@bot"] {
            let sync = lote(vec![conversa(chat, vec![web("M1", false, texto("oi"))])]);

            assert_eq!(
                mensagens_de(&sync, &eu()),
                vec![recebida(chat, jid(chat), false, "M1", texto("oi"))],
                "chat {chat}"
            );
        }
    }

    #[test]
    fn grupo_usa_o_participante_da_mensagem_sem_aparelho_e_depois_o_da_chave() {
        let mut com_participante = web("M1", false, texto("um"));
        com_participante.participant = Some("5511900000001:5@s.whatsapp.net".to_owned());
        let mut com_chave = web("M2", false, texto("dois"));
        com_chave.key.get_or_insert_default().participant = Some("222@lid".to_owned());
        let sem_autor = web("M3", false, texto("três"));
        let sync = lote(vec![conversa(
            GRUPO,
            vec![com_participante, com_chave, sem_autor],
        )]);

        assert_eq!(
            mensagens_de(&sync, &eu()),
            vec![
                recebida(
                    GRUPO,
                    jid("5511900000001@s.whatsapp.net"),
                    false,
                    "M1",
                    texto("um")
                ),
                recebida(GRUPO, jid("222@lid"), false, "M2", texto("dois")),
            ]
        );
    }

    #[test]
    fn mensagem_desta_conta_usa_o_autor_original_ou_a_identidade_sempre_sem_aparelho() {
        let mut com_autor = web("M1", true, texto("um"));
        com_autor.original_self_author_user_jid_string =
            Some("5511900000009:3@s.whatsapp.net".to_owned());
        let sync_grupo = lote(vec![conversa(
            GRUPO,
            vec![com_autor, web("M2", true, texto("dois"))],
        )]);
        let sync_lid = lote(vec![conversa(
            "123456@lid",
            vec![web("M3", true, texto("três"))],
        )]);

        assert_eq!(
            mensagens_de(&sync_grupo, &eu()),
            vec![
                recebida(
                    GRUPO,
                    jid("5511900000009@s.whatsapp.net"),
                    true,
                    "M1",
                    texto("um")
                ),
                recebida(GRUPO, Jid::pn("5511900000009"), true, "M2", texto("dois")),
            ]
        );
        assert_eq!(
            mensagens_de(&sync_lid, &eu()),
            vec![recebida(
                "123456@lid",
                Jid::lid("999"),
                true,
                "M3",
                texto("três")
            )]
        );
    }

    #[test]
    fn mensagem_desta_conta_sem_identidade_e_descartada() {
        let sync = lote(vec![conversa(CONTATO, vec![web("M1", true, texto("oi"))])]);

        assert_eq!(mensagens_de(&sync, &Identidade::default()), Vec::new());
    }

    #[test]
    fn edicao_vira_a_mensagem_editada_com_o_conteudo_novo() {
        let mut chave_editada = wa::MessageKey::default();
        chave_editada.id = Some("ORIGINAL".to_owned());
        let mut protocolo = wa::message::ProtocolMessage::default();
        protocolo.r#type = Some(wa::message::protocol_message::Type::MESSAGE_EDIT);
        protocolo.key = MessageField::some(chave_editada);
        protocolo.edited_message = MessageField::some(texto("corrigido"));
        let mut edicao = wa::Message::default();
        edicao.protocol_message = MessageField::some(protocolo);
        let mut embrulhada = wa::Message::default();
        embrulhada.edited_message = MessageField::some(embrulho(edicao));
        let sync = lote(vec![conversa(
            CONTATO,
            vec![web("EDICAO", false, embrulhada)],
        )]);

        let mut esperada = recebida(CONTATO, jid(CONTATO), false, "ORIGINAL", texto("corrigido"));
        esperada.info.editada = true;
        assert_eq!(mensagens_de(&sync, &eu()), vec![esperada]);
    }

    #[test]
    fn conteudo_passa_pelo_desembrulho_do_ao_vivo() {
        let mut efemera = wa::Message::default();
        efemera.ephemeral_message = MessageField::some(embrulho(texto("some")));
        let sync = lote(vec![conversa(CONTATO, vec![web("M1", false, efemera)])]);

        assert_eq!(
            mensagens_de(&sync, &eu()),
            vec![recebida(CONTATO, jid(CONTATO), false, "M1", texto("some"))]
        );
    }

    #[test]
    fn lote_leva_tipo_pedido_conversas_nomes_estrela_votos_e_pares() {
        let mut estrelada = web("M1", false, texto("guardar"));
        estrelada.starred = Some(true);
        let mut voto = wa::PollUpdate::default();
        voto.sender_timestamp_ms = Some(1_765_000_000_123);
        estrelada.poll_updates = vec![voto.clone()];
        let mut grupo = conversa(GRUPO, Vec::new());
        grupo.name = Some("RPG".to_owned());
        grupo.display_name = Some("RPG de sábado".to_owned());
        grupo.unread_count = Some(3);
        let mut direta = conversa("123456@lid", vec![estrelada]);
        direta.pn_jid = Some(CONTATO.to_owned());
        let mut so_telefone = conversa("5511977776666@s.whatsapp.net", Vec::new());
        so_telefone.lid_jid = Some("654321@lid".to_owned());
        so_telefone.pn_jid = Some("5511977776666@s.whatsapp.net".to_owned());
        let invalida = conversa("não é jid@@", vec![web("X", false, texto("x"))]);
        let mut sync = lote(vec![grupo, direta, so_telefone, invalida]);
        sync.sync_type = wa::history_sync::HistorySyncType::ON_DEMAND;
        sync.pushnames = vec![
            {
                let mut nome = wa::Pushname::default();
                nome.id = Some(CONTATO.to_owned());
                nome.pushname = Some("Fulano".to_owned());
                nome
            },
            {
                let mut nome = wa::Pushname::default();
                nome.id = Some("inválido@@".to_owned());
                nome.pushname = Some("Ninguém".to_owned());
                nome
            },
        ];
        sync.phone_number_to_lid_mappings = vec![
            {
                let mut par = wa::PhoneNumberToLIDMapping::default();
                par.lid_jid = Some("777:2@lid".to_owned());
                par.pn_jid = Some("5511955554444@s.whatsapp.net".to_owned());
                par
            },
            {
                let mut par = wa::PhoneNumberToLIDMapping::default();
                par.lid_jid = Some("5511955554444@s.whatsapp.net".to_owned());
                par.pn_jid = Some("777@lid".to_owned());
                par
            },
        ];

        let convertido = converter_historico(&sync, Some("PEDIDO-1"), &eu());

        assert_eq!(
            convertido,
            LoteHistorico {
                tipo: wa::history_sync::HistorySyncType::ON_DEMAND,
                id_pedido: Some("PEDIDO-1".to_owned()),
                conversas: vec![
                    ConversaHistorico {
                        jid: jid(GRUPO),
                        nome: Some("RPG".to_owned()),
                        nome_exibicao: Some("RPG de sábado".to_owned()),
                        nao_lidas: Some(3),
                        mensagens: Vec::new(),
                    },
                    ConversaHistorico {
                        jid: jid("123456@lid"),
                        nome: None,
                        nome_exibicao: None,
                        nao_lidas: None,
                        mensagens: vec![MensagemHistorico {
                            mensagem: recebida(
                                "123456@lid",
                                jid("123456@lid"),
                                false,
                                "M1",
                                texto("guardar")
                            ),
                            estrelada: true,
                            votos: vec![voto],
                        }],
                    },
                    ConversaHistorico {
                        jid: jid("5511977776666@s.whatsapp.net"),
                        nome: None,
                        nome_exibicao: None,
                        nao_lidas: None,
                        mensagens: Vec::new(),
                    },
                ],
                nomes: vec![NomeHistorico {
                    jid: jid(CONTATO),
                    nome: "Fulano".to_owned(),
                }],
                pares_lid: vec![
                    ParLidTelefone {
                        lid: Jid::lid("777"),
                        telefone: Jid::pn("5511955554444"),
                    },
                    ParLidTelefone {
                        lid: Jid::lid("123456"),
                        telefone: jid(CONTATO),
                    },
                    ParLidTelefone {
                        lid: Jid::lid("654321"),
                        telefone: Jid::pn("5511977776666"),
                    },
                ],
            }
        );
    }
}
