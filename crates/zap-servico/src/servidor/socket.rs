//! O socket Unix da conta e a trava da instância.

use std::fs::{File, OpenOptions, Permissions, TryLockError};
use std::future::{Future, IntoFuture as _};
use std::io;
use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
use std::os::unix::net::UnixListener as StdUnixListener;
use std::path::{Path, PathBuf};
use std::time::Duration;

use thiserror::Error;
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::oneshot;

use super::Servidor;

/// Quanto o encerramento espera as conexões abertas terminarem.
const PRAZO_ENCERRAMENTO: Duration = Duration::from_secs(5);

/// Teto da conexão de teste ao socket que já existe.
const ESPERA_ORFAO: Duration = Duration::from_secs(1);

/// Falha ao abrir o socket ou a trava.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum ErroSocket {
    /// Outro processo atende o socket.
    #[error("já existe um zap serve escutando em {}", .0.display())]
    JaEscutando(PathBuf),
    /// Outro `zap serve` ou `zap pair` segura a trava da pasta da conta.
    #[error(
        "outro zap serve ou zap pair já está usando {} (pare o serviço com `systemctl --user stop zap`)",
        .0.display()
    )]
    Travada(PathBuf),
    /// O arquivo do socket ou da trava falhou.
    #[error(transparent)]
    Io(#[from] io::Error),
}

/// O socket aberto, ainda sem atender.
#[derive(Debug)]
pub struct Escuta {
    caminho: PathBuf,
    socket: StdUnixListener,
}

/// A trava da instância: enquanto existir, nenhum outro `zap serve` ou `zap pair` usa a pasta.
#[derive(Debug)]
pub struct Trava {
    _arquivo: File,
}

impl Escuta {
    /// Abre o socket em `caminho` com permissão 0600, a autenticação da API. O socket órfão de
    /// um serviço que caiu é apagado antes; um socket que ainda atende é recusado. Pede a
    /// [`Trava`] da pasta: sem ela, dois serviços na mesma pasta poderiam apagar o socket um do
    /// outro.
    ///
    /// # Errors
    ///
    /// [`ErroSocket::JaEscutando`] quando outro processo atende o socket, e [`ErroSocket::Io`]
    /// quando o arquivo não pode ser apagado, criado ou protegido.
    ///
    /// # Panics
    ///
    /// Fora de um runtime tokio com o relógio ligado (o teto da conexão ao socket antigo).
    pub async fn abrir(caminho: &Path, _trava: &Trava) -> Result<Self, ErroSocket> {
        remover_orfao(caminho).await?;
        let socket = StdUnixListener::bind(caminho)?;
        if let Err(erro) = std::fs::set_permissions(caminho, Permissions::from_mode(0o600)) {
            drop(socket);
            // O socket sem a permissão certa não fica no disco; a falha ao apagar não muda o erro.
            let _ = std::fs::remove_file(caminho);
            return Err(erro.into());
        }
        socket.set_nonblocking(true)?;
        Ok(Self {
            caminho: caminho.to_path_buf(),
            socket,
        })
    }

    /// O caminho do socket.
    pub fn caminho(&self) -> &Path {
        &self.caminho
    }
}

impl Servidor {
    /// Atende o socket até `encerrar` terminar; depois espera as conexões abertas por até 5 s
    /// (o SSE só termina pelo prazo) e apaga o arquivo do socket.
    ///
    /// # Errors
    ///
    /// A falha de E/S do socket.
    ///
    /// # Panics
    ///
    /// Fora de um runtime tokio.
    pub async fn servir(
        self,
        escuta: Escuta,
        encerrar: impl Future<Output = ()> + Send + 'static,
    ) -> io::Result<()> {
        let Escuta { caminho, socket } = escuta;
        let resultado = async {
            let socket = UnixListener::from_std(socket)?;
            let (avisar, encerrou) = oneshot::channel::<()>();
            let servindo =
                axum::serve(socket, self.roteador()).with_graceful_shutdown(async move {
                    encerrar.await;
                    // Quem espera o aviso só some junto com esta função.
                    let _ = avisar.send(());
                });
            let servindo = std::pin::pin!(servindo.into_future());
            let prazo = async {
                // Sem o aviso, o servidor parou por conta própria e o `select` já saiu por ele.
                let _ = encerrou.await;
                tokio::time::sleep(PRAZO_ENCERRAMENTO).await;
            };
            tokio::select! {
                servido = servindo => servido,
                () = prazo => {
                    log::warn!("conexões ainda abertas no fim do prazo de encerramento");
                    Ok(())
                }
            }
        }
        .await;
        if let Err(erro) = std::fs::remove_file(&caminho)
            && erro.kind() != io::ErrorKind::NotFound
        {
            log::warn!("socket {} não foi apagado: {erro}", caminho.display());
        }
        resultado
    }
}

/// Trava a pasta da conta pelo `zap.lock`: só um `zap serve` ou `zap pair` por pasta. A trava sai
/// com a [`Trava`] ou com o processo.
///
/// # Errors
///
/// [`ErroSocket::Travada`] quando outro processo segura a trava, e [`ErroSocket::Io`] quando o
/// `zap.lock` não abre.
pub fn travar_instancia(pasta: &Path) -> Result<Trava, ErroSocket> {
    let arquivo = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .mode(0o600)
        .open(pasta.join("zap.lock"))?;
    match arquivo.try_lock() {
        Ok(()) => Ok(Trava { _arquivo: arquivo }),
        Err(TryLockError::WouldBlock) => Err(ErroSocket::Travada(pasta.to_path_buf())),
        Err(TryLockError::Error(erro)) => Err(erro.into()),
    }
}

/// Apaga o arquivo do socket se ninguém estiver escutando nele. A conexão de teste tem o teto de
/// [`ESPERA_ORFAO`]: sem resposta, o socket conta como órfão.
async fn remover_orfao(caminho: &Path) -> Result<(), ErroSocket> {
    match std::fs::symlink_metadata(caminho) {
        Err(erro) if erro.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(erro) => return Err(erro.into()),
        Ok(_) => {}
    }
    let conexao = tokio::time::timeout(ESPERA_ORFAO, UnixStream::connect(caminho)).await;
    if matches!(conexao, Ok(Ok(_))) {
        return Err(ErroSocket::JaEscutando(caminho.to_path_buf()));
    }
    std::fs::remove_file(caminho)?;
    Ok(())
}
