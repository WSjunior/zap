//! A abertura do histórico em modo leitura pelos comandos que não são o `serve` (`sql`, `send` da
//! conta pessoal, `historico` e `tray`).

use std::fs;
use std::path::Path;

use zap_historico::{Chave, ErroHistorico, Historico};

/// Abre o `banco` em modo leitura, com a chave das contas (o banco ainda em claro abre sem ela).
/// Sem o banco, falha sem criar a chave; com o banco e sem a chave, cria a mesma que o `serve`
/// criaria.
///
/// # Errors
///
/// [`ErroHistorico::Ausente`] sem o arquivo e os erros da chave e da abertura.
pub(crate) fn abrir_leitura(banco: &Path, chave: &Path) -> Result<Historico, ErroHistorico> {
    exigir(banco)?;
    let chave = Chave::carregar_ou_criar(chave, banco)?;
    Historico::abrir_leitura(banco, &chave)
}

/// Falha com [`ErroHistorico::Ausente`] quando o `banco` não existe.
///
/// # Errors
///
/// [`ErroHistorico::Ausente`] com o erro do sistema.
pub(crate) fn exigir(banco: &Path) -> Result<(), ErroHistorico> {
    fs::metadata(banco)
        .map(|_| ())
        .map_err(|fonte| ErroHistorico::Ausente {
            caminho: banco.to_path_buf(),
            fonte,
        })
}
