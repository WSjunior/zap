//! Implementação do motor do WhatsApp sobre a whatsapp-rust (camada 2).
//!
//! Implementa o `zap-motor-contrato`: conversão de eventos, sessão no storage SQLite do motor
//! cifrado com a chave da conta, pareamento por código e as ações de envio. É o único crate do
//! workspace, além do binário `zap`, que conhece a whatsapp-rust.

// O `async-trait` converte cada método do `Motor` em `Pin<Box<dyn Future + Send>>`, e provar o
// `Send` das ações de app state mais fundas da whatsapp-rust (arquivar, silenciar até um horário)
// passa do limite padrão de 128 níveis: o compilador avisa que isso vai virar erro
// (`recursion_depth_exceeding_limit`, rust-lang/rust#159228) e sugere este limite.
#![recursion_limit = "256"]

mod chamadas;
mod confirmacao;
mod contas;
mod envio;
mod erro;
mod esvaziador;
mod eventos;
mod gancho;
mod grupos;
mod historico;
mod mensagem;
mod midia;
mod motor;
mod sessao;
mod traducao;
mod trecho;

pub use erro::ErroInicio;
pub use motor::MotorWhatsApp;
pub use sessao::apagar_sessao;
