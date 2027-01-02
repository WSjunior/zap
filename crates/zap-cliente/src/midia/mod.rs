//! Arquivos de mídia no disco, áudio (reprodução e gravação), vídeo e o vídeo da chamada.

#[cfg(not(windows))]
pub(crate) mod area;
pub(crate) mod audio;
pub(crate) mod chamada;
pub(crate) mod desfoque;
pub(crate) mod pdf;
pub(crate) mod video;

use std::io;
use std::path::PathBuf;

/// Grava `bytes` com o nome do arquivo: na pasta de downloads (`salvar`) ou na de cache, para
/// abrir com o programa do sistema. Na pasta de downloads, não sobrescreve: acrescenta " (n)".
pub(crate) fn salvar(nome: &str, bytes: &[u8], salvar: bool) -> io::Result<PathBuf> {
    let nome = nome_seguro(nome);
    let pasta = if salvar {
        dirs::download_dir().unwrap_or_else(std::env::temp_dir)
    } else {
        dirs::cache_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("zap-cliente")
    };
    std::fs::create_dir_all(&pasta)?;
    let mut caminho = pasta.join(&nome);
    if salvar {
        let (base, ext) = match nome.rsplit_once('.') {
            Some((b, e)) => (b.to_owned(), format!(".{e}")),
            None => (nome.clone(), String::new()),
        };
        let mut n = 1;
        while caminho.exists() {
            caminho = pasta.join(format!("{base} ({n}){ext}"));
            n += 1;
        }
    }
    std::fs::write(&caminho, bytes)?;
    Ok(caminho)
}

/// Nome sem separador de pasta nem caracteres de controle (o nome vem de quem mandou).
pub(crate) fn nome_seguro(nome: &str) -> String {
    let limpo: String = nome
        .chars()
        .map(|c| {
            if c == '/' || c == '\\' || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    let limpo = limpo.trim_start_matches('.').trim();
    if limpo.is_empty() {
        "arquivo".into()
    } else {
        limpo.chars().take(180).collect()
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn nome_nao_sai_da_pasta() {
        assert_eq!(nome_seguro("../../etc/passwd"), "_.._etc_passwd");
        assert_eq!(nome_seguro(".bashrc"), "bashrc");
        assert_eq!(nome_seguro(""), "arquivo");
        assert_eq!(nome_seguro("relatório.pdf"), "relatório.pdf");
    }
}
