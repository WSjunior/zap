//! Rotas `/agente/*` do socket de uma conta de agente (pendências, controle da fila, envio
//! idempotente, aprovações e mídia) e o `/conta`, que lê e grava quem pode pedir ao agente.

use serde::{Deserialize, Serialize};

use crate::envio::MenuAprovacao;
use crate::mensagens::MensagemUI;
use crate::omitir;

/// Entrada de `GET /agente/pendentes`: a `MensagemUI` com o contexto do pedido no mesmo
/// objeto.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct EntradaAgente {
    /// Escolha do dono num menu de aprovação, quando a mensagem é essa resposta.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub aprovacao: Option<EscolhaAprovacao>,
    #[serde(flatten)]
    pub mensagem: MensagemUI,
    /// Quem pediu: a própria conversa direta ou o autor da menção no grupo.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub solicitante: String,
    /// O pedido veio por menção direta à conta num grupo autorizado.
    #[serde(skip_serializing_if = "omitir::falso")]
    pub mencao_direta: bool,
}

/// Opção escolhida num menu de aprovação.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EscolhaAprovacao {
    pub id: String,
    /// ID da mensagem do menu respondido.
    pub resposta_a: String,
}

/// `GET /agente/aprovacoes?chave=&opcao=`: a confirmação durável do menu enviado.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConfirmacaoMenu {
    pub estado: String,
    pub id: String,
    pub para: String,
}

/// Quem pode pedir ao agente da conta, em JIDs completos: `GET /agente/configuracao`,
/// `GET /conta` e o corpo de `POST /conta`. Nas respostas, `autorizados` já traz o dono; no
/// corpo, ele pode vir ou não. Campo desconhecido no corpo (como `tipo`) é recusado.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ConfiguracaoAgente {
    pub dono: String,
    pub autorizados: Vec<String>,
    pub grupos: Vec<String>,
}

/// Consulta do histórico pelo agente: uma página de mensagens. Sem `conversa`, a rota
/// devolve `[ResumoConversa]`; com `id`, uma `MensagemUI`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HistoricoMensagens {
    pub mensagens: Vec<MensagemUI>,
    /// Cursor da próxima página (o `seq` mais antigo da página original).
    pub antes: i64,
    pub fim: bool,
    pub conta: String,
}

/// Corpo de `POST /agente/assumir`. O `gateway` identifica o processo do agente que assume.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CorpoAssumir {
    pub seq: i64,
    pub gateway: String,
}

/// Corpo de `POST /agente/concluir`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CorpoConcluir {
    pub seq: i64,
    pub gateway: String,
    pub estado: String,
    pub erro: String,
}

/// Corpo de `POST /agente/iniciar`: o processo que passa a atender e o nome do agente, que vai
/// nas estatísticas de envio.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CorpoIniciar {
    pub gateway: String,
    pub nome: String,
}

/// Corpo de `POST /agente/enviar`: idempotente pela `chave`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CorpoEnviarAgente {
    pub chave: String,
    pub para: String,
    pub texto: String,
}

/// Corpo de `POST /agente/aprovacoes`: o menu (`titulo`, `botao`, `opcoes`) vem no mesmo
/// objeto da chave.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CorpoAprovacao {
    pub chave: String,
    pub para: String,
    pub texto: String,
    #[serde(flatten)]
    pub menu: MenuAprovacao,
}
