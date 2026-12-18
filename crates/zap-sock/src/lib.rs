//! Cliente HTTP, SSE e do WebSocket do vídeo da API do zapPessoal pelo socket Unix da conta
//! (camada 2).
//!
//! Usado pelo serviço pessoal para chamar o socket da conta dos agentes, pela CLI `zap`, pelo
//! tray e pelo cliente GPUI. Os formatos vêm do `zap-api`.
//!
//! # Síncrono
//!
//! O núcleo é síncrono, sobre `std::os::unix::net::UnixStream` (no Windows, `TcpStream` na porta
//! local da conta, aberta pela chave). O cliente GPUI já chama a API
//! de threads próprias, o tray e a CLI também podem, e o serviço pessoal (tokio) chama por
//! `tokio::task::spawn_blocking`. Um núcleo só serve aos quatro sem duplicar o protocolo numa
//! versão async: as chamadas são curtas, e a escuta do SSE ocupa uma thread de qualquer jeito.
//! A espera, o prazo e a reconexão passam por traits internas de conexão e de relógio, que os
//! testes trocam por conexão em memória e relógio falso.
//!
//! # HTTP escrito à mão
//!
//! O HTTP/1.1 do crate é mínimo: um pedido por conexão, com `Connection: close`, e a resposta
//! lida por `Content-Length`, por `chunked` (o SSE do serviço) ou até a conexão fechar.
//! O ureq 3, que o workspace já usa, só falaria com o socket Unix por um conector próprio no
//! módulo `unversioned::transport`, que fica fora do semver do crate; o prazo da chamada
//! inteira, a parada da escuta e os testes em memória teriam de passar pela API de transporte
//! dele. Escrito à mão, o protocolo fica em cerca de 230 linhas, testadas em memória com
//! respostas literais.
//!
//! # Prazos
//!
//! | Chamada | Prazo |
//! |---|---|
//! | Cada tentativa de conexão | 1 s, numa thread auxiliar |
//! | Espera pelo socket | a de [`Cliente::com_espera`], tentando conectar a cada 200 ms |
//! | [`Cliente::enviar`] | [`prazo_envio`] + [`FOLGA_ENVIO`]: 60 s (texto e enquete) ou 195 s (mídia) |
//! | [`Cliente::enviar_midia`] | [`PRAZO_ENVIO_MIDIA`] + [`FOLGA_ENVIO`]: 195 s |
//! | [`Cliente::postar_envio`] | o prazo da rota + [`FOLGA_ENVIO`] (tabela no método) |
//! | Demais chamadas | [`PRAZO_PADRAO`] (60 s) ou o de [`Cliente::com_prazo`] |
//! | [`Cliente::escutar`] | sem prazo de leitura; reconexão a cada [`INTERVALO_RECONEXAO`] (5 s) |
//!
//! # Certeza do envio
//!
//! Nas chamadas que enviam mensagem ([`Cliente::enviar`], [`Cliente::enviar_midia`] e
//! [`Cliente::postar_envio`]), só [`ErroSock::ServicoFora`] e o [`ErroSock::Servidor`] com
//! 4xx provam que a mensagem não saiu; o resto, 5xx inclusive, vem como
//! [`ErroSock::EnvioIncerto`]. O [`Cliente::postar`] e o [`Cliente::postar_bytes`] nunca
//! classificam o resultado como incerto.
//!
//! O prazo conta da conexão até o fim da resposta, para a chamada inteira: um serviço que
//! entrega a resposta aos poucos não o estende.

mod cliente;
mod contas;
mod erro;
mod escuta;
#[cfg(test)]
mod falsos;
mod fluxo;
mod http;
mod sse;
mod transporte;
mod video;

pub use cliente::{
    Cliente, EnvioMidia, FOLGA_ENVIO, PRAZO_ENVIO, PRAZO_ENVIO_MIDIA, PRAZO_PADRAO, codificar,
    prazo_envio,
};
pub use contas::{
    ErroArquivoConta, LeituraConta, arquivo_da_conta, contas_de_agente, desmarcar_conta,
    gravar_conta, ler_conta, listar_contas, papeis_das_contas, restaurar_conta,
};
pub use erro::ErroSock;
pub use escuta::{INTERVALO_RECONEXAO, Notificacao, Parada};
pub use video::{ConexaoVideo, DoVideo, ESPERA_LEITURA, Encerrador, ParaVideo};
