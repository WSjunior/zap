//! Envio pelo socket (`POST /enviar`): o pedido, o menu de aprovação do agente, a resposta
//! e as estatísticas de envio (`GET /estatisticas`).

use serde::{Deserialize, Serialize};

use crate::omitir;

/// Corpo de `POST /enviar`.
///
/// O serviço completa `tipo` com `"texto"` e `origem` com `"manual"` quando vêm vazios.
/// Tipos aceitos no socket: `texto`, `enquete`, `imagem`, `video`, `audio` e `documento`; o
/// tipo `aprovacao` só chega pelo `/agente/aprovacoes`, com `menu`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PedidoEnvio {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub menu: Option<MenuAprovacao>,
    pub para: String,
    pub texto: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub mencoes: Vec<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub tipo: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub opcoes: Vec<String>,
    #[serde(skip_serializing_if = "omitir::falso")]
    pub multipla: bool,
    /// `manual`, `aviso` ou `agendamento`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub origem: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub agente: String,
    /// Arquivo de um aviso com mídia, em base64 padrão; o `texto` vira a legenda. Fica em
    /// texto porque o `zap-api` não decodifica: quem recebe o pedido decodifica.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub arquivo: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub mime: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub nome: String,
    /// Chave que faz o envio sair uma vez só (até 200 bytes): repetida com o mesmo pedido, devolve
    /// o primeiro envio em [`RespostaEnvioUnico`]; com outro pedido, o serviço responde 409.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub chave: String,
}

/// Menu de aprovação do agente: 2 a 4 opções.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MenuAprovacao {
    pub titulo: String,
    pub botao: String,
    pub opcoes: Vec<OpcaoAprovacao>,
}

/// Opção do menu de aprovação.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OpcaoAprovacao {
    pub id: String,
    pub titulo: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub descricao: String,
}

/// Resposta de envio: `POST /enviar` e os envios do agente.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RespostaEnvio {
    pub id: String,
    /// Horário do envio em RFC 3339 com o fuso de São Paulo.
    pub em: String,
}

/// Resposta de `POST /enviar` com `chave`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RespostaEnvioUnico {
    /// O ID da mensagem; vazio quando o envio é incerto.
    pub id: String,
    /// Horário do envio em RFC 3339; vazio quando o envio é incerto.
    pub em: String,
    /// `enviada` ou `incerta` (a mensagem pode ter saído, e a chave não a envia de novo).
    pub estado: String,
    /// `true` quando a chave já tinha sido usada e nada foi enviado agora.
    pub repetida: bool,
}

/// `GET /estatisticas`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ResumoEnvios {
    pub total: ContagemEnvios,
    pub hoje: ContagemEnvios,
    pub ultimo_envio: i64,
    pub ultima_falha: i64,
    pub ultimo_erro: String,
}

/// Contagem de envios por origem.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ContagemEnvios {
    pub enviados: i64,
    pub avisos: i64,
    pub agendamentos: i64,
    pub manuais: i64,
    pub falhas: i64,
}
