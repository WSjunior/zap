//! O `zapw`: no Windows, roda o `zap.exe` ao lado dele sem janela de console, para o que abre
//! pelo próprio Windows (a entrada da sessão e o atalho do menu Iniciar). O `zap` aberto assim, e
//! os programas de console que ele chama (ffmpeg, curl, PowerShell), também não mostram janela.
//! Fora do Windows não há o que esconder, e ele só aponta para o `zap`.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
fn main() {
    use std::os::windows::process::CommandExt as _;

    /// `CREATE_NO_WINDOW`: o console do `zap` existe, mas sem janela.
    const SEM_JANELA: u32 = 0x0800_0000;

    let codigo = std::env::current_exe()
        .map(|exe| exe.with_file_name("zap.exe"))
        .and_then(|zap| {
            std::process::Command::new(zap)
                .args(std::env::args_os().skip(1))
                .creation_flags(SEM_JANELA)
                .status()
        })
        .map_or(1, |status| status.code().unwrap_or(1));
    std::process::exit(codigo);
}

#[cfg(not(windows))]
fn main() {
    eprintln!("o zapw é só para o Windows; use o zap");
    std::process::exit(2);
}
