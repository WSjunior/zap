//! Programas externos (ffmpeg, zap) chamados pela janela.

use std::ffi::OsStr;
use std::process::Command;

/// O comando do `programa`. No Windows a janela roda sem console, e um programa de console
/// chamado dela abriria uma janela própria: a marca `CREATE_NO_WINDOW` evita.
pub(crate) fn comando(programa: impl AsRef<OsStr>) -> Command {
    let comando = Command::new(programa);
    #[cfg(windows)]
    let comando = {
        use std::os::windows::process::CommandExt as _;
        let mut comando = comando;
        comando.creation_flags(0x0800_0000);
        comando
    };
    comando
}
