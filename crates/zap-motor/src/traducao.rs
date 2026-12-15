//! Os erros tipados de cada fachada da whatsapp-rust no vocabulário do contrato ([`ErroMotor`]).
//!
//! O serviço decide a resposta HTTP e a nova tentativa olhando só a variante, então cada função
//! separa os casos: sem conexão ([`ErroMotor::Desconectado`]), sem sessão
//! ([`ErroMotor::SemSessao`]), prazo ([`ErroMotor::PrazoEsgotado`]), recusa do servidor com o
//! código ([`ErroMotor::Servidor`]), pedido recusado antes da rede
//! ([`ErroMotor::PedidoInvalido`]) e referência de mensagem inválida
//! ([`ErroMotor::ReferenciaInvalida`]). O resto fica como [`ErroMotor::Motor`], com o texto da
//! biblioteca.

use whatsapp_rust::client::CallError;
use whatsapp_rust::client::ClientError;
use whatsapp_rust::download::ClientDownloadError;
use whatsapp_rust::upload::ClientUploadError;
use whatsapp_rust::wacore::protocol::StringLengthError;
use whatsapp_rust::{
    AppStateError, BlockingError, ChatStateError, ContactError, ErrorChainExt, GroupError, IqError,
    MediaReuploadError, MessageRefError, NewsletterError, PdoError, PollError, PresenceError,
    ProfileError, ReceiptError, SendError,
};

use zap_motor_contrato::ErroMotor;

/// Referência de mensagem recusada pela biblioteca, com os textos do contrato
/// ([`zap_motor_contrato::RefMensagem::nova`] já confere as mesmas regras).
pub(crate) fn erro_referencia(erro: MessageRefError) -> ErroMotor {
    let motivo = match erro {
        MessageRefError::EmptyMessageId | MessageRefError::EmptyStanzaId => "ID da mensagem vazio",
        MessageRefError::ExpectedChat => "canal não usa referência de conversa",
        MessageRefError::ExpectedNewsletter => "a referência exige um canal",
        MessageRefError::MissingSender => "falta o remetente da mensagem em grupo",
        MessageRefError::NotFromMe => "a mensagem não foi enviada por esta conta",
        MessageRefError::ExpectedIncoming => "o recibo exige uma mensagem recebida",
        MessageRefError::UnsupportedOrigin => "a operação não vale para esta mensagem",
        MessageRefError::MissingMessageId | MessageRefError::MissingServerMessageId => {
            "a mensagem do canal não tem ID"
        }
        _ => "referência recusada pelo motor",
    };
    ErroMotor::ReferenciaInvalida(motivo)
}

/// Erro de um pedido ao servidor (IQ).
pub(crate) fn erro_iq(erro: IqError) -> ErroMotor {
    match erro {
        IqError::Timeout => ErroMotor::PrazoEsgotado,
        IqError::NotConnected
        | IqError::Disconnected(_)
        | IqError::Socket(_)
        | IqError::InternalChannelClosed => ErroMotor::Desconectado,
        IqError::ServerError { code, text, .. } => ErroMotor::Servidor {
            codigo: code,
            texto: text,
        },
        IqError::ClientState(estado) => estado_do_cliente(&estado),
        outro => ErroMotor::Motor(outro.to_string()),
    }
}

/// Erro comum das operações de rede ([`ClientError`]).
pub(crate) fn erro_cliente(erro: ClientError) -> ErroMotor {
    match erro {
        ClientError::Iq(erro) => erro_iq(erro),
        outro => estado_do_cliente(&outro),
    }
}

/// Texto do `SendInternalError::ConnectionChangedDuringGroupPrepare`
/// (`vendor/whatsapp-rust/src/send/mod.rs:146-147`): a conexão trocou enquanto o envio ao grupo
/// era preparado. O tipo é privado da biblioteca e chega embrulhado em `SendError::Internal`, que
/// repassa o texto dele; o texto é o único sinal público.
const CONEXAO_TROCADA_NO_GRUPO: &str = "connection changed while preparing group message";

