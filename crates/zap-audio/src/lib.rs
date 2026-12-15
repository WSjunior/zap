//! Áudio das ligações de voz: quadros, conversão de taxa e, com a feature `dispositivo`, o
//! microfone e o alto-falante do sistema.
//!
//! O motor fala `i16` mono a 16 kHz ([`zap_motor_contrato`]): quadros de 960 amostras na ida e
//! pedaços de 320 na volta. O dispositivo fala no formato dele (48 kHz estéreo `f32`, por
//! exemplo). Este crate faz a ponte:
//!
//! | Módulo | O que faz |
//! |---|---|
//! | [`Enquadrador`] | Junta e corta amostras em quadros de tamanho fixo, com fila limitada |
//! | [`Conversor`] | Converte a taxa de um fluxo mono, aos pedaços |
//! | `dispositivo` | Abre o microfone e o alto-falante padrão e entrega os [`CanaisAudio`] |
//!
//! [`CanaisAudio`]: zap_motor_contrato::CanaisAudio

mod conversor;
#[cfg(feature = "dispositivo")]
mod dispositivo;
mod enquadrador;

pub use conversor::{Conversor, de_i16, espalhar, para_i16, para_mono};
#[cfg(feature = "dispositivo")]
pub use dispositivo::{SessaoAudio, abrir};
pub use enquadrador::Enquadrador;

/// Por que o áudio não abriu.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ErroAudio {
    /// Sem microfone ou alto-falante padrão no sistema.
    #[error("sem {0} no sistema")]
    SemDispositivo(&'static str),
    /// O dispositivo recusou a configuração ou o fluxo.
    #[error("{0}: {1}")]
    Dispositivo(&'static str, String),
    /// Taxa que a conversão não aceita.
    #[error("conversão de {de} Hz para {para} Hz: {motivo}")]
    Conversao { de: u32, para: u32, motivo: String },
}
