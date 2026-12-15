//! Erros da abertura do motor.

use std::path::PathBuf;

/// Falha ao abrir a sessão ou montar o cliente do WhatsApp em [`crate::MotorWhatsApp::iniciar`] e
/// [`crate::MotorWhatsApp::iniciar_pareado`].
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ErroInicio {
    /// O caminho do `sessao.db` não é UTF-8, e o storage do motor só aceita texto.
    #[error("caminho da sessão fora de UTF-8: {0}")]
    CaminhoInvalido(PathBuf),
    /// O banco da sessão não abriu: chave errada, arquivo corrompido ou SQLite sem SQLCipher
    /// (`cipher_version` vazio; a sessão nunca é aberta em claro).
    #[error("não abriu a sessão cifrada {caminho}: {causa}")]
    Sessao {
        /// O `sessao.db`.
        caminho: PathBuf,
        /// Erro do storage do motor.
        #[source]
        causa: Box<dyn std::error::Error + Send + Sync>,
    },
    /// A permissão 0600 do `sessao.db` não foi aplicada.
    #[error("não ajustou a permissão de {caminho}: {causa}")]
    Permissao {
        /// O `sessao.db`.
        caminho: PathBuf,
        /// Erro do sistema.
        #[source]
        causa: std::io::Error,
    },
    /// A pasta não tem sessão pareada: [`crate::MotorWhatsApp::iniciar_pareado`] não conecta sem
    /// ela.
    #[error("sem sessão pareada")]
    SemSessao,
    /// A whatsapp-rust recusou a montagem do cliente.
    #[error("não montou o cliente do WhatsApp: {0}")]
    Cliente(#[source] Box<dyn std::error::Error + Send + Sync>),
}
