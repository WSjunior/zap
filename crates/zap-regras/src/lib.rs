//! Regras puras do zapPessoal (camada 1).
//!
//! Destino de envio, contas e automação, mídia (descrição, menções, vCard e opções de enquete),
//! regras do tray, cálculo da agenda e a conta de agente (quem pode pedir ao agente). Tudo
//! determinístico, com o relógio e o fuso injetados e sem I/O: quem lê arquivo, banco ou relógio é o
//! chamador, que passa o conteúdo e o instante para cá.

mod jid;
mod texto;

pub mod agenda;
pub mod agente;
pub mod contas;
pub mod destino;
pub mod endereco;
pub mod midia;
pub mod tray;
