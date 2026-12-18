//! O socket Unix da conta e a trava da instância. No Windows, a porta de `127.0.0.1` com a
//! chave do arquivo de endereço ([`zap_regras::endereco`]), no lugar do socket.

use std::fs::{File, OpenOptions, TryLockError};
use std::future::{Future, IntoFuture as _};
use std::io;
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use thiserror::Error;
use tokio::sync::oneshot;

use self::sistema::Ouvinte;
#[cfg(unix)]
use self::sistema::conectar_teste;

use super::Servidor;

/// Quanto o encerramento espera as conexões abertas terminarem.
const PRAZO_ENCERRAMENTO: Duration = Duration::from_secs(5);

/// Teto da conexão de teste ao socket que já existe.
#[cfg(unix)]
const ESPERA_ORFAO: Duration = Duration::from_secs(1);

/// Falha ao abrir o socket ou a trava.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum ErroSocket {
    /// Outro processo atende o socket.
    #[error("já existe um zap serve escutando em {}", .0.display())]
    JaEscutando(PathBuf),
    /// Outro `zap serve` ou `zap pair` segura a trava da pasta da conta.
    #[cfg_attr(
        unix,
        error(
            "outro zap serve ou zap pair já está usando {} (pare o serviço com `systemctl --user stop zap`)",
            .0.display()
        )
    )]
    #[cfg_attr(
        windows,
        error(
            "outro zap serve ou zap pair já está usando {} (pare o serviço da conta antes)",
            .0.display()
        )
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
    socket: Ouvinte,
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
        let socket = Ouvinte::abrir(caminho)?;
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
            let socket = socket.atender()?;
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
    let mut opcoes = OpenOptions::new();
    opcoes.create(true).read(true).write(true).truncate(false);
    #[cfg(unix)]
    opcoes.mode(0o600);
    let arquivo = opcoes.open(pasta.join("zap.lock"))?;
    match arquivo.try_lock() {
        Ok(()) => Ok(Trava { _arquivo: arquivo }),
        Err(TryLockError::WouldBlock) => Err(ErroSocket::Travada(pasta.to_path_buf())),
        Err(TryLockError::Error(erro)) => Err(erro.into()),
    }
}

/// Apaga o arquivo do socket se ninguém estiver escutando nele. A conexão de teste tem o teto de
/// `ESPERA_ORFAO`: sem resposta, o socket conta como órfão. No Windows não há teste: a trava da
/// pasta já garante um serviço só, e a porta de um serviço que caiu pode já ser de outro programa.
async fn remover_orfao(caminho: &Path) -> Result<(), ErroSocket> {
    match std::fs::symlink_metadata(caminho) {
        Err(erro) if erro.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(erro) => return Err(erro.into()),
        Ok(_) => {}
    }
    #[cfg(unix)]
    {
        let conexao = tokio::time::timeout(ESPERA_ORFAO, conectar_teste(caminho)).await;
        if matches!(conexao, Ok(Ok(_))) {
            return Err(ErroSocket::JaEscutando(caminho.to_path_buf()));
        }
    }
    std::fs::remove_file(caminho)?;
    Ok(())
}

/// O socket Unix: o arquivo com permissão 0600 é a autenticação da API.
#[cfg(unix)]
mod sistema {
    use std::fs::Permissions;
    use std::io;
    use std::os::unix::fs::PermissionsExt as _;
    use std::os::unix::net::UnixListener as StdUnixListener;
    use std::path::Path;

    use tokio::net::{UnixListener, UnixStream};

    /// O socket aberto, ainda fora do runtime.
    #[derive(Debug)]
    pub(super) struct Ouvinte(StdUnixListener);

    impl Ouvinte {
        /// Cria o socket em `caminho` com permissão 0600; sem ela, o socket não fica no disco.
        pub(super) fn abrir(caminho: &Path) -> io::Result<Self> {
            let socket = StdUnixListener::bind(caminho)?;
            if let Err(erro) = std::fs::set_permissions(caminho, Permissions::from_mode(0o600)) {
                drop(socket);
                // A falha ao apagar não muda o erro.
                let _ = std::fs::remove_file(caminho);
                return Err(erro);
            }
            socket.set_nonblocking(true)?;
            Ok(Self(socket))
        }

        /// O socket no runtime tokio, pronto para o `axum::serve`.
        pub(super) fn atender(self) -> io::Result<UnixListener> {
            UnixListener::from_std(self.0)
        }
    }

    /// Conecta ao socket que já existe, para saber se ainda há quem atenda.
    pub(super) async fn conectar_teste(caminho: &Path) -> io::Result<()> {
        UnixStream::connect(caminho).await.map(drop)
    }
}

