//! A conexão com o serviço de uma conta: o socket Unix no Linux e, no Windows, a porta de
//! `127.0.0.1` do arquivo de endereço, aberta pela linha com a chave ([`zap_regras::endereco`]).

use std::io;
use std::path::Path;

/// A conexão aberta com o serviço.
#[cfg(unix)]
pub(crate) type Fluxo = std::os::unix::net::UnixStream;

/// A conexão aberta com o serviço.
#[cfg(windows)]
pub(crate) type Fluxo = std::net::TcpStream;

/// Conecta ao serviço da conta pelo `caminho` (o socket ou o arquivo de endereço).
///
/// # Errors
///
/// O erro do sistema ao conectar; no Windows, também o arquivo de endereço ausente
/// (`NotFound`) ou inválido (`InvalidData`).
#[cfg(unix)]
pub(crate) fn conectar(caminho: &Path) -> io::Result<Fluxo> {
    Fluxo::connect(caminho)
}

/// Conecta ao serviço da conta pelo `caminho` (o socket ou o arquivo de endereço).
///
/// # Errors
///
/// O erro do sistema ao conectar; no Windows, também o arquivo de endereço ausente
/// (`NotFound`) ou inválido (`InvalidData`).
#[cfg(windows)]
pub(crate) fn conectar(caminho: &Path) -> io::Result<Fluxo> {
    use std::io::Write as _;
    use std::net::{Ipv4Addr, SocketAddr};

    use zap_regras::endereco::Endereco;

    let texto = std::fs::read_to_string(caminho)?;
    let endereco =
        Endereco::ler(&texto).map_err(|erro| io::Error::new(io::ErrorKind::InvalidData, erro))?;
    let mut fluxo = Fluxo::connect(SocketAddr::from((Ipv4Addr::LOCALHOST, endereco.porta)))?;
    fluxo.set_nodelay(true)?;
    fluxo.write_all(endereco.preambulo().as_bytes())?;
    Ok(fluxo)
}
