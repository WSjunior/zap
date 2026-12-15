//! O download da foto de perfil pela URL do CDN que a consulta ao WhatsApp devolve.

use std::time::Duration;

use thiserror::Error;
use whatsapp_rust_ureq_http_client::UreqHttpClient;

/// Prazo de um download de foto.
const PRAZO: Duration = Duration::from_secs(30);

/// Falha do download de uma foto.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum ErroBaixarFoto {
    /// O CDN respondeu com um status que não é de sucesso.
    #[error("HTTP {0}")]
    Status(u16),
    /// A foto passou do limite pedido.
    #[error("a foto passa de {0} bytes")]
    Grande(u64),
    /// Falha de rede, de TLS ou de prazo.
    #[error("{0}")]
    Rede(String),
}

/// Baixa a foto de perfil pela URL do CDN. Roda numa thread de bloqueio.
///
/// A foto de perfil dos agentes (`GET /perfil/foto` e o backup do `PUT`, 5.2) usa o mesmo
/// download, com o limite de 2 MB.
pub trait BaixadorFoto: Send + Sync {
    /// Os bytes da foto, até `limite` bytes.
    ///
    /// # Errors
    ///
    /// [`ErroBaixarFoto::Status`] com resposta que não é 2xx, [`ErroBaixarFoto::Grande`] acima do
    /// limite e [`ErroBaixarFoto::Rede`] nas outras falhas.
    fn baixar(&self, url: &str, limite: u64) -> Result<Vec<u8>, ErroBaixarFoto>;
}

/// O [`BaixadorFoto`] pela rede, com prazo de 30 s por download.
pub struct BaixadorHttp {
    agente: ureq::Agent,
}

impl Default for BaixadorHttp {
    fn default() -> Self {
        Self {
            agente: ureq::Agent::config_builder()
                .timeout_global(Some(PRAZO))
                // O TLS do motor: o ureq entra sem provedor de criptografia próprio.
                .tls_config(UreqHttpClient::tls_config_builder().build())
                .build()
                .into(),
        }
    }
}

impl BaixadorFoto for BaixadorHttp {
    fn baixar(&self, url: &str, limite: u64) -> Result<Vec<u8>, ErroBaixarFoto> {
        let mut resposta = self.agente.get(url).call().map_err(|erro| match erro {
            ureq::Error::StatusCode(codigo) => ErroBaixarFoto::Status(codigo),
            outro => ErroBaixarFoto::Rede(outro.to_string()),
        })?;
        resposta
            .body_mut()
            .with_config()
            .limit(limite)
            .read_to_vec()
            .map_err(|erro| match erro {
                ureq::Error::BodyExceedsLimit(_) => ErroBaixarFoto::Grande(limite),
                outro => ErroBaixarFoto::Rede(outro.to_string()),
            })
    }
}

#[cfg(test)]
mod tests {
    use std::io::Read;
    use std::net::TcpListener;
    use std::thread;

    use super::{BaixadorFoto, BaixadorHttp};

    /// O provedor de criptografia do agente precisa funcionar no nosso binário: sem ele, a
    /// conexão abre e fecha sem o `ClientHello`, e nenhuma foto baixa.
    #[test]
    fn download_por_https_comeca_a_negociacao_tls() {
        let servidor = TcpListener::bind("127.0.0.1:0").expect("porta local");
        let porta = servidor.local_addr().expect("endereço").port();
        let lido = thread::spawn(move || {
            let (mut conexao, _) = servidor.accept().expect("conexão");
            let mut tipo = [0u8; 1];
            conexao.read(&mut tipo).map(|n| (n, tipo[0]))
        });

        let resposta = BaixadorHttp::default().baixar(&format!("https://127.0.0.1:{porta}/"), 1024);

        assert!(resposta.is_err(), "o servidor fecha sem responder");
        // 22 é o tipo `handshake` do registro TLS (RFC 8446, 5.1).
        assert_eq!(
            lido.join().expect("thread do servidor").expect("leitura"),
            (1, 22)
        );
    }
}
