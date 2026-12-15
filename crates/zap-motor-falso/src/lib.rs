//! Motor falso dos testes do serviço (apoio a teste, só em `[dev-dependencies]`).
//!
//! O [`MotorFalso`] implementa a trait [`Motor`](zap_motor_contrato::Motor) sem falar com o
//! WhatsApp: grava cada chamada e devolve as respostas programadas. Fica num crate próprio porque
//! dois alvos do `zap-servico` o usam, os testes de integração (`tests/servico`) e o binário de
//! teste `examples/decisao_integrada.rs`, e alvos diferentes não compartilham módulo.

mod chamada;
mod download;
mod motor;

pub use chamada::ChamadaFalsa;
pub use download::DownloadFalso;
pub use motor::{Chamada, EsperaEntrega, LID_PROPRIO, MotorFalso, TELEFONE_PROPRIO};
