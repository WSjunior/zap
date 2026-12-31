//! O que os comandos pedem ao `zap serve` de uma conta pelo socket dela. A [`Socket`] é a costura
//! dos testes; a [`SocketUnix`] chama o `zap-sock`.

use std::path::Path;
use std::time::Duration;

use zap_api::{EstadoConexao, PedidoEnvio, RespostaEnvio, RespostaOk, ResumoEnvios};
use zap_sock::{Cliente, ErroSock};

/// Prazo da consulta das estatísticas do `zap agentes status`.
const PRAZO_ESTATISTICAS: Duration = Duration::from_secs(5);

/// Prazo da consulta do estado da conta.
const PRAZO_ESTADO: Duration = Duration::from_secs(5);

/// Os pedidos da CLI ao serviço de uma conta.
pub(crate) trait Socket {
    /// `POST /enviar`, esperando até `espera` o serviço aparecer no socket.
    ///
    /// # Errors
    ///
    /// Os do [`Cliente::enviar`].
    fn enviar(
        &self,
        socket: &Path,
        espera: Duration,
        pedido: &PedidoEnvio,
    ) -> Result<RespostaEnvio, ErroSock>;

    /// `GET /api/estado`, esperando até `espera` o serviço aparecer no socket.
    ///
    /// # Errors
    ///
    /// Os do [`Cliente::obter`].
    fn estado(&self, socket: &Path, espera: Duration) -> Result<EstadoConexao, ErroSock>;

    /// `POST /api/pareamento/qr`: o QR code chega depois, no estado da conta.
    ///
    /// # Errors
    ///
    /// Os do [`Cliente::postar`].
    fn pedir_qr(&self, socket: &Path) -> Result<(), ErroSock>;

    /// `GET /estatisticas` da conta dos agentes.
    ///
    /// # Errors
    ///
    /// Os do [`Cliente::estatisticas`].
    fn estatisticas(&self, socket: &Path) -> Result<ResumoEnvios, ErroSock>;
}

/// O socket Unix de verdade, pelo `zap-sock`.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct SocketUnix;

impl Socket for SocketUnix {
    fn enviar(
        &self,
        socket: &Path,
        espera: Duration,
        pedido: &PedidoEnvio,
    ) -> Result<RespostaEnvio, ErroSock> {
        Cliente::new(socket).com_espera(espera).enviar(pedido)
    }

    fn estado(&self, socket: &Path, espera: Duration) -> Result<EstadoConexao, ErroSock> {
        Cliente::new(socket)
            .com_espera(espera)
            .com_prazo(PRAZO_ESTADO)
            .obter("/api/estado")
    }

    fn pedir_qr(&self, socket: &Path) -> Result<(), ErroSock> {
        Cliente::new(socket)
            .com_prazo(PRAZO_ESTADO)
            .postar::<_, RespostaOk>("/api/pareamento/qr", &())?;
        Ok(())
    }

    fn estatisticas(&self, socket: &Path) -> Result<ResumoEnvios, ErroSock> {
        Cliente::new(socket)
            .com_prazo(PRAZO_ESTATISTICAS)
            .estatisticas()
    }
}