/// Erro de envio de mensagem.
pub(crate) fn erro_envio(erro: SendError) -> ErroMotor {
    match erro {
        SendError::MessageRef(erro) => erro_referencia(erro),
        SendError::Client(erro) => erro_cliente(erro),
        SendError::NotLoggedIn => ErroMotor::SemSessao,
        SendError::Iq(erro) => erro_iq(erro),
        SendError::InvalidRequest(motivo) => ErroMotor::PedidoInvalido(motivo),
        SendError::InvalidSecret(erro) => ErroMotor::PedidoInvalido(erro.to_string()),
        SendError::Internal(causa) if causa.to_string() == CONEXAO_TROCADA_NO_GRUPO => {
            ErroMotor::Desconectado
        }
        outro if outro.is_transport_unavailable() => ErroMotor::Desconectado,
        outro => ErroMotor::Motor(outro.to_string()),
    }
}

/// Erro de envio, sabendo se o cliente continuava conectado logo depois da falha: falha sem
/// tipo com o cliente já desconectado é a conexão que caiu no meio do envio
/// ([`ErroMotor::Desconectado`]). O serviço não repete: o pedido pode ter saído antes da queda.
pub(crate) fn erro_envio_com_conexao(erro: SendError, conectado: bool) -> ErroMotor {
    match erro_envio(erro) {
        ErroMotor::Motor(_) if !conectado => ErroMotor::Desconectado,
        outro => outro,
    }
}

/// Erro das ações de app state: o pedido não chegou ao servidor, ou o servidor não respondeu a
/// tempo (a falha de IQ chega dentro do `Internal`).
pub(crate) fn erro_app_state(erro: AppStateError) -> ErroMotor {
    match erro {
        AppStateError::InvalidRequest(motivo) => ErroMotor::PedidoInvalido(motivo),
        AppStateError::NotConnected | AppStateError::StaleConnection => ErroMotor::Desconectado,
        outro if outro.is_timeout() => ErroMotor::PrazoEsgotado,
        outro => ErroMotor::Motor(outro.to_string()),
    }
}

/// Erro da administração de grupos.
pub(crate) fn erro_grupo(erro: GroupError) -> ErroMotor {
    match erro {
        GroupError::Iq(erro) => erro_iq(erro),
        GroupError::InvalidRequest(motivo) => ErroMotor::PedidoInvalido(motivo),
        GroupError::EmptyPicture => ErroMotor::PedidoInvalido(GroupError::EmptyPicture.to_string()),
        // A biblioteca confere a versão da descrição antes da rede; o conflito sai como o 409
        // que o servidor daria.
        GroupError::DescriptionConflict => ErroMotor::Servidor {
            codigo: 409,
            texto: GroupError::DescriptionConflict.to_string(),
        },
        outro => ErroMotor::Motor(outro.to_string()),
    }
}

/// Erro da consulta ou da entrada por link de convite: 410 é convite revogado e 406 convite
/// inválido (ver [`ErroMotor::de_recusa_convite`]); código malformado, que a biblioteca recusa
/// antes da rede, também é convite inválido.
pub(crate) fn erro_convite(erro: GroupError) -> ErroMotor {
    match erro {
        GroupError::Iq(IqError::ServerError { code, text, .. }) => {
            ErroMotor::de_recusa_convite(code, text)
        }
        GroupError::InvalidRequest(_) => ErroMotor::ConviteInvalido,
        outro => erro_grupo(outro),
    }
}

/// Erro das consultas de contato (usuários, números, foto).
pub(crate) fn erro_contato(erro: ContactError) -> ErroMotor {
    match erro {
        ContactError::Iq(erro) => erro_iq(erro),
        ContactError::InvalidJid(motivo) => ErroMotor::PedidoInvalido(motivo),
        outro => ErroMotor::Motor(outro.to_string()),
    }
}

/// Erro das ações sobre o perfil da conta (nome, recado, foto).
pub(crate) fn erro_perfil(erro: ProfileError) -> ErroMotor {
    match erro {
        ProfileError::Iq(erro) => erro_iq(erro),
        ProfileError::Client(erro) => erro_cliente(erro),
        ProfileError::InvalidArgument(motivo) => ErroMotor::PedidoInvalido(motivo),
        ProfileError::EmptyPicture => {
            ErroMotor::PedidoInvalido(ProfileError::EmptyPicture.to_string())
        }
        outro => ErroMotor::Motor(outro.to_string()),
    }
}

