//! As notificações do tray: uma por conversa, com as ações "Abrir" (`default`) e "Marcar como
//! lida" (`lida`), e a da chamada que toca, residente, com "Recusar" (`recusar`) e "Atender"
//! (`atender`). Cada clique volta ao laço como [`Entrada::Acao`](crate::nucleo::Entrada::Acao).
//!
//! Aqui ficam os tipos que o núcleo usa; quem mostra as notificações é o [`Notificador`] de cada
//! sistema: o do D-Bus (`dbus`) no Linux e o dos toasts (`toast`) no Windows.

#[cfg(unix)]
mod dbus;
#[cfg(windows)]
mod toast;
#[cfg(any(windows, test))]
mod xml;

#[cfg(unix)]
pub(crate) use dbus::Notificador;
#[cfg(windows)]
pub(crate) use toast::Notificador;
#[cfg(windows)]
pub use toast::{ErroAviso, informar, perguntar_atualizacao};

/// Chave da ação do clique no corpo da notificação.
pub(crate) const ACAO_ABRIR: &str = "default";
/// Chave da ação "Marcar como lida".
pub(crate) const ACAO_LIDA: &str = "lida";
/// Chave da ação "Atender" da chamada.
pub(crate) const ACAO_ATENDER: &str = "atender";
/// Chave da ação "Recusar" da chamada.
pub(crate) const ACAO_RECUSAR: &str = "recusar";
/// Corpo da notificação da chamada de voz: o tray é o da conta pessoal.
pub(crate) const CORPO_CHAMADA: &str = "Chamada de voz · conta pessoal";
/// Corpo da notificação da chamada de vídeo.
pub(crate) const CORPO_CHAMADA_VIDEO: &str = "Chamada de vídeo · conta pessoal";

/// Uma notificação a mostrar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Aviso {
    pub(crate) conversa: String,
    pub(crate) titulo: String,
    pub(crate) corpo: String,
    /// Inclui o botão "Marcar como lida" (fora do modo anônimo).
    pub(crate) com_lida: bool,
    /// O ID da chamada que toca: a notificação é a da chamada, não a da conversa.
    pub(crate) chamada: Option<String>,
}

/// O clique numa notificação: [`ACAO_ABRIR`] ou [`ACAO_LIDA`]; na da chamada, [`ACAO_ABRIR`],
/// [`ACAO_ATENDER`] ou [`ACAO_RECUSAR`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Acao {
    pub(crate) conversa: String,
    pub(crate) chave: String,
    pub(crate) chamada: Option<String>,
}

/// O que o laço pede às notificações.
#[derive(Debug)]
pub(crate) enum ComandoAviso {
    Notificar(Aviso),
    /// Tira a notificação da conversa (foi lida em outro lugar).
    Fechar(String),
    /// Tira a notificação da chamada (parou de tocar).
    FecharChamada(String),
}

/// A chave de uma notificação: o JID da conversa, ou o ID da chamada que toca, que tem
/// notificação própria (a mensagem da chamada perdida não substitui a da chamada).
fn alvo(conversa: &str, chamada: Option<&str>) -> String {
    chamada.map_or_else(|| conversa.to_owned(), alvo_chamada)
}

/// O alvo da notificação da chamada `id`.
fn alvo_chamada(id: &str) -> String {
    format!("chamada/{id}")
}
