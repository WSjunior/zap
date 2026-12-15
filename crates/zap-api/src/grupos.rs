//! Grupos e convites: dados e participantes do grupo, membros recusados, criação, prévia e
//! entrada por link e a configuração de permissões.

use serde::{Deserialize, Serialize};

/// `GET /api/conversas/{jid}/grupo`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct InfoGrupo {
    pub nome: String,
    pub descricao: String,
    pub criado_em: i64,
    pub sou_admin: bool,
    /// Pode mudar nome, descrição e foto.
    pub pode_editar: bool,
    /// Só admins enviam mensagens.
    pub so_admins_enviam: bool,
    /// Só admins editam os dados do grupo.
    pub so_admins_editam: bool,
    /// A entrada pelo link precisa da aprovação de um admin.
    pub aprovacao: bool,
    pub participantes: Vec<ParticipanteGrupo>,
}

/// Participante de um grupo.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ParticipanteGrupo {
    pub jid: String,
    /// Conversa direta com a pessoa (o JID pode ser `@lid`).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub telefone: String,
    pub nome: String,
    pub admin: bool,
    /// Quem criou o grupo: não pode ser removido nem rebaixado.
    pub dono: bool,
    pub eu: bool,
}

/// Membro que o WhatsApp recusou.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FalhaMembro {
    pub jid: String,
    pub nome: String,
    pub motivo: String,
}

/// `POST /api/conversas/{jid}/membros`: `{falhas}`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Falhas {
    pub falhas: Vec<FalhaMembro>,
}

/// `POST /api/grupos`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GrupoCriado {
    pub jid: String,
    pub falhas: Vec<FalhaMembro>,
}

/// `GET /api/convites?link=`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PreviaConvite {
    pub jid: String,
    pub nome: String,
    pub descricao: String,
    pub membros: i64,
    /// Um admin aprova a entrada.
    pub precisa_aprovacao: bool,
}

/// `POST /api/convites/entrar`: `pendente` quando a entrada espera aprovação.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Entrada {
    pub jid: String,
    pub pendente: bool,
}

/// `{link}`: resposta de `GET /api/conversas/{jid}/convite` e corpo de
/// `POST /api/convites/entrar`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LinkConvite {
    pub link: String,
}

/// Corpo de `POST /api/conversas/{jid}/grupo/config`: só as permissões presentes mudam.
/// Ausente (ou `null`) fica como está.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ConfigGrupo {
    pub so_admins_enviam: Option<bool>,
    pub so_admins_editam: Option<bool>,
    pub aprovacao: Option<bool>,
}