/// Erro da presença global: sem nome de exibição o servidor não aceita a presença.
pub(crate) fn erro_presenca(erro: PresenceError) -> ErroMotor {
    match erro {
        PresenceError::PushNameEmpty => ErroMotor::PedidoInvalido(
            "a conta ainda não tem nome de exibição para mandar presença".to_owned(),
        ),
        PresenceError::Client(erro) => erro_cliente(erro),
        outro => ErroMotor::Motor(outro.to_string()),
    }
}

/// Erro do aviso de digitando ou gravando.
pub(crate) fn erro_estado_conversa(erro: ChatStateError) -> ErroMotor {
    match erro {
        ChatStateError::Client(erro) => erro_cliente(erro),
        outro => ErroMotor::Motor(outro.to_string()),
    }
}

/// Erro dos recibos de leitura e reprodução.
pub(crate) fn erro_recibo(erro: ReceiptError) -> ErroMotor {
    match erro {
        ReceiptError::MessageRef(erro) => erro_referencia(erro),
        ReceiptError::Read(erro) | ReceiptError::Played(erro) => erro_cliente(erro),
        outro => ErroMotor::Motor(outro.to_string()),
    }
}

/// Erro da lista de bloqueio.
pub(crate) fn erro_bloqueio(erro: BlockingError) -> ErroMotor {
    match erro {
        BlockingError::Iq(erro) => erro_iq(erro),
        BlockingError::InvalidJid(motivo) => ErroMotor::PedidoInvalido(motivo),
        outro => ErroMotor::Motor(outro.to_string()),
    }
}

/// Erro das consultas de canais.
pub(crate) fn erro_canal(erro: NewsletterError) -> ErroMotor {
    match erro {
        NewsletterError::Iq(erro) => erro_iq(erro),
        NewsletterError::Client(erro) => erro_cliente(erro),
        NewsletterError::Send(erro) => erro_envio(erro),
        NewsletterError::InvalidRequest(motivo) => ErroMotor::PedidoInvalido(motivo),
        outro => ErroMotor::Motor(outro.to_string()),
    }
}

/// Erro do voto em enquete e da decifragem de voto.
pub(crate) fn erro_enquete(erro: PollError) -> ErroMotor {
    match erro {
        PollError::Send(erro) => erro_envio(erro),
        PollError::InvalidPoll(motivo) => ErroMotor::PedidoInvalido(motivo),
        PollError::InvalidSecret(erro) => ErroMotor::PedidoInvalido(erro.to_string()),
        PollError::Reference(erro) => erro_referencia(erro),
        PollError::NotLoggedIn => ErroMotor::SemSessao,
        outro => ErroMotor::Motor(outro.to_string()),
    }
}

/// Erro do pedido de mensagens antigas ao celular.
pub(crate) fn erro_pdo(erro: PdoError) -> ErroMotor {
    match erro {
        PdoError::Client(erro) => erro_cliente(erro),
        PdoError::Send(erro) => erro_envio(erro),
        outro => ErroMotor::Motor(outro.to_string()),
    }
}

/// Erro do download de mídia: a recusa do CDN segue [`ErroMotor::de_recusa_midia`] (403, 404 e
/// 410 são mídia vencida).
pub(crate) fn erro_download(erro: ClientDownloadError) -> ErroMotor {
    match erro {
        ClientDownloadError::ReferenceRejected(_) => match erro.http_status() {
            Some(codigo) => ErroMotor::de_recusa_midia(codigo, erro.to_string()),
            None => ErroMotor::Motor(erro.to_string()),
        },
        ClientDownloadError::MediaSession { source, .. } => erro_iq(source),
        outro if outro.is_timeout() => ErroMotor::PrazoEsgotado,
        outro => ErroMotor::Motor(outro.to_string()),
    }
}

