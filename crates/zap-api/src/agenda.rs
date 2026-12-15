//! Agenda: o agendamento (corpo e resposta de `POST /api/agendamentos`) e a lista.

use serde::{Deserialize, Serialize};

/// Envio agendado.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Agendamento {
    /// `pessoal` ou `agentes`.
    pub conta: String,
    pub id: i64,
    pub conversa: String,
    pub conversa_nome: String,
    /// `texto` ou `enquete`.
    pub tipo: String,
    pub texto: String,
    pub opcoes: Vec<String>,
    pub multipla: bool,
    /// `unico` ou `semanal`.
    pub repeticao: String,
    /// Dias da semana do envio semanal, 0 = domingo.
    pub dias: Vec<i64>,
    /// "HH:MM".
    pub hora: String,
    /// Envio único: segundos Unix.
    pub data: i64,
    pub ativo: bool,
    pub proxima: i64,
    pub ultima: i64,
    /// ID da última mensagem enviada, vazio enquanto nada saiu: por ele se leem os votos da
    /// enquete e as respostas.
    pub ultima_mensagem: String,
    pub ultimo_erro: String,
}

/// `GET /api/agendamentos`: `{agendamentos}`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ListaAgendamentos {
    pub agendamentos: Vec<Agendamento>,
}
