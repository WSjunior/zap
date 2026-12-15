//! Conversão de cada `Event` da whatsapp-rust no [`EventoMotor`] do contrato.
//!
//! Os números de linha sem prefixo são de `wacore/src/types/events.rs` no commit fixado.
//!
//! Descartados de propósito (o serviço não trata nenhum deles, e o contrato não tem variante):
//! `PairingCode` (o código sai do retorno de
//! [`zap_motor_contrato::Motor::parear_por_codigo`]), `QrScannedWithoutMultidevice`, passkey, `ServerAck`, `UndecryptableMessage`,
//! `EncDecryptFailed`, `DecryptedPayload`, `SentFrame`, `RawNode`, `Notification`,
//! `MexNotification`, `StreamError`, `DirtyState`, `DeviceListUpdate`, `IdentityChange`,
//! `BusinessStatusUpdate`, `UserAboutUpdate`, `ContactUpdated`, `ContactNumberChanged`,
//! `ContactSyncRequested`, `ContactRemoved`, `SelfPushNameUpdated`, `RetiredPushNameUpdate`
//! (nunca emitido), etiquetas, figurinhas, respostas rápidas, `LockChatUpdate`,
//! `UserStatusMuteUpdate`, `StatusPrivacyUpdate`, `DisableLinkPreviewsUpdate`,
//! `ChatThemeUpdate`, `ReachoutTimelockUpdate`, `DisappearingModeChanged`, `NewsletterLiveUpdate`,
//! `ClientExpirationChanged`, `CompanionCodeRequest` e `FullHistorySyncOnDemandResponse`. As
//! chamadas ficam em [`crate::chamadas`].

use std::sync::Arc;

use whatsapp_rust::time::Timestamp;
use whatsapp_rust::types::events::{Event, GroupUpdate, LazyHistorySync, LoggedOut, MessageBatch};
use whatsapp_rust::types::presence::{ChatActivity, PresenceStatus, ReceiptType};
use whatsapp_rust::wacore::stanza::groups::{GroupNotificationAction, GroupParticipantInfo};

use zap_motor_contrato::{
    AcaoGrupo, ColecaoAppState, ConversaApagada, ConversaLimpa, EstadoConversa, EventoMotor,
    FotoAlterada, MembroNotificado, MudancaConversa, MudancaGrupo, MudancaMensagem,
    PresencaContato, PresencaConversa, Recibo, RelatorioSincronizacao, TipoRecibo,
};

use crate::chamadas::converter_chamada;
use crate::historico::{Identidade, converter_historico};
use crate::mensagem::{converter_mensagem, converter_origem};

/// A [`MudancaConversa`] de um evento de app state sobre uma conversa (arquivar, fixar,
/// silenciar, marcar como lida, contato): os campos têm o mesmo nome em todos.
macro_rules! mudanca_conversa {
    ($u:expr) => {
        MudancaConversa {
            jid: $u.jid.clone(),
            em: segundos($u.action_timestamp),
            acao: (*$u.action).clone(),
            de_sincronizacao_completa: $u.from_full_sync,
        }
    };
}

/// A [`MudancaMensagem`] de um evento de app state sobre uma mensagem (estrela, apagar para mim).
macro_rules! mudanca_mensagem {
    ($u:expr) => {
        MudancaMensagem {
            chat: $u.chat_jid.clone(),
            participante: $u.participant_jid.clone(),
            id: $u.message_id.clone(),
            de_mim: $u.from_me,
            em: segundos($u.action_timestamp),
            acao: (*$u.action).clone(),
            de_sincronizacao_completa: $u.from_full_sync,
        }
    };
}