/// Erro do envio de mídia ao CDN: o código HTTP da recusa vira [`ErroMotor::Servidor`], e o
/// prazo sem progresso do cliente HTTP vira [`ErroMotor::PrazoEsgotado`].
pub(crate) fn erro_upload(erro: ClientUploadError) -> ErroMotor {
    match erro {
        ClientUploadError::Session(erro) => erro_iq(erro),
        outro => match outro.http_status() {
            Some(codigo) => ErroMotor::Servidor {
                codigo,
                texto: outro.to_string(),
            },
            None if outro.is_timeout() => ErroMotor::PrazoEsgotado,
            None => ErroMotor::Motor(outro.to_string()),
        },
    }
}

/// Erro do pedido de reenvio de mídia ao celular.
pub(crate) fn erro_reenvio(erro: MediaReuploadError) -> ErroMotor {
    match erro {
        MediaReuploadError::Client(erro) => estado_do_cliente(&erro),
        MediaReuploadError::NotLoggedIn => ErroMotor::SemSessao,
        MediaReuploadError::Timeout { .. } => ErroMotor::PrazoEsgotado,
        MediaReuploadError::ClientUnavailable => ErroMotor::Desconectado,
        MediaReuploadError::Rejected {
            code: Some(codigo), ..
        } => ErroMotor::Servidor {
            codigo,
            texto: "o servidor recusou o pedido de reenvio da mídia".to_owned(),
        },
        outro => ErroMotor::Motor(outro.to_string()),
    }
}

/// Nome ou descrição de grupo maior que o protocolo aceita, recusado antes da rede.
pub(crate) fn texto_invalido(erro: StringLengthError) -> ErroMotor {
    ErroMotor::PedidoInvalido(erro.to_string())
}

/// As classes de [`ClientError`] que o contrato distingue, a partir de uma referência (o erro
/// chega dentro de `Arc` ou de caixa em algumas fachadas).
fn estado_do_cliente(erro: &ClientError) -> ErroMotor {
    match erro {
        ClientError::NotConnected
        | ClientError::Socket(_)
        | ClientError::StaleConnectionGeneration => ErroMotor::Desconectado,
        ClientError::NotLoggedIn => ErroMotor::SemSessao,
        ClientError::Iq(IqError::Timeout) => ErroMotor::PrazoEsgotado,
        ClientError::Iq(IqError::NotConnected | IqError::Disconnected(_) | IqError::Socket(_)) => {
            ErroMotor::Desconectado
        }
        ClientError::Iq(IqError::ServerError { code, text, .. }) => ErroMotor::Servidor {
            codigo: *code,
            texto: text.clone(),
        },
        outro => ErroMotor::Motor(outro.to_string()),
    }
}