/// A porta de `127.0.0.1` com a chave: o arquivo de endereço guarda as duas, e a conexão que não
/// começa pela linha da chave é fechada antes de chegar ao HTTP.
#[cfg(windows)]
mod sistema {
    use std::io;
    use std::net::{Ipv4Addr, SocketAddr};
    use std::path::Path;
    use std::sync::Arc;
    use std::time::Duration;

    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    use tokio::net::{TcpListener, TcpStream};
    use tokio::sync::{Semaphore, mpsc};
    use tokio::task::JoinHandle;
    use zap_regras::endereco::{Endereco, LIMITE_PREAMBULO, chave_de};

    /// Quanto a conexão tem para mandar a linha da chave.
    const PRAZO_CHAVE: Duration = Duration::from_secs(10);
    /// Conexões esperando a linha da chave ao mesmo tempo; as seguintes esperam vaga.
    const CONFERINDO: usize = 64;
    /// A pausa depois de um `accept` com erro (falta de recurso do sistema), como a do axum.
    const PAUSA_ERRO: Duration = Duration::from_secs(1);

    /// A porta aberta e o endereço já gravado no arquivo.
    #[derive(Debug)]
    pub(super) struct Ouvinte {
        socket: std::net::TcpListener,
        endereco: Endereco,
    }

    /// As conexões que já mandaram a chave, para o `axum::serve`. A tarefa que aceita e confere
    /// para junto com ela.
    pub(crate) struct Conferidas {
        recebe: mpsc::Receiver<(TcpStream, SocketAddr)>,
        local: SocketAddr,
        aceitando: JoinHandle<()>,
    }

    impl Ouvinte {
        /// Abre uma porta livre de `127.0.0.1`, sorteia a chave e grava as duas em `caminho`
        /// (num arquivo temporário renomeado, para ninguém ler o arquivo pela metade).
        pub(super) fn abrir(caminho: &Path) -> io::Result<Self> {
            let socket = std::net::TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))?;
            socket.set_nonblocking(true)?;
            let mut bytes = [0u8; 32];
            getrandom::fill(&mut bytes).map_err(io::Error::other)?;
            let endereco = Endereco {
                porta: socket.local_addr()?.port(),
                chave: chave_de(&bytes),
            };
            let temporario = caminho.with_extension("novo");
            std::fs::write(&temporario, endereco.texto())?;
            std::fs::rename(&temporario, caminho)?;
            Ok(Self { socket, endereco })
        }

        /// Começa a aceitar conexões no runtime tokio.
        pub(super) fn atender(self) -> io::Result<Conferidas> {
            let local = self.socket.local_addr()?;
            let socket = TcpListener::from_std(self.socket)?;
            let (envia, recebe) = mpsc::channel(64);
            let endereco = self.endereco;
            let vagas = Arc::new(Semaphore::new(CONFERINDO));
            let aceitando = tokio::spawn(async move {
                loop {
                    let Ok(vaga) = Arc::clone(&vagas).acquire_owned().await else {
                        return;
                    };
                    let Ok((conexao, origem)) = socket.accept().await else {
                        tokio::time::sleep(PAUSA_ERRO).await;
                        continue;
                    };
                    let (envia, endereco) = (envia.clone(), endereco.clone());
                    tokio::spawn(async move {
                        let _vaga = vaga;
                        if let Ok(Ok(conexao)) =
                            tokio::time::timeout(PRAZO_CHAVE, conferir(conexao, &endereco)).await
                        {
                            // Sem quem receba, o servidor já está encerrando.
                            let _ = envia.send((conexao, origem)).await;
                        }
                    });
                }
            });
            Ok(Conferidas {
                recebe,
                local,
                aceitando,
            })
        }
    }

    /// Lê a primeira linha byte a byte (o HTTP que vem depois fica no socket) e devolve a
    /// conexão quando ela traz a chave.
    async fn conferir(mut conexao: TcpStream, endereco: &Endereco) -> io::Result<TcpStream> {
        let mut linha = Vec::with_capacity(LIMITE_PREAMBULO);
        loop {
            let byte = conexao.read_u8().await?;
            if byte == b'\n' {
                break;
            }
            if linha.len() >= LIMITE_PREAMBULO {
                return Err(io::ErrorKind::InvalidData.into());
            }
            linha.push(byte);
        }
        if endereco.aceita(&linha) {
            conexao.set_nodelay(true)?;
            Ok(conexao)
        } else {
            // A conexão recusada sai de qualquer jeito.
            let _ = conexao.shutdown().await;
            Err(io::ErrorKind::PermissionDenied.into())
        }
    }

    impl axum::serve::Listener for Conferidas {
        type Io = TcpStream;
        type Addr = SocketAddr;

        async fn accept(&mut self) -> (Self::Io, Self::Addr) {
            match self.recebe.recv().await {
                Some(conexao) => conexao,
                // A tarefa que aceita só termina com o runtime.
                None => std::future::pending().await,
            }
        }

        fn local_addr(&self) -> io::Result<Self::Addr> {
            Ok(self.local)
        }
    }

    impl Drop for Conferidas {
        fn drop(&mut self) {
            self.aceitando.abort();
        }
    }
}
