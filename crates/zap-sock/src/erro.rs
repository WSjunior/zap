//! Erro tipado das chamadas ao socket.

use std::io;
use std::time::Duration;

/// Falha de uma chamada ao `zap serve` pelo socket.
#[derive(Debug, thiserror::Error)]
pub enum ErroSock {
    /// Ninguém atendeu o socket até o fim da espera. Nenhum pedido foi enviado.
    #[error("zap serve não está rodando (socket {socket}): {origem}")]
    ServicoFora {
        socket: String,
        #[source]
        origem: io::Error,
    },
    /// O serviço respondeu com status de erro; `erro` é o texto do corpo `{"erro": ...}` do
    /// `zap-api`, ou o corpo cru quando ele não é esse JSON.
    #[error("{erro}")]
    Servidor { status: u16, erro: String },
    /// A resposta não chegou inteira dentro do prazo da chamada.
    #[error("o zap serve não respondeu em {} s", prazo.as_secs())]
    Prazo { prazo: Duration },
    /// A conexão caiu ou a resposta não é HTTP válido.
    #[error("falha na conversa com o zap serve: {0}")]
    Conexao(#[source] io::Error),
    /// O corpo da resposta não é o JSON esperado.
    #[error("resposta do zap serve inválida: {0}")]
    Json(#[from] serde_json::Error),
    /// O pedido de envio saiu, mas a resposta não chegou ou não pôde ser lida: a mensagem pode
    /// ter sido enviada, e repetir pode duplicá-la.
    #[error("resultado do envio incerto; não repita automaticamente: {0}")]
    EnvioIncerto(#[source] Box<ErroSock>),
}
