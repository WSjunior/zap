//! Automação de uma conta e o estado da fila do agente que o `GET /automacao` devolve junto
//! numa conta de agente.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Configuração da automação de uma conta: corpo de `POST /automacao`.
///
/// Quem pode pedir ao agente não fica aqui, e sim no `conta.toml` da conta de agente. Os campos
/// `hermes` e `autorizados` que o banco antigo ainda guarda são ignorados na leitura.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Automacao {
    pub silenciar_arquivar: bool,
    pub permitidas: Vec<String>,
}

/// `GET /automacao` do socket.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EstadoAutomacao {
    pub config: Automacao,
    /// `null` quando a conta não é de agente.
    pub estado: Option<EstadoAgente>,
}

/// Estado da fila do agente.
///
/// As contagens por estado das entradas (`pendente`, `concluida`, `falha`...) ficam no
/// mesmo nível dos demais campos; o conjunto de estados é o que houver no banco.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EstadoAgente {
    pub respostas_incertas: i64,
    pub ocorrencias: Vec<OcorrenciaAgente>,
    /// Quando o agente deu sinal por último (segundos Unix em texto).
    pub agente_visto: String,
    /// O último erro que o agente informou.
    pub agente_erro: String,
    /// O nome que o agente informou no `POST /agente/iniciar`; vazio antes do primeiro.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub agente_nome: String,
    pub automacao_erro: String,
    /// Entradas da fila por estado.
    #[serde(flatten)]
    pub contagens: BTreeMap<String, i64>,
}

/// Pedido ou resposta do agente com falha ou resultado incerto.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OcorrenciaAgente {
    /// "Pedido" ou "Resposta".
    pub origem: String,
    pub identidade: String,
    pub destino: String,
    pub descricao: String,
    pub erro: String,
    pub em: i64,
    /// O estado gravado do item: `falha` ou `incerto`.
    pub estado: String,
}
