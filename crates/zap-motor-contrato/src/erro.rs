//! Erros que o motor devolve ao serviço.

/// Falha de uma chamada ao motor.
///
/// O `zap-motor` traduz o erro tipado de cada fachada da whatsapp-rust para uma destas variantes.
/// O serviço decide a resposta HTTP e a nova tentativa olhando só a variante, sem conhecer o motor.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ErroMotor {
    /// Sem conexão com o WhatsApp (`NotConnected` das fachadas), ou a conexão caiu no meio do
    /// pedido. O serviço espera a reconexão e repete o pedido.
    #[error("sem conexão com o WhatsApp")]
    Desconectado,
    /// A conta não tem sessão: nunca pareou ou o aparelho foi desvinculado no celular.
    #[error("sem sessão: rode zap pair")]
    SemSessao,
    /// O servidor não respondeu dentro do prazo do motor.
    #[error("o WhatsApp não respondeu a tempo")]
    PrazoEsgotado,
    /// O CDN recusou a referência da mídia com 403, 404 ou 410. O serviço pede o reenvio ao
    /// celular com [`crate::Motor::reenviar_midia`] e baixa de novo. A classificação fica em
    /// [`ErroMotor::de_recusa_midia`].
    #[error("mídia vencida no servidor do WhatsApp")]
    MidiaVencida,
    /// O celular não tem mais a mídia para reenviar (`MediaRetryResult::NotFound`).
    #[error("o celular não tem mais esta mídia")]
    MidiaIndisponivel,
    /// O contato ou grupo não tem foto (`ProfilePictureLookup::NotFound`).
    #[error("sem foto de perfil")]
    FotoNaoDefinida,
    /// A privacidade do contato esconde a foto (`ProfilePictureLookup::NotAuthorized`).
    #[error("a foto de perfil está escondida pela privacidade do contato")]
    FotoSemPermissao,
    /// Link de convite malformado ou inexistente (resposta 406 do servidor).
    #[error("link de convite inválido")]
    ConviteInvalido,
    /// Link de convite redefinido pelo admin (resposta 410 do servidor).
    #[error("este link de convite foi redefinido e não vale mais")]
    ConviteRevogado,
    /// O número não tem WhatsApp: o servidor não devolveu um `@lid` para ele.
    #[error("este número não tem WhatsApp")]
    NumeroSemWhatsApp,
    /// A referência da mensagem não serve para a operação (ID vazio, remetente faltando em grupo).
    #[error("referência de mensagem inválida: {0}")]
    ReferenciaInvalida(&'static str),
    /// O motor recusou o pedido antes de enviar (`InvalidRequest` das fachadas).
    #[error("pedido recusado pelo motor: {0}")]
    PedidoInvalido(String),
    /// O servidor respondeu com erro a um IQ (`IqError::ServerError`), ou o CDN recusou a mídia
    /// com um código que não é de mídia vencida (ver [`ErroMotor::de_recusa_midia`]).
    #[error("o WhatsApp recusou o pedido: código {codigo} ({texto})")]
    Servidor {
        /// Código numérico do servidor (401, 404, 429...).
        codigo: u16,
        /// Texto do servidor, só para log.
        texto: String,
    },
    /// O WhatsApp recusou a mensagem enviada (nack no `<ack>` do envio, como o 463 ou o 479): ela
    /// não saiu.
    #[error("o WhatsApp recusou a mensagem: código {0}")]
    EnvioRecusado(String),
    /// Qualquer outra falha do motor, com a mensagem dele.
    #[error("falha do motor: {0}")]
    Motor(String),
}

impl ErroMotor {
    /// Classifica a recusa do servidor a um convite de grupo (consulta ou entrada pelo link).
    ///
    /// 410 (gone) é convite revogado e 406 (not acceptable) é convite inválido. Os outros códigos
    /// ficam como [`ErroMotor::Servidor`]. A whatsapp-rust devolve essas recusas como
    /// `IqError::ServerError` dentro do `GroupError::Iq` (`src/features/groups.rs:3675` e `:3708`),
    /// sem classificar.
    pub fn de_recusa_convite(codigo: u16, texto: impl Into<String>) -> Self {
        match codigo {
            410 => Self::ConviteRevogado,
            406 => Self::ConviteInvalido,
            _ => Self::Servidor {
                codigo,
                texto: texto.into(),
            },
        }
    }

    /// Classifica a recusa do CDN a um download (`ClientDownloadError::ReferenceRejected`,
    /// `src/download.rs:335-342`, com o código em `ErrorChainExt::http_status`).
    ///
    /// 403, 404 e 410 são [`ErroMotor::MidiaVencida`]. O 401 não é mídia vencida: é o token da
    /// conexão de mídia, que o próprio motor renova e tenta de novo uma vez
    /// (`should_refresh_route`, `src/download.rs:694-700`, provado pelo teste de
    /// `src/download.rs:2627`). O 401 que chega até aqui sobreviveu à renovação, e o reenvio pelo
    /// celular não o resolve: fica como [`ErroMotor::Servidor`], com os demais códigos.
    pub fn de_recusa_midia(codigo: u16, texto: impl Into<String>) -> Self {
        match codigo {
            403 | 404 | 410 => Self::MidiaVencida,
            _ => Self::Servidor {
                codigo,
                texto: texto.into(),
            },
        }
    }
}

/// Falha do serviço ao gravar um lote de mensagens no histórico.
///
/// Devolvida por [`crate::GravadorDuravel::gravar_lote`]; o motor então segura o ACK e o servidor
/// entrega o lote de novo.
#[derive(Debug, thiserror::Error)]
#[error("falha ao gravar o lote de mensagens: {causa}")]
pub struct ErroGravacao {
    #[source]
    causa: Box<dyn std::error::Error + Send + Sync>,
}

impl ErroGravacao {
    /// Embrulha a causa (erro do banco, transação desfeita).
    pub fn new(causa: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> Self {
        Self {
            causa: causa.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn convite_com_410_vira_revogado() {
        assert_eq!(
            ErroMotor::de_recusa_convite(410, "gone"),
            ErroMotor::ConviteRevogado
        );
    }

    #[test]
    fn convite_com_406_vira_invalido() {
        assert_eq!(
            ErroMotor::de_recusa_convite(406, "not-acceptable"),
            ErroMotor::ConviteInvalido
        );
    }

    #[test]
    fn convite_com_outro_codigo_fica_como_erro_do_servidor() {
        assert_eq!(
            ErroMotor::de_recusa_convite(429, "rate-overlimit"),
            ErroMotor::Servidor {
                codigo: 429,
                texto: "rate-overlimit".to_owned(),
            }
        );
    }

    #[test]
    fn midia_recusada_com_403_404_ou_410_vira_vencida() {
        assert_eq!(
            [403, 404, 410].map(|codigo| ErroMotor::de_recusa_midia(codigo, "recusada")),
            [
                ErroMotor::MidiaVencida,
                ErroMotor::MidiaVencida,
                ErroMotor::MidiaVencida
            ]
        );
    }

    #[test]
    fn midia_recusada_com_401_fica_como_erro_do_servidor() {
        assert_eq!(
            ErroMotor::de_recusa_midia(401, "unauthorized"),
            ErroMotor::Servidor {
                codigo: 401,
                texto: "unauthorized".to_owned(),
            }
        );
    }

    #[test]
    fn erro_de_gravacao_mostra_a_causa() {
        let erro = ErroGravacao::new("database is locked");
        assert_eq!(
            erro.to_string(),
            "falha ao gravar o lote de mensagens: database is locked"
        );
    }
}
