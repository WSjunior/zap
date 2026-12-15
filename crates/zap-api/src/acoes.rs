//! Corpos das ações de `/api/*` sobre conversas, mensagens, grupos, perfil e privacidade,
//! e o `{conversa, focada}` do foco da janela. Todas respondem `{ok}`, salvo quando a rota
//! diz outra coisa.

use serde::{Deserialize, Serialize};

/// `POST /api/conversas/{jid}/mensagens`: responde a `MensagemUI` enviada.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CorpoEnviarTexto {
    pub texto: String,
    pub cita_id: String,
    pub mencoes: Vec<String>,
}

/// `{sim}`: arquivar, fixar, digitando, favorita (conversa) e favoritar (mensagem).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CorpoSim {
    pub sim: bool,
}

/// `POST .../silenciar`: 0 reativa, -1 silencia sempre, ou o fim em segundos Unix.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CorpoSilenciar {
    pub ate: i64,
}

/// `{conversa, focada}`: corpo de `POST /api/foco` e payload do evento `foco`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Foco {
    pub conversa: String,
    pub focada: bool,
}

/// `POST .../mensagens/{id}/reagir`; emoji vazio tira a reação.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CorpoReagir {
    pub emoji: String,
}

/// `POST .../mensagens/{id}/editar`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CorpoEditar {
    pub texto: String,
}

/// `POST .../mensagens/{id}/apagar`: revoga para todos; com `paraMim`, apaga só na conta.
/// Sem corpo também revoga.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CorpoApagar {
    pub para_mim: bool,
}

/// `POST .../mensagens/{id}/encaminhar`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CorpoEncaminhar {
    pub destinos: Vec<String>,
}

/// `POST .../membros`: adiciona, remove, promove ou rebaixa; responde [`crate::Falhas`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CorpoMembros {
    pub acao: String,
    pub membros: Vec<String>,
}

/// `POST .../contatos`: envia cartões de contato; responde [`crate::ListaMensagens`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CorpoContatos {
    pub contatos: Vec<String>,
}

/// `POST .../grupo/nome`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CorpoNomeGrupo {
    pub nome: String,
}

/// `POST .../grupo/descricao`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CorpoDescricaoGrupo {
    pub descricao: String,
}

/// `POST /api/grupos`: responde [`crate::GrupoCriado`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CorpoCriarGrupo {
    pub nome: String,
    pub membros: Vec<String>,
}

/// `POST .../enquete`: responde a `MensagemUI` da enquete.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CorpoEnquete {
    pub pergunta: String,
    pub opcoes: Vec<String>,
    pub multipla: bool,
}

/// `POST .../mensagens/{id}/votar`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CorpoVotar {
    pub opcoes: Vec<String>,
}

/// `POST .../temporarias`: 0 (desligado), 86400, 604800 ou 7776000 segundos.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CorpoTemporarias {
    pub segundos: i64,
}

/// `POST /api/bloqueados`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CorpoBloquear {
    pub jid: String,
    pub bloquear: bool,
}

/// `POST /api/perfil`: o campo ausente (ou `null`) fica como está.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CorpoPerfil {
    pub nome: Option<String>,
    pub recado: Option<String>,
}

/// `POST /api/privacidade`: uma configuração, como `{"nome": "vistoPorUltimo", "valor":
/// "contacts"}`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CorpoPrivacidade {
    pub nome: String,
    pub valor: String,
}

/// `POST .../mensagens/{id}/interacao`: responde [`crate::RespostaInteracao`]. Campo desconhecido
/// é recusado; validar `opcao` (não vazia, até 256 bytes) fica com o handler.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CorpoInteracao {
    pub opcao: String,
}
