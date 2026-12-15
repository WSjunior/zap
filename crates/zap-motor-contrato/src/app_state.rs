//! Tipos das ações de app state (arquivar, fixar, silenciar...) e da ressincronização.

/// Coleção do app state (o `WAPatchName` da whatsapp-rust, `wacore/appstate/src/schemas.rs:50`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ColecaoAppState {
    /// `critical_block`: nome de exibição, configurações.
    CriticaBloqueio,
    /// `critical_unblock_low`: contatos.
    CriticaDesbloqueioBaixa,
    /// `regular`.
    Regular,
    /// `regular_high`: estrela, apagar para mim, limpar e apagar conversa, favoritas.
    RegularAlta,
    /// `regular_low`: arquivar, fixar, silenciar, lida, configuração de arquivadas.
    RegularBaixa,
    /// Nome que o contrato não conhece, guardado como veio.
    Outra(String),
}

impl ColecaoAppState {
    /// As cinco coleções que existem, na ordem em que a ressincronização completa as percorre.
    pub const TODAS: [Self; 5] = [
        Self::CriticaBloqueio,
        Self::CriticaDesbloqueioBaixa,
        Self::RegularAlta,
        Self::Regular,
        Self::RegularBaixa,
    ];

    /// Nome da coleção no protocolo.
    pub fn nome(&self) -> &str {
        match self {
            Self::CriticaBloqueio => "critical_block",
            Self::CriticaDesbloqueioBaixa => "critical_unblock_low",
            Self::Regular => "regular",
            Self::RegularAlta => "regular_high",
            Self::RegularBaixa => "regular_low",
            Self::Outra(nome) => nome,
        }
    }

    /// Coleção pelo nome do protocolo; nome desconhecido vira [`ColecaoAppState::Outra`].
    ///
    /// O `AppStateSyncFailed` da whatsapp-rust traz as coleções como texto
    /// (`wacore/src/types/events.rs:844-855`).
    pub fn do_nome(nome: &str) -> Self {
        match nome {
            "critical_block" => Self::CriticaBloqueio,
            "critical_unblock_low" => Self::CriticaDesbloqueioBaixa,
            "regular" => Self::Regular,
            "regular_high" => Self::RegularAlta,
            "regular_low" => Self::RegularBaixa,
            outra => Self::Outra(outra.to_owned()),
        }
    }
}

/// Quanto a ressincronização pede ao servidor (`AppStateResyncMode`,
/// `src/features/app_state_resync.rs:14-77`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModoRessincronizacao {
    /// Só os patches depois da versão guardada no motor.
    Incremental,
    /// Descarta o que o motor guardou e refaz a coleção pelo snapshot do servidor. Cada registro
    /// chega como evento com `de_sincronizacao_completa` ligado.
    Completa,
}

/// O que a ressincronização conseguiu, coleção por coleção (`AppStateResyncReport`,
/// `src/features/app_state_resync.rs:87-111`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RelatorioSincronizacao {
    /// Buscadas, aplicadas e gravadas.
    pub sincronizadas: Vec<ColecaoAppState>,
    /// Recusadas pelo servidor (400/404); repetir dá a mesma resposta.
    pub fatais: Vec<ColecaoAppState>,
    /// Não sincronizadas, mas outra tentativa pode dar certo.
    pub repetiveis: Vec<ColecaoAppState>,
    /// Outra sincronização já buscava a coleção.
    pub puladas: Vec<ColecaoAppState>,
}

impl RelatorioSincronizacao {
    /// Se todas as coleções pedidas sincronizaram. O serviço só grava a marca
    /// `appstate_ressincronizado` quando todas dão certo.
    pub fn completo(&self) -> bool {
        self.fatais.is_empty() && self.repetiveis.is_empty() && self.puladas.is_empty()
    }
}

/// Silêncio de uma conversa.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Silencio {
    /// Tira o silêncio (`unmute_chat`).
    Desligado,
    /// Silencia sem prazo (`mute_chat`).
    Sempre,
    /// Silencia até este instante, em segundos Unix (`mute_chat_until`, que recebe
    /// milissegundos).
    Ate(i64),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nome_de_cada_colecao_volta_para_a_mesma_colecao() {
        let nomes: Vec<&str> = ColecaoAppState::TODAS
            .iter()
            .map(ColecaoAppState::nome)
            .collect();
        assert_eq!(
            nomes,
            [
                "critical_block",
                "critical_unblock_low",
                "regular_high",
                "regular",
                "regular_low"
            ]
        );
        for colecao in ColecaoAppState::TODAS {
            assert_eq!(ColecaoAppState::do_nome(colecao.nome()), colecao);
        }
    }

    #[test]
    fn colecao_desconhecida_guarda_o_nome() {
        let colecao = ColecaoAppState::do_nome("nova_colecao");
        assert_eq!(colecao, ColecaoAppState::Outra("nova_colecao".to_owned()));
        assert_eq!(colecao.nome(), "nova_colecao");
    }

    #[test]
    fn relatorio_so_e_completo_sem_colecao_pendente() {
        let tudo_certo = RelatorioSincronizacao {
            sincronizadas: ColecaoAppState::TODAS.to_vec(),
            ..RelatorioSincronizacao::default()
        };
        let com_fatal = RelatorioSincronizacao {
            fatais: vec![ColecaoAppState::Regular],
            ..tudo_certo.clone()
        };
        let com_repetivel = RelatorioSincronizacao {
            repetiveis: vec![ColecaoAppState::RegularBaixa],
            ..tudo_certo.clone()
        };
        let com_pulada = RelatorioSincronizacao {
            puladas: vec![ColecaoAppState::RegularAlta],
            ..tudo_certo.clone()
        };
        assert_eq!(
            [&tudo_certo, &com_fatal, &com_repetivel, &com_pulada]
                .map(RelatorioSincronizacao::completo),
            [true, false, false, false]
        );
    }
}
