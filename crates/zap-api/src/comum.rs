//! Formas que várias rotas compartilham: o corpo de erro, o `{ok}`, o `{jid}` e o
//! `{conversa}`.

use serde::{Deserialize, Serialize};

/// Corpo de toda resposta de erro: `{"erro": "mensagem"}`. É também o corpo de
/// `POST /agente/estado`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Erro {
    pub erro: String,
}

/// `{"ok": true}` das ações que só confirmam.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RespostaOk {
    pub ok: bool,
}

/// `{jid}`: resposta de `GET /api/numero` (vazio quando o número não está no WhatsApp) e
/// payload dos eventos `conversa` (vazio = todas), `antigas` e `abrir`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SoJid {
    pub jid: String,
}

/// `{conversa}`: corpo de `POST /lida` e `POST /abrir` do socket.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CorpoConversa {
    pub conversa: String,
}