/// Converte um evento do motor; `None` quando o serviço não usa o evento (lista no rustdoc do
/// módulo) ou quando o evento já foi entregue por outro caminho.
///
/// `identidade` dá a identidade da conta no momento; só a conversão do histórico a usa, e só ela a
/// avalia.
pub(crate) fn converter_evento(
    evento: &Event,
    identidade: &dyn Fn() -> Identidade,
) -> Option<EventoMotor> {
    match evento {
        Event::Connected(_) => Some(EventoMotor::Conectado),
        Event::Disconnected(_) => Some(EventoMotor::Desconectado),
        Event::LoggedOut(saida) => Some(EventoMotor::SessaoEncerrada {
            motivo: motivo_da_saida(saida),
        }),
        Event::StreamReplaced(_) => Some(EventoMotor::SessaoSubstituida),
        Event::TemporaryBan(banimento) => Some(EventoMotor::BanimentoTemporario {
            codigo: banimento.code.code(),
            duracao: banimento.expire,
        }),
        Event::ConnectFailure(falha) => Some(EventoMotor::FalhaConexao {
            codigo: falha.reason.code(),
            mensagem: falha.message.clone(),
        }),
        Event::ClientOutdated(_) => Some(EventoMotor::ClienteDesatualizado),
        Event::OfflineSyncPreview(previa) => Some(EventoMotor::PreviaSincronizacaoOffline {
            total: previa.total,
            mensagens: previa.messages,
        }),
        Event::OfflineSyncCompleted(fim) => Some(EventoMotor::SincronizacaoOfflineConcluida {
            quantidade: fim.count,
        }),
        Event::OfflineSyncInterrupted(parada) => {
            Some(EventoMotor::SincronizacaoOfflineInterrompida {
                total: parada.total,
                entregues: parada.delivered,
            })
        }
        Event::Messages(lote) => converter_lote(lote),
        Event::Receipt(recibo) => Some(EventoMotor::Recibo(Recibo {
            origem: zap_motor_contrato::OrigemMensagem {
                // A whatsapp-rust não preenche o `is_group` do recibo; o grupo vem da conversa.
                grupo: recibo.source.is_group
                    || recibo.source.chat.server == wacore_binary::Server::Group,
                ..converter_origem(&recibo.source)
            },
            ids: recibo.message_ids.iter().map(ToString::to_string).collect(),
            em: recibo.timestamp.as_secs(),
            tipo: tipo_do_recibo(&recibo.r#type),
        })),
        Event::ChatPresence(presenca) => Some(EventoMotor::PresencaConversa(PresencaConversa {
            origem: converter_origem(&presenca.source),
            estado: estado_da_conversa(presenca.state),
        })),
        Event::Presence(presenca) => Some(EventoMotor::PresencaContato(PresencaContato {
            jid: presenca.from.clone(),
            online: matches!(presenca.status, PresenceStatus::Available),
            visto_em: presenca.last_seen.map(Timestamp::as_secs),
        })),
        Event::HistorySync(lote) => converter_lote_historico(lote, &identidade()),
        Event::GroupUpdate(mudanca) => Some(EventoMotor::Grupo(converter_grupo(mudanca))),
        Event::PictureUpdate(foto) => Some(EventoMotor::FotoAlterada(FotoAlterada {
            jid: foto.jid.clone(),
            autor: foto.author.clone(),
            removida: foto.removed,
            id: foto.picture_id.clone(),
        })),
        Event::ArchiveUpdate(u) => Some(EventoMotor::Arquivada(mudanca_conversa!(u))),
        Event::PinUpdate(u) => Some(EventoMotor::Fixada(mudanca_conversa!(u))),
        Event::MuteUpdate(u) => Some(EventoMotor::Silenciada(mudanca_conversa!(u))),
        Event::MarkChatAsReadUpdate(u) => Some(EventoMotor::LidaNaConversa(mudanca_conversa!(u))),
        Event::ContactUpdate(u) => Some(EventoMotor::Contato(mudanca_conversa!(u))),
        Event::FavoritesUpdate(u) => Some(EventoMotor::Favoritas {
            acao: (*u.action).clone(),
            de_sincronizacao_completa: u.from_full_sync,
        }),
        Event::UnarchiveChatsSettingUpdate(u) => Some(EventoMotor::ConfiguracaoArquivadas {
            desarquivar_ao_receber: u.unarchive_chats,
            de_sincronizacao_completa: u.from_full_sync,
        }),
        Event::StarUpdate(u) => Some(EventoMotor::Estrela(mudanca_mensagem!(u))),
        Event::DeleteMessageForMeUpdate(u) => {
            Some(EventoMotor::ApagadaParaMim(mudanca_mensagem!(u)))
        }
        Event::ClearChatUpdate(u) => Some(EventoMotor::ConversaLimpa(ConversaLimpa {
            jid: u.jid.clone(),
            apagar_estreladas: u.delete_starred,
            apagar_midia: u.delete_media,
            em: segundos(u.action_timestamp),
            acao: (*u.action).clone(),
            de_sincronizacao_completa: u.from_full_sync,
        })),
        Event::DeleteChatUpdate(u) => Some(EventoMotor::ConversaApagada(ConversaApagada {
            jid: u.jid.clone(),
            apagar_midia: u.delete_media,
            em: segundos(u.action_timestamp),
            acao: (*u.action).clone(),
            de_sincronizacao_completa: u.from_full_sync,
        })),
        Event::AppStateSyncFailed(falha) => Some(EventoMotor::SincronizacaoAppStateFalhou {
            relatorio: RelatorioSincronizacao {
                sincronizadas: Vec::new(),
                fatais: colecoes(&falha.fatal),
                repetiveis: colecoes(&falha.retryable),
                puladas: colecoes(&falha.skipped),
            },
            conectado: falha.connected,
        }),
        Event::PairingQrCode(qr) => Some(EventoMotor::QrPareamento {
            codigo: qr.code.clone(),
        }),
        Event::PairingQrCodesExhausted(_) => Some(EventoMotor::QrPareamentoEsgotado),
        Event::PairingCodeRefresh(_) => Some(EventoMotor::CodigoPareamentoVencido),
        Event::PairSuccess(par) => Some(EventoMotor::PareamentoConcluido {
            jid: par.id.clone(),
            lid: par.lid.clone(),
        }),
        Event::PairError(erro) => Some(EventoMotor::PareamentoFalhou {
            motivo: erro.error.clone(),
        }),
        Event::PairingCodeError(erro) => Some(EventoMotor::PareamentoFalhou {
            motivo: erro.error.clone(),
        }),
        Event::IncomingCall(_) | Event::MissedCall(_) | Event::CallEndedElsewhere(_) => {
            converter_chamada(evento)
        }
        _ => None,
    }
}

/// Lote de `Event::Messages`: o que o gancho de durabilidade já gravou (`hook_committed`) não
/// vira evento, porque o serviço já recebeu essas mensagens pelo
/// [`zap_motor_contrato::GravadorDuravel`]. Sobram os canais e as recuperadas por PDO
/// (`MessageBatch::hook_committed`, `:1711-1727`).
fn converter_lote(lote: &MessageBatch) -> Option<EventoMotor> {
    if lote.hook_committed || lote.is_empty() {
        return None;
    }
    let mensagens: Arc<[_]> = lote.iter().map(converter_mensagem).collect();
    Some(EventoMotor::Mensagens(mensagens))
}

/// Decodifica o lote (`LazyHistorySync::get`, `:158`) e converte. Lote que não decodifica é
/// descartado com log: não há o que entregar.
fn converter_lote_historico(lote: &LazyHistorySync, eu: &Identidade) -> Option<EventoMotor> {
    let Some(sync) = lote.get() else {
        log::warn!(
            "lote de histórico descartado: não decodificou (tipo {})",
            lote.sync_type()
        );
        return None;
    };
    let convertido = converter_historico(sync, lote.peer_data_request_session_id(), eu);
    Some(EventoMotor::Historico(Box::new(convertido)))
}

fn motivo_da_saida(saida: &LoggedOut) -> String {
    let codigo = format!("código {}", saida.reason.code());
    let aviso = saida
        .logout_message
        .as_ref()
        .and_then(|aviso| aviso.header.as_ref().or(aviso.subtext.as_ref()));
    match aviso {
        Some(aviso) => format!("{codigo}: {aviso}"),
        None => codigo,
    }
}

/// Os tipos de recibo que o serviço usa; o resto vira `TipoRecibo::Outro`, que ele ignora.
fn tipo_do_recibo(tipo: &ReceiptType) -> TipoRecibo {
    match tipo {
        ReceiptType::Delivered => TipoRecibo::Entregue,
        ReceiptType::Read => TipoRecibo::Lida,
        ReceiptType::ReadSelf => TipoRecibo::LidaPorMim,
        ReceiptType::Played => TipoRecibo::Tocada,
        ReceiptType::PlayedSelf => TipoRecibo::TocadaPorMim,
        _ => TipoRecibo::Outro,
    }
}

fn estado_da_conversa(atividade: ChatActivity) -> EstadoConversa {
    match atividade {
        ChatActivity::Typing => EstadoConversa::Digitando,
        ChatActivity::RecordingAudio => EstadoConversa::GravandoAudio,
        _ => EstadoConversa::Pausado,
    }
}

fn converter_grupo(mudanca: &GroupUpdate) -> MudancaGrupo {
    MudancaGrupo {
        grupo: mudanca.group_jid.clone(),
        autor: mudanca.participant.clone(),
        em: mudanca.timestamp.as_secs(),
        acao: acao_do_grupo(&mudanca.action),
    }
}

/// Ação de grupo (`wacore/src/stanza/groups.rs:196-345`). As que o contrato não modela viram
/// [`AcaoGrupo::Outra`] com o nome do protocolo: o serviço só busca o grupo de novo.
fn acao_do_grupo(acao: &GroupNotificationAction) -> AcaoGrupo {
    match acao {
        GroupNotificationAction::Create { .. } => AcaoGrupo::Criado,
        GroupNotificationAction::Add { participants, .. } => {
            AcaoGrupo::Entraram(membros(participants))
        }
        GroupNotificationAction::Remove { participants, .. } => {
            AcaoGrupo::Sairam(membros(participants))
        }
        GroupNotificationAction::Promote { participants, .. } => {
            AcaoGrupo::Promovidos(membros(participants))
        }
        GroupNotificationAction::Demote { participants, .. } => {
            AcaoGrupo::Rebaixados(membros(participants))
        }
        GroupNotificationAction::Subject { subject, .. } => AcaoGrupo::Nome(subject.clone()),
        GroupNotificationAction::Description { description, .. } => {
            AcaoGrupo::Descricao(description.clone())
        }
        GroupNotificationAction::Announce => AcaoGrupo::SoAdminsEnviam(true),
        GroupNotificationAction::NotAnnounce => AcaoGrupo::SoAdminsEnviam(false),
        GroupNotificationAction::Locked { .. } => AcaoGrupo::SoAdminsEditam(true),
        GroupNotificationAction::Unlocked => AcaoGrupo::SoAdminsEditam(false),
        GroupNotificationAction::Ephemeral { expiration, .. } => {
            AcaoGrupo::Temporizador(*expiration)
        }
        GroupNotificationAction::MembershipApprovalMode { enabled, .. } => {
            AcaoGrupo::AprovacaoEntrada(*enabled)
        }
        outra => AcaoGrupo::Outra(outra.wire_tag().to_owned()),
    }
}

fn membros(participantes: &[GroupParticipantInfo]) -> Vec<MembroNotificado> {
    participantes
        .iter()
        .map(|participante| MembroNotificado {
            jid: participante.jid.clone(),
            telefone: participante.phone_number.clone(),
        })
        .collect()
}

/// Coleções pelo nome que o `AppStateSyncFailed` traz (`:844-855`).
fn colecoes(nomes: &[String]) -> Vec<ColecaoAppState> {
    nomes
        .iter()
        .map(|nome| ColecaoAppState::do_nome(nome))
        .collect()
}

fn segundos(instante: Option<Timestamp>) -> Option<i64> {
    instante.map(Timestamp::as_secs)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::io::Write;
    use std::sync::Arc;
    use std::time::Duration;

    use flate2::Compression;
    use flate2::write::ZlibEncoder;

    use wacore_binary::Jid;
    use waproto::protobuf::MessageField;
    use waproto::whatsapp as wa;
    use whatsapp_rust::NodeBuilder;
    use whatsapp_rust::bytes::Bytes;
    use whatsapp_rust::time::Timestamp;
    use whatsapp_rust::types::events::{
        AppStateSyncFailed, ArchiveUpdate, BatchOrigin, ChatPresenceUpdate, ClearChatUpdate,
        ClientOutdated, ConnectFailure, ConnectFailureReason, Connected, ContactUpdate,
        DeleteChatUpdate, DeleteMessageForMeUpdate, Disconnected, Event, FavoritesUpdate,
        GroupUpdate, LazyHistorySync, LoggedOut, LogoutMessage, MarkChatAsReadUpdate, MessageBatch,
        MuteUpdate, OfflineSyncCompleted, OfflineSyncInterrupted, OfflineSyncPreview, PairError,
        PairSuccess, PairingCodeError, PairingCodeRefresh, PairingQrCode, PairingQrCodesExhausted,
        PictureUpdate, PinUpdate, PresenceUpdate, QrScannedWithoutMultidevice, Receipt,
        SelfPushNameUpdated, StarUpdate, StreamReplaced, TempBanReason, TemporaryBan,
        UnarchiveChatsSettingUpdate,
    };
    use whatsapp_rust::types::message::MessageSource;
    use whatsapp_rust::types::presence::{ChatActivity, PresenceStatus, ReceiptType};
    use whatsapp_rust::wacore::net::DisconnectReason;
    use whatsapp_rust::wacore::stanza::groups::{GroupNotificationAction, GroupParticipantInfo};

    use zap_motor_contrato::{
        AcaoGrupo, ColecaoAppState, ConversaApagada, ConversaHistorico, ConversaLimpa,
        EstadoConversa, EventoMotor, FotoAlterada, InfoMensagem, LoteHistorico, MembroNotificado,
        MensagemHistorico, MensagemRecebida, MudancaConversa, MudancaGrupo, MudancaMensagem,
        OrigemMensagem, PresencaContato, PresencaConversa, Recibo, RelatorioSincronizacao,
        TipoRecibo,
    };

    use super::converter_evento;
    use crate::historico::Identidade;
    use crate::mensagem::converter_origem;
    use crate::mensagem::tests::{embrulho, recebida, texto};

    fn converter(evento: Event) -> Option<EventoMotor> {
        converter_evento(&evento, &Identidade::default)
    }

    /// A origem de [`origem_em_grupo`] como o contrato a espera.
    fn origem_em_grupo_no_contrato() -> OrigemMensagem {
        OrigemMensagem {
            chat: Jid::group("120363000000000001"),
            remetente: Jid::lid("111"),
            de_mim: false,
            grupo: true,
            remetente_alt: Some(Jid::pn("5511900000001")),
            destinatario_alt: None,
        }
    }

    /// O lote como a whatsapp-rust o entrega: o proto codificado e comprimido com zlib.
    fn lote_historico(sync: &wa::HistorySync, pedido: Option<&str>) -> LazyHistorySync {
        let mut cru = Vec::new();
        waproto::codec::history_sync_encode_into(sync, &mut cru);
        let mut zlib = ZlibEncoder::new(Vec::new(), Compression::default());
        zlib.write_all(&cru).expect("comprimiu o lote");
        let comprimido = zlib.finish().expect("fechou o zlib");
        LazyHistorySync::new(
            Bytes::from(comprimido),
            cru.len(),
            wa::history_sync::HistorySyncType::ON_DEMAND as i32,
            None,
            None,
        )
        .with_peer_data_request_session_id(pedido.map(str::to_owned))
    }

    fn instante(segundos: i64) -> Timestamp {
        Timestamp::from_secs(segundos).expect("horário de teste no intervalo")
    }

    fn grupo() -> Jid {
        Jid::group("120363000000000001")
    }

    fn origem_em_grupo() -> MessageSource {
        MessageSource {
            chat: grupo(),
            sender: Jid::lid("111"),
            is_group: true,
            sender_alt: Some(Jid::pn("5511900000001")),
            ..MessageSource::default()
        }
    }

    /// A whatsapp-rust não preenche o `is_group` no recibo: o grupo sai do JID da conversa.
    #[test]
    fn recibo_de_grupo_vem_marcado_como_grupo() {
        let recibo = Receipt::builder()
            .source(MessageSource {
                is_group: false,
                ..origem_em_grupo()
            })
            .message_ids(vec!["A1".into()])
            .timestamp(instante(1_765_000_100))
            .r#type(ReceiptType::Read)
            .offline(false)
            .build();

        let Some(EventoMotor::Recibo(convertido)) = converter(Event::Receipt(recibo)) else {
            panic!("recibo");
        };
        assert!(convertido.origem.grupo);
    }

    #[test]
    fn eventos_de_conexao_viram_as_variantes_de_conexao() {
        let casos = [
            (
                Event::Connected(Connected::builder().build()),
                EventoMotor::Conectado,
            ),
            (
                Event::Disconnected(
                    Disconnected::builder()
                        .reason(DisconnectReason::StreamEnded)
                        .build(),
                ),
                EventoMotor::Desconectado,
            ),
            (
                Event::StreamReplaced(StreamReplaced::builder().build()),
                EventoMotor::SessaoSubstituida,
            ),
            (
                Event::ClientOutdated(ClientOutdated::builder().build()),
                EventoMotor::ClienteDesatualizado,
            ),
            (
                Event::TemporaryBan(Box::new(
                    TemporaryBan::builder()
                        .code(TempBanReason::BlockedByUsers)
                        .expire(Duration::from_secs(3_600))
                        .build(),
                )),
                EventoMotor::BanimentoTemporario {
                    codigo: 102,
                    duracao: Duration::from_secs(3_600),
                },
            ),
            (
                Event::ConnectFailure(
                    ConnectFailure::builder()
                        .reason(ConnectFailureReason::ServiceUnavailable)
                        .message("indisponível".to_owned())
                        .build(),
                ),
                EventoMotor::FalhaConexao {
                    codigo: 503,
                    mensagem: Some("indisponível".to_owned()),
                },
            ),
        ];
        for (evento, esperado) in casos {
            assert_eq!(converter(evento), Some(esperado));
        }
    }

    #[test]
    fn sessao_encerrada_leva_o_codigo_e_o_titulo_do_aviso() {
        let evento = Event::LoggedOut(Box::new(
            LoggedOut::builder()
                .on_connect(true)
                .reason(ConnectFailureReason::LoggedOut)
                .logout_message(
                    LogoutMessage::builder()
                        .header("Aparelho desconectado".to_owned())
                        .build(),
                )
                .build(),
        ));

        assert_eq!(
            converter(evento),
            Some(EventoMotor::SessaoEncerrada {
                motivo: "código 401: Aparelho desconectado".to_owned(),
            })
        );
    }

    #[test]
    fn fila_offline_vira_previa_conclusao_e_interrupcao() {
        let previa = OfflineSyncPreview::builder()
            .total(10)
            .app_data_changes(1)
            .messages(7)
            .notifications(1)
            .receipts(1)
            .calls(0)
            .statuses(0)
            .build();
        let casos = [
            (
                Event::OfflineSyncPreview(previa),
                EventoMotor::PreviaSincronizacaoOffline {
                    total: 10,
                    mensagens: 7,
                },
            ),
            (
                Event::OfflineSyncCompleted(OfflineSyncCompleted::builder().count(10).build()),
                EventoMotor::SincronizacaoOfflineConcluida { quantidade: 10 },
            ),
            (
                Event::OfflineSyncInterrupted(
                    OfflineSyncInterrupted::builder()
                        .total(10)
                        .delivered(4)
                        .build(),
                ),
                EventoMotor::SincronizacaoOfflineInterrompida {
                    total: 10,
                    entregues: 4,
                },
            ),
        ];
        for (evento, esperado) in casos {
            assert_eq!(converter(evento), Some(esperado));
        }
    }

    #[test]
    fn lote_gravado_pelo_gancho_nao_vira_evento() {
        let lote = MessageBatch::builder()
            .messages(Arc::from(vec![recebida("3EB0AAA", texto("oi"))]))
            .origin(BatchOrigin::Live)
            .hook_committed(true)
            .build();

        assert_eq!(converter(Event::Messages(lote)), None);
    }

    #[test]
    fn lote_sem_gancho_vira_mensagens_desembrulhadas() {
        let mut efemera = wa::Message::default();
        efemera.ephemeral_message =
            waproto::protobuf::MessageField::some(embrulho(texto("do canal")));
        let entrada = recebida("3EB0BBB", efemera);
        let esperada = MensagemRecebida {
            mensagem: Arc::new(texto("do canal")),
            info: InfoMensagem {
                origem: OrigemMensagem {
                    chat: Jid::pn("5511988887777"),
                    remetente: Jid::pn("5511988887777"),
                    de_mim: false,
                    grupo: false,
                    remetente_alt: Some(Jid::lid("123456789")),
                    destinatario_alt: None,
                },
                id: "3EB0BBB".to_owned(),
                push_name: "Fulano".to_owned(),
                em: 1_765_000_000,
                offline: false,
                editada: false,
            },
            expiracao_efemera: None,
        };
        let lote = MessageBatch::builder()
            .messages(Arc::from(vec![entrada]))
            .origin(BatchOrigin::Live)
            .build();

        let convertido = converter(Event::Messages(lote));

        let esperadas: Arc<[MensagemRecebida]> = Arc::from(vec![esperada]);
        assert_eq!(convertido, Some(EventoMotor::Mensagens(esperadas)));
    }

    #[test]
    fn recibo_leva_ids_horario_e_o_tipo_que_o_go_usa() {
        let casos = [
            (ReceiptType::Delivered, TipoRecibo::Entregue),
            (ReceiptType::Read, TipoRecibo::Lida),
            (ReceiptType::ReadSelf, TipoRecibo::LidaPorMim),
            (ReceiptType::Played, TipoRecibo::Tocada),
            (ReceiptType::PlayedSelf, TipoRecibo::TocadaPorMim),
            (ReceiptType::Retry, TipoRecibo::Outro),
            (ReceiptType::Sender, TipoRecibo::Outro),
        ];
        for (tipo, esperado) in casos {
            let recibo = Receipt::builder()
                .source(origem_em_grupo())
                .message_ids(vec!["A1".into(), "A2".into()])
                .timestamp(instante(1_765_000_100))
                .r#type(tipo)
                .offline(false)
                .build();

            assert_eq!(
                converter(Event::Receipt(recibo)),
                Some(EventoMotor::Recibo(Recibo {
                    origem: origem_em_grupo_no_contrato(),
                    ids: vec!["A1".to_owned(), "A2".to_owned()],
                    em: 1_765_000_100,
                    tipo: esperado,
                }))
            );
        }
    }

    #[test]
    fn presencas_viram_presenca_de_conversa_e_de_contato() {
        let casos = [
            (ChatActivity::Typing, EstadoConversa::Digitando),
            (ChatActivity::RecordingAudio, EstadoConversa::GravandoAudio),
            (ChatActivity::Idle, EstadoConversa::Pausado),
        ];
        for (atividade, estado) in casos {
            let evento = Event::ChatPresence(
                ChatPresenceUpdate::builder()
                    .source(origem_em_grupo())
                    .state(atividade)
                    .build(),
            );
            assert_eq!(
                converter(evento),
                Some(EventoMotor::PresencaConversa(PresencaConversa {
                    origem: origem_em_grupo_no_contrato(),
                    estado,
                }))
            );
        }

        let online = PresenceUpdate::builder()
            .from(Jid::pn("5511900000001"))
            .status(PresenceStatus::Available)
            .build();
        let visto = PresenceUpdate::builder()
            .from(Jid::pn("5511900000001"))
            .status(PresenceStatus::Unavailable)
            .last_seen(instante(1_765_000_200))
            .build();
        assert_eq!(
            converter(Event::Presence(online)),
            Some(EventoMotor::PresencaContato(PresencaContato {
                jid: Jid::pn("5511900000001"),
                online: true,
                visto_em: None,
            }))
        );
        assert_eq!(
            converter(Event::Presence(visto)),
            Some(EventoMotor::PresencaContato(PresencaContato {
                jid: Jid::pn("5511900000001"),
                online: false,
                visto_em: Some(1_765_000_200),
            }))
        );
    }

    #[test]
    fn foto_alterada_leva_autor_e_id() {
        let evento = Event::PictureUpdate(
            PictureUpdate::builder()
                .jid(grupo())
                .author(Jid::lid("111"))
                .timestamp(instante(1_765_000_300))
                .removed(false)
                .picture_id("998877".to_owned())
                .build(),
        );

        assert_eq!(
            converter(evento),
            Some(EventoMotor::FotoAlterada(FotoAlterada {
                jid: grupo(),
                autor: Some(Jid::lid("111")),
                removida: false,
                id: Some("998877".to_owned()),
            }))
        );
    }

    #[test]
    fn notificacao_de_grupo_vira_uma_mudanca_por_acao() {
        let membro = GroupParticipantInfo::builder()
            .jid(Jid::lid("222"))
            .phone_number(Jid::pn("5511900000002"))
            .build();
        let entraram = vec![MembroNotificado {
            jid: Jid::lid("222"),
            telefone: Some(Jid::pn("5511900000002")),
        }];
        let casos = [
            (
                GroupNotificationAction::add()
                    .participants(vec![membro.clone()])
                    .reason("invite".to_owned())
                    .build(),
                AcaoGrupo::Entraram(entraram.clone()),
            ),
            (
                GroupNotificationAction::remove()
                    .participants(vec![membro.clone()])
                    .build(),
                AcaoGrupo::Sairam(entraram.clone()),
            ),
            (
                GroupNotificationAction::promote()
                    .participants(vec![membro.clone()])
                    .build(),
                AcaoGrupo::Promovidos(entraram.clone()),
            ),
            (
                GroupNotificationAction::demote()
                    .participants(vec![membro])
                    .build(),
                AcaoGrupo::Rebaixados(entraram),
            ),
            (
                GroupNotificationAction::create()
                    .raw(NodeBuilder::new("create").build())
                    .build(),
                AcaoGrupo::Criado,
            ),
            (
                GroupNotificationAction::subject()
                    .subject("RPG de sábado".to_owned())
                    .build(),
                AcaoGrupo::Nome("RPG de sábado".to_owned()),
            ),
            (
                GroupNotificationAction::description()
                    .id("D1".to_owned())
                    .description("regras".to_owned())
                    .build(),
                AcaoGrupo::Descricao(Some("regras".to_owned())),
            ),
            (
                GroupNotificationAction::description()
                    .id("D2".to_owned())
                    .build(),
                AcaoGrupo::Descricao(None),
            ),
            (
                GroupNotificationAction::Announce,
                AcaoGrupo::SoAdminsEnviam(true),
            ),
            (
                GroupNotificationAction::NotAnnounce,
                AcaoGrupo::SoAdminsEnviam(false),
            ),
            (
                GroupNotificationAction::locked().build(),
                AcaoGrupo::SoAdminsEditam(true),
            ),
            (
                GroupNotificationAction::Unlocked,
                AcaoGrupo::SoAdminsEditam(false),
            ),
            (
                GroupNotificationAction::ephemeral()
                    .expiration(604_800)
                    .build(),
                AcaoGrupo::Temporizador(604_800),
            ),
            (
                GroupNotificationAction::ephemeral().expiration(0).build(),
                AcaoGrupo::Temporizador(0),
            ),
            (
                GroupNotificationAction::membership_approval_mode()
                    .enabled(true)
                    .build(),
                AcaoGrupo::AprovacaoEntrada(true),
            ),
            (
                GroupNotificationAction::invite()
                    .code("AbCdEf".to_owned())
                    .build(),
                AcaoGrupo::Outra("invite".to_owned()),
            ),
        ];
        for (acao, esperada) in casos {
            let evento = Event::GroupUpdate(
                GroupUpdate::builder()
                    .group_jid(grupo())
                    .participant(Jid::lid("111"))
                    .timestamp(instante(1_765_000_400))
                    .is_lid_addressing_mode(true)
                    .action(Box::new(acao))
                    .build(),
            );
            assert_eq!(
                converter(evento),
                Some(EventoMotor::Grupo(MudancaGrupo {
                    grupo: grupo(),
                    autor: Some(Jid::lid("111")),
                    em: 1_765_000_400,
                    acao: esperada,
                }))
            );
        }
    }

    #[test]
    fn mutacoes_de_conversa_levam_o_horario_da_mutacao_e_a_sincronizacao_completa() {
        let contato = Jid::pn("5511900000001");
        let mut arquivar = wa::sync_action_value::ArchiveChatAction::default();
        arquivar.archived = Some(true);
        let mut fixar = wa::sync_action_value::PinAction::default();
        fixar.pinned = Some(true);
        let mut silenciar = wa::sync_action_value::MuteAction::default();
        silenciar.muted = Some(true);
        let mut lida = wa::sync_action_value::MarkChatAsReadAction::default();
        lida.read = Some(true);
        let mut agenda = wa::sync_action_value::ContactAction::default();
        agenda.full_name = Some("Fulano de Tal".to_owned());

        let arquivada = Event::ArchiveUpdate(
            ArchiveUpdate::builder()
                .jid(contato.clone())
                .timestamp(instante(1_765_000_500))
                .action_timestamp(instante(1_765_000_490))
                .action(Box::new(arquivar.clone()))
                .from_full_sync(true)
                .build(),
        );
        let fixada = Event::PinUpdate(
            PinUpdate::builder()
                .jid(contato.clone())
                .timestamp(instante(1_765_000_500))
                .action(Box::new(fixar.clone()))
                .from_full_sync(false)
                .build(),
        );
        let silenciada = Event::MuteUpdate(
            MuteUpdate::builder()
                .jid(contato.clone())
                .timestamp(instante(1_765_000_500))
                .action_timestamp(instante(1_765_000_491))
                .action(Box::new(silenciar.clone()))
                .from_full_sync(false)
                .build(),
        );
        let marcada = Event::MarkChatAsReadUpdate(
            MarkChatAsReadUpdate::builder()
                .jid(contato.clone())
                .timestamp(instante(1_765_000_500))
                .action_timestamp(instante(1_765_000_492))
                .action(Box::new(lida.clone()))
                .from_full_sync(false)
                .build(),
        );
        let salvo = Event::ContactUpdate(
            ContactUpdate::builder()
                .jid(contato.clone())
                .timestamp(instante(1_765_000_500))
                .action_timestamp(instante(1_765_000_493))
                .action(Box::new(agenda.clone()))
                .from_full_sync(true)
                .build(),
        );

        assert_eq!(
            converter(arquivada),
            Some(EventoMotor::Arquivada(MudancaConversa {
                jid: contato.clone(),
                em: Some(1_765_000_490),
                acao: arquivar,
                de_sincronizacao_completa: true,
            }))
        );
        assert_eq!(
            converter(fixada),
            Some(EventoMotor::Fixada(MudancaConversa {
                jid: contato.clone(),
                em: None,
                acao: fixar,
                de_sincronizacao_completa: false,
            }))
        );
        assert_eq!(
            converter(silenciada),
            Some(EventoMotor::Silenciada(MudancaConversa {
                jid: contato.clone(),
                em: Some(1_765_000_491),
                acao: silenciar,
                de_sincronizacao_completa: false,
            }))
        );
        assert_eq!(
            converter(marcada),
            Some(EventoMotor::LidaNaConversa(MudancaConversa {
                jid: contato.clone(),
                em: Some(1_765_000_492),
                acao: lida,
                de_sincronizacao_completa: false,
            }))
        );
        assert_eq!(
            converter(salvo),
            Some(EventoMotor::Contato(MudancaConversa {
                jid: contato,
                em: Some(1_765_000_493),
                acao: agenda,
                de_sincronizacao_completa: true,
            }))
        );
    }

    #[test]
    fn mutacoes_de_mensagem_e_limpezas_levam_a_sincronizacao_completa() {
        let mut estrela = wa::sync_action_value::StarAction::default();
        estrela.starred = Some(true);
        let apagar = wa::sync_action_value::DeleteMessageForMeAction::default();
        let mut limpar = wa::sync_action_value::ClearChatAction::default();
        limpar.message_range = waproto::protobuf::MessageField::some({
            let mut intervalo = wa::sync_action_value::SyncActionMessageRange::default();
            intervalo.last_message_timestamp = Some(1_765_000_000);
            intervalo
        });
        let mut apagar_conversa = wa::sync_action_value::DeleteChatAction::default();
        apagar_conversa.message_range = limpar.message_range.clone();

        let estrelada = Event::StarUpdate(
            StarUpdate::builder()
                .chat_jid(grupo())
                .participant_jid(Jid::lid("111"))
                .message_id("M1".to_owned())
                .from_me(false)
                .timestamp(instante(1_765_000_600))
                .action_timestamp(instante(1_765_000_590))
                .action(Box::new(estrela.clone()))
                .from_full_sync(true)
                .build(),
        );
        let apagada = Event::DeleteMessageForMeUpdate(
            DeleteMessageForMeUpdate::builder()
                .chat_jid(grupo())
                .message_id("M2".to_owned())
                .from_me(true)
                .timestamp(instante(1_765_000_600))
                .action(Box::new(apagar.clone()))
                .from_full_sync(true)
                .build(),
        );
        let limpa = Event::ClearChatUpdate(
            ClearChatUpdate::builder()
                .jid(grupo())
                .delete_starred(false)
                .delete_media(true)
                .timestamp(instante(1_765_000_600))
                .action_timestamp(instante(1_765_000_591))
                .action(Box::new(limpar.clone()))
                .from_full_sync(true)
                .build(),
        );
        let conversa_apagada = Event::DeleteChatUpdate(
            DeleteChatUpdate::builder()
                .jid(grupo())
                .delete_media(false)
                .timestamp(instante(1_765_000_600))
                .action(Box::new(apagar_conversa.clone()))
                .from_full_sync(false)
                .build(),
        );

        assert_eq!(
            converter(estrelada),
            Some(EventoMotor::Estrela(MudancaMensagem {
                chat: grupo(),
                participante: Some(Jid::lid("111")),
                id: "M1".to_owned(),
                de_mim: false,
                em: Some(1_765_000_590),
                acao: estrela,
                de_sincronizacao_completa: true,
            }))
        );
        assert_eq!(
            converter(apagada),
            Some(EventoMotor::ApagadaParaMim(MudancaMensagem {
                chat: grupo(),
                participante: None,
                id: "M2".to_owned(),
                de_mim: true,
                em: None,
                acao: apagar,
                de_sincronizacao_completa: true,
            }))
        );
        assert_eq!(
            converter(limpa),
            Some(EventoMotor::ConversaLimpa(ConversaLimpa {
                jid: grupo(),
                apagar_estreladas: false,
                apagar_midia: true,
                em: Some(1_765_000_591),
                acao: limpar,
                de_sincronizacao_completa: true,
            }))
        );
        assert_eq!(
            converter(conversa_apagada),
            Some(EventoMotor::ConversaApagada(ConversaApagada {
                jid: grupo(),
                apagar_midia: false,
                em: None,
                acao: apagar_conversa,
                de_sincronizacao_completa: false,
            }))
        );
    }

    #[test]
    fn favoritas_e_configuracao_de_arquivadas_viram_as_variantes_proprias() {
        let mut favoritas = wa::sync_action_value::FavoritesAction::default();
        favoritas.favorites = vec![{
            let mut favorita = wa::sync_action_value::favorites_action::Favorite::default();
            favorita.id = Some("5511900000001@s.whatsapp.net".to_owned());
            favorita
        }];
        let mut configuracao = wa::sync_action_value::UnarchiveChatsSetting::default();
        configuracao.unarchive_chats = Some(true);

        let favoritas_evento = Event::FavoritesUpdate(
            FavoritesUpdate::builder()
                .timestamp(instante(1_765_000_700))
                .action(Box::new(favoritas.clone()))
                .from_full_sync(false)
                .build(),
        );
        let arquivadas = Event::UnarchiveChatsSettingUpdate(
            UnarchiveChatsSettingUpdate::builder()
                .unarchive_chats(true)
                .timestamp(instante(1_765_000_700))
                .action(Box::new(configuracao))
                .from_full_sync(true)
                .build(),
        );

        assert_eq!(
            converter(favoritas_evento),
            Some(EventoMotor::Favoritas {
                acao: favoritas,
                de_sincronizacao_completa: false,
            })
        );
        assert_eq!(
            converter(arquivadas),
            Some(EventoMotor::ConfiguracaoArquivadas {
                desarquivar_ao_receber: true,
                de_sincronizacao_completa: true,
            })
        );
    }

    #[test]
    fn falha_da_sincronizacao_do_app_state_vira_relatorio() {
        let evento = Event::AppStateSyncFailed(
            AppStateSyncFailed::builder()
                .fatal(vec!["regular".to_owned()])
                .retryable(vec!["regular_low".to_owned(), "nova".to_owned()])
                .skipped(vec!["critical_block".to_owned()])
                .connected(true)
                .build(),
        );

        assert_eq!(
            converter(evento),
            Some(EventoMotor::SincronizacaoAppStateFalhou {
                relatorio: RelatorioSincronizacao {
                    sincronizadas: Vec::new(),
                    fatais: vec![ColecaoAppState::Regular],
                    repetiveis: vec![
                        ColecaoAppState::RegularBaixa,
                        ColecaoAppState::Outra("nova".to_owned()),
                    ],
                    puladas: vec![ColecaoAppState::CriticaBloqueio],
                },
                conectado: true,
            })
        );
    }

    #[test]
    fn pareamento_vira_conclusao_ou_falha() {
        let sucesso = Event::PairSuccess(
            PairSuccess::builder()
                .id(Jid::pn_device("5511900000009", 3))
                .lid(Jid::lid_device("999", 3))
                .business_name(String::new())
                .platform("chrome".to_owned())
                .build(),
        );
        let recusa = Event::PairError(
            PairError::builder()
                .id(Jid::pn("5511900000009"))
                .lid(Jid::lid("999"))
                .business_name(String::new())
                .platform("chrome".to_owned())
                .error("chave inválida".to_owned())
                .build(),
        );
        let codigo_recusado = Event::PairingCodeError(
            PairingCodeError::builder()
                .error("bad-request".to_owned())
                .build(),
        );

        assert_eq!(
            converter(sucesso),
            Some(EventoMotor::PareamentoConcluido {
                jid: Jid::pn_device("5511900000009", 3),
                lid: Jid::lid_device("999", 3),
            })
        );
        assert_eq!(
            converter(recusa),
            Some(EventoMotor::PareamentoFalhou {
                motivo: "chave inválida".to_owned(),
            })
        );
        assert_eq!(
            converter(codigo_recusado),
            Some(EventoMotor::PareamentoFalhou {
                motivo: "bad-request".to_owned(),
            })
        );
    }

    #[test]
    fn qr_code_e_fim_da_rodada_chegam_ao_servico() {
        let qr = Event::PairingQrCode(
            PairingQrCode::builder()
                .code("2@abc,def".to_owned())
                .timeout(std::time::Duration::from_secs(60))
                .build(),
        );
        let fim = Event::PairingQrCodesExhausted(
            PairingQrCodesExhausted::builder()
                .disconnected(true)
                .build(),
        );
        let vencido =
            Event::PairingCodeRefresh(PairingCodeRefresh::builder().force_manual(false).build());

        assert_eq!(
            converter(qr),
            Some(EventoMotor::QrPareamento {
                codigo: "2@abc,def".to_owned(),
            })
        );
        assert_eq!(converter(fim), Some(EventoMotor::QrPareamentoEsgotado));
        assert_eq!(
            converter(vencido),
            Some(EventoMotor::CodigoPareamentoVencido)
        );
    }

    #[test]
    fn eventos_que_o_servico_nao_usa_sao_descartados() {
        let descartados = [
            Event::QrScannedWithoutMultidevice(QrScannedWithoutMultidevice::builder().build()),
            Event::SelfPushNameUpdated(
                SelfPushNameUpdated::builder()
                    .from_server(true)
                    .old_name("antigo".to_owned())
                    .new_name("novo".to_owned())
                    .build(),
            ),
        ];
        for evento in descartados {
            assert_eq!(converter(evento), None);
        }
    }

    #[test]
    fn origem_do_recibo_e_a_da_mensagem() {
        assert_eq!(
            converter_origem(&origem_em_grupo()),
            origem_em_grupo_no_contrato()
        );
    }

    #[test]
    fn lote_de_historico_vira_historico_com_a_identidade_e_o_pedido() {
        let mut chave = wa::MessageKey::default();
        chave.id = Some("H1".to_owned());
        chave.from_me = Some(true);
        let mut web = wa::WebMessageInfo::default();
        web.key = MessageField::some(chave);
        web.message = MessageField::some(texto("de mim"));
        web.message_timestamp = Some(1_765_000_000);
        let mut item = wa::HistorySyncMsg::default();
        item.message = MessageField::some(web);
        let mut conversa = wa::Conversation::default();
        conversa.id = "5511988887777@s.whatsapp.net".to_owned();
        conversa.messages = vec![item];
        let mut sync = wa::HistorySync::default();
        sync.sync_type = wa::history_sync::HistorySyncType::ON_DEMAND;
        sync.conversations = vec![conversa];
        let evento = Event::HistorySync(Box::new(lote_historico(&sync, Some("PEDIDO-9"))));
        let leituras = Cell::new(0);
        let identidade = || {
            leituras.set(leituras.get() + 1);
            Identidade {
                telefone: Some(Jid::pn_device("5511900000009", 7)),
                lid: Some(Jid::lid_device("999", 7)),
            }
        };

        let convertido = converter_evento(&evento, &identidade);

        assert_eq!(leituras.get(), 1);
        assert_eq!(
            convertido,
            Some(EventoMotor::Historico(Box::new(LoteHistorico {
                tipo: wa::history_sync::HistorySyncType::ON_DEMAND,
                id_pedido: Some("PEDIDO-9".to_owned()),
                conversas: vec![ConversaHistorico {
                    jid: Jid::pn("5511988887777"),
                    nome: None,
                    nome_exibicao: None,
                    nao_lidas: None,
                    mensagens: vec![MensagemHistorico {
                        mensagem: MensagemRecebida {
                            mensagem: Arc::new(texto("de mim")),
                            info: InfoMensagem {
                                origem: OrigemMensagem {
                                    chat: Jid::pn("5511988887777"),
                                    remetente: Jid::pn("5511900000009"),
                                    de_mim: true,
                                    grupo: false,
                                    remetente_alt: None,
                                    destinatario_alt: None,
                                },
                                id: "H1".to_owned(),
                                push_name: String::new(),
                                em: 1_765_000_000,
                                offline: false,
                                editada: false,
                            },
                            expiracao_efemera: None,
                        },
                        estrelada: false,
                        votos: Vec::new(),
                    }],
                }],
                nomes: Vec::new(),
                pares_lid: Vec::new(),
            })))
        );
    }

    #[test]
    fn identidade_so_e_lida_no_lote_de_historico() {
        let leituras = Cell::new(0);
        let identidade = || {
            leituras.set(leituras.get() + 1);
            Identidade::default()
        };

        let convertido =
            converter_evento(&Event::Connected(Connected::builder().build()), &identidade);

        assert_eq!(convertido, Some(EventoMotor::Conectado));
        assert_eq!(leituras.get(), 0);
    }
}
