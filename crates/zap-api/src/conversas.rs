//! Conversas e contatos: o resumo da conversa, as listas (conversas, canais, grupos de uma
//! comunidade), os contatos da agenda, o status dos contatos e os bloqueados.

use serde::{Deserialize, Serialize};

use crate::mensagens::MensagemUI;
use crate::omitir;

/// Conversa como a lista mostra.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ResumoConversa {
    pub jid: String,
    pub nome: String,
    /// "direta", "grupo" ou "outro".
    pub tipo: String,
    pub numero: String,
    pub foto_id: String,
    pub ultima_em: i64,
    pub ultima_texto: String,
    pub ultima_tipo: String,
    pub ultima_autor: String,
    pub ultima_estado: String,
    pub ultima_de_mim: bool,
    pub ultima_apagada: bool,
    pub nao_lidas: i64,
    pub marcada_nao_lida: bool,
    pub arquivada: bool,
    pub favorita: bool,
    pub fixada_em: i64,
    /// 0 = não silenciada, -1 = sempre, ou o fim em segundos Unix.
    pub silenciada_ate: i64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub comunidade: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub comunidade_nome: String,
    #[serde(skip_serializing_if = "omitir::falso")]
    pub eh_avisos: bool,
    #[serde(skip_serializing_if = "omitir::falso")]
    pub so_admins: bool,
    #[serde(skip_serializing_if = "omitir::falso")]
    pub sou_admin: bool,
    #[serde(skip_serializing_if = "omitir::falso")]
    pub saiu: bool,
    /// Temporizador das mensagens temporárias em segundos (0 = desligado).
    pub temporarias: i64,
}

/// `GET /api/conversas`: `{conversas, arquivadas}`, com o total de arquivadas.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ListaConversas {
    pub conversas: Vec<ResumoConversa>,
    pub arquivadas: i64,
}

/// `GET /api/canais`: `{conversas}`, sem o total de arquivadas.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ListaCanais {
    pub conversas: Vec<ResumoConversa>,
}

/// `GET /api/comunidades/{jid}`: `{grupos}` da comunidade.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GruposComunidade {
    pub grupos: Vec<ResumoConversa>,
}

/// `GET /api/conversas/{jid}/contato`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct InfoContato {
    pub numero: String,
    pub recado: String,
}

/// Contato da agenda em `GET /api/contatos` e `GET /contatos` do socket.
///
/// As chaves saem em minúsculas, e a leitura aceita também `JID`, `Nome` e `Numero`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Contato {
    #[serde(alias = "JID")]
    pub jid: String,
    #[serde(alias = "Nome")]
    pub nome: String,
    #[serde(alias = "Numero")]
    pub numero: String,
    /// Quantas pessoas o grupo tem, contando a conta; fora do JSON no contato e no grupo de
    /// tamanho que o zap ainda não sabe.
    #[serde(skip_serializing_if = "omitir::zero")]
    pub participantes: i64,
}

/// `{contatos}` de `GET /api/contatos` e de `GET /contatos` do socket.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ListaContatos {
    pub contatos: Vec<Contato>,
}

/// Status (últimas 24 h) de um contato.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct StatusContato {
    pub jid: String,
    pub nome: String,
    pub foto_id: String,
    pub ultima_em: i64,
    pub mensagens: Vec<MensagemUI>,
}

/// `GET /api/status`: `{contatos}` com status nas últimas 24 h.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ListaStatus {
    pub contatos: Vec<StatusContato>,
}

/// `GET /api/bloqueados`: `{jids}`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Bloqueados {
    pub jids: Vec<String>,
}
