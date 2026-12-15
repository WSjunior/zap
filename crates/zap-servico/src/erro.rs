//! Erro das operações do serviço.

use thiserror::Error;

use zap_historico::ErroHistorico;

/// Falha de uma operação do serviço.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum ErroServico {
    /// O histórico recusou a leitura ou a gravação.
    #[error(transparent)]
    Historico(#[from] ErroHistorico),
    /// A tarefa do histórico foi cancelada porque o runtime está encerrando.
    #[error("o acesso ao histórico foi cancelado com o serviço encerrando")]
    Cancelada,
}

impl ErroServico {
    /// Se outra tentativa pode dar certo: o histórico com falha transitória
    /// ([`ErroHistorico::transitorio`]) ou o runtime encerrando.
    pub(crate) fn transitorio(&self) -> bool {
        match self {
            Self::Cancelada => true,
            Self::Historico(erro) => erro.transitorio(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancelada_e_transitoria_e_o_historico_decide_o_resto() {
        assert!(ErroServico::Cancelada.transitorio());
        assert!(
            ErroServico::Historico(ErroHistorico::Io(std::io::Error::other("disco"))).transitorio()
        );
        assert!(!ErroServico::Historico(ErroHistorico::NaoEncontrado).transitorio());
    }
}
