//! O tray contra a pasta do `serve_falso`, para a prova na área de trabalho 9.
//!
//! Uso: `cargo run -p zap-tray --example tray_prova -- <pasta>`, com o `serve_falso` já
//! atendendo `<pasta>/zap.sock`.

use std::path::PathBuf;

use zap_historico::Chave;
use zap_tray::{ICONE_BASE, Opcoes, rodar};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    env_logger::init();
    let pasta = PathBuf::from(std::env::args().nth(1).ok_or("informe a pasta")?);
    let historico = pasta.join("historico.db");
    let icone = pasta.join("icone.png");
    std::fs::write(&icone, ICONE_BASE)?;
    rodar(Opcoes {
        socket: pasta.join("zap.sock"),
        chave: Chave::carregar_ou_criar(&pasta.join("chave"), &historico)?,
        historico,
        cliente: None,
        icone_notificacao: icone,
        fuso: jiff::tz::TimeZone::system(),
    })?;
    Ok(())
}