/// Erro de uma chamada de voz: o envio segue o do cliente; o resto (oferta que não é chamada,
/// mídia que não montou) volta como erro do motor, com a mensagem da whatsapp-rust.
pub(crate) fn erro_chamada(erro: CallError) -> ErroMotor {
    match erro {
        CallError::Send(erro) => erro_cliente(erro),
        outro => ErroMotor::Motor(outro.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use whatsapp_rust::client::ClientError;
    use whatsapp_rust::wacore_binary::builder::NodeBuilder;
    use whatsapp_rust::wacore_binary::{OwnedNodeRef, marshal::marshal, util::unpack};
    use whatsapp_rust::{
        AppStateError, ChatStateError, GroupError, IqError, MediaReuploadError, MediaReuploadPhase,
        MessageRefError, PollError, PresenceError, ReceiptError, RejectionStanza, SendError,
    };

    use zap_motor_contrato::ErroMotor;

    use super::{
        erro_app_state, erro_cliente, erro_convite, erro_enquete, erro_envio,
        erro_envio_com_conexao, erro_estado_conversa, erro_grupo, erro_iq, erro_presenca,
        erro_recibo, erro_reenvio, erro_referencia,
    };

    /// Falha interna do envio com o texto dado, como o `SendError::Internal` que a biblioteca
    /// monta com um erro privado dela.
    fn falha_interna(texto: &str) -> SendError {
        SendError::Internal(Box::new(std::io::Error::other(texto.to_owned())))
    }

    /// A recusa do servidor a um IQ, como a whatsapp-rust a devolve (`IqError::ServerError`).
    fn recusa(codigo: u16, texto: &str) -> IqError {
        let no = NodeBuilder::new("iq").attr("type", "error").build();
        let bytes = unpack(&marshal(&no).expect("nó serializado"))
            .expect("nó sem compressão")
            .into_owned();
        IqError::ServerError {
            code: codigo,
            text: texto.to_owned(),
            error_type: None,
            backoff: None,
            response: RejectionStanza::from(Arc::new(OwnedNodeRef::new(bytes).expect("nó"))),
        }
    }

    #[test]
    fn falha_de_iq_separa_prazo_conexao_e_recusa_do_servidor() {
        assert_eq!(erro_iq(IqError::Timeout), ErroMotor::PrazoEsgotado);
        assert_eq!(erro_iq(IqError::NotConnected), ErroMotor::Desconectado);
        assert_eq!(
            erro_iq(IqError::InternalChannelClosed),
            ErroMotor::Desconectado
        );
        assert_eq!(
            erro_iq(recusa(429, "rate-overlimit")),
            ErroMotor::Servidor {
                codigo: 429,
                texto: "rate-overlimit".to_owned()
            }
        );
    }

    #[test]
    fn cliente_sem_login_e_sem_sessao_e_sem_socket_e_desconectado() {
        assert_eq!(erro_cliente(ClientError::NotLoggedIn), ErroMotor::SemSessao);
        assert_eq!(
            erro_cliente(ClientError::NotConnected),
            ErroMotor::Desconectado
        );
        assert_eq!(
            erro_cliente(ClientError::StaleConnectionGeneration),
            ErroMotor::Desconectado
        );
        assert_eq!(
            erro_cliente(ClientError::Iq(IqError::Timeout)),
            ErroMotor::PrazoEsgotado
        );
    }

    #[test]
    fn envio_separa_sessao_conexao_pedido_e_referencia() {
        assert_eq!(erro_envio(SendError::NotLoggedIn), ErroMotor::SemSessao);
        assert_eq!(
            erro_envio(SendError::Client(ClientError::NotConnected)),
            ErroMotor::Desconectado
        );
        assert_eq!(
            erro_envio(SendError::Iq(IqError::Timeout)),
            ErroMotor::PrazoEsgotado
        );
        assert_eq!(
            erro_envio(SendError::InvalidRequest("canal".to_owned())),
            ErroMotor::PedidoInvalido("canal".to_owned())
        );
        assert_eq!(
            erro_envio(SendError::MessageRef(MessageRefError::NotFromMe)),
            ErroMotor::ReferenciaInvalida("a mensagem não foi enviada por esta conta")
        );
    }

    #[test]
    fn conexao_trocada_no_preparo_do_grupo_e_desconectado() {
        // `SendInternalError::ConnectionChangedDuringGroupPrepare`
        // (vendor/whatsapp-rust/src/send/mod.rs:146-147), que só chega como texto.
        let erro = falha_interna("connection changed while preparing group message");

        assert_eq!(erro_envio(erro), ErroMotor::Desconectado);
    }

    #[test]
    fn falha_interna_com_o_cliente_ja_desconectado_e_desconectado() {
        assert_eq!(
            erro_envio_com_conexao(falha_interna("signal encrypt failed"), false),
            ErroMotor::Desconectado
        );
        assert_eq!(
            erro_envio_com_conexao(falha_interna("signal encrypt failed"), true),
            ErroMotor::Motor("signal encrypt failed".to_owned())
        );
        assert_eq!(
            erro_envio_com_conexao(SendError::NotLoggedIn, false),
            ErroMotor::SemSessao
        );
    }

    #[test]
    fn referencia_recusada_pela_biblioteca_usa_os_textos_do_contrato() {
        assert_eq!(
            erro_referencia(MessageRefError::EmptyMessageId),
            ErroMotor::ReferenciaInvalida("ID da mensagem vazio")
        );
        assert_eq!(
            erro_referencia(MessageRefError::MissingSender),
            ErroMotor::ReferenciaInvalida("falta o remetente da mensagem em grupo")
        );
        assert_eq!(
            erro_referencia(MessageRefError::ExpectedChat),
            ErroMotor::ReferenciaInvalida("canal não usa referência de conversa")
        );
    }

    #[test]
    fn convite_recusado_com_410_e_revogado_e_com_406_e_invalido() {
        assert_eq!(
            erro_convite(GroupError::Iq(recusa(410, "gone"))),
            ErroMotor::ConviteRevogado
        );
        assert_eq!(
            erro_convite(GroupError::Iq(recusa(406, "not-acceptable"))),
            ErroMotor::ConviteInvalido
        );
        assert_eq!(
            erro_convite(GroupError::InvalidRequest(
                "invalid or empty invite code".into()
            )),
            ErroMotor::ConviteInvalido
        );
        assert_eq!(
            erro_convite(GroupError::Iq(IqError::NotConnected)),
            ErroMotor::Desconectado
        );
    }

    #[test]
    fn grupo_sem_permissao_fica_com_o_codigo_do_servidor() {
        assert_eq!(
            erro_grupo(GroupError::Iq(recusa(403, "forbidden"))),
            ErroMotor::Servidor {
                codigo: 403,
                texto: "forbidden".to_owned()
            }
        );
        assert!(matches!(
            erro_grupo(GroupError::DescriptionConflict),
            ErroMotor::Servidor { codigo: 409, .. }
        ));
        assert!(matches!(
            erro_grupo(GroupError::EmptyPicture),
            ErroMotor::PedidoInvalido(_)
        ));
    }

    #[test]
    fn acao_de_app_state_sem_conexao_e_desconectado() {
        assert_eq!(
            erro_app_state(AppStateError::NotConnected),
            ErroMotor::Desconectado
        );
        assert_eq!(
            erro_app_state(AppStateError::StaleConnection),
            ErroMotor::Desconectado
        );
        assert_eq!(
            erro_app_state(AppStateError::InvalidRequest("passado".to_owned())),
            ErroMotor::PedidoInvalido("passado".to_owned())
        );
    }

    #[test]
    fn acao_de_app_state_sem_resposta_do_servidor_e_prazo_esgotado() {
        assert_eq!(
            erro_app_state(AppStateError::Internal(Box::new(IqError::Timeout))),
            ErroMotor::PrazoEsgotado
        );
    }

    #[test]
    fn presenca_sem_nome_de_exibicao_e_pedido_invalido() {
        assert!(matches!(
            erro_presenca(PresenceError::PushNameEmpty),
            ErroMotor::PedidoInvalido(_)
        ));
        assert_eq!(
            erro_presenca(PresenceError::Client(ClientError::NotConnected)),
            ErroMotor::Desconectado
        );
        assert_eq!(
            erro_estado_conversa(ChatStateError::Client(ClientError::NotLoggedIn)),
            ErroMotor::SemSessao
        );
    }

    #[test]
    fn recibo_sem_conexao_e_desconectado() {
        assert_eq!(
            erro_recibo(ReceiptError::Read(ClientError::NotConnected)),
            ErroMotor::Desconectado
        );
        assert_eq!(
            erro_recibo(ReceiptError::MessageRef(MessageRefError::ExpectedIncoming)),
            ErroMotor::ReferenciaInvalida("o recibo exige uma mensagem recebida")
        );
    }

    #[test]
    fn enquete_separa_opcao_inexistente_de_falta_de_sessao() {
        assert_eq!(
            erro_enquete(PollError::InvalidPoll("opção inexistente".to_owned())),
            ErroMotor::PedidoInvalido("opção inexistente".to_owned())
        );
        assert_eq!(erro_enquete(PollError::NotLoggedIn), ErroMotor::SemSessao);
        assert_eq!(
            erro_enquete(PollError::Send(SendError::Client(
                ClientError::NotConnected
            ))),
            ErroMotor::Desconectado
        );
    }

    #[test]
    fn reenvio_sem_resposta_do_celular_e_prazo_esgotado() {
        assert_eq!(
            erro_reenvio(MediaReuploadError::Timeout {
                phase: MediaReuploadPhase::Notification
            }),
            ErroMotor::PrazoEsgotado
        );
        assert_eq!(
            erro_reenvio(MediaReuploadError::NotLoggedIn),
            ErroMotor::SemSessao
        );
        assert_eq!(
            erro_reenvio(MediaReuploadError::Client(Arc::new(
                ClientError::NotConnected
            ))),
            ErroMotor::Desconectado
        );
    }
}
