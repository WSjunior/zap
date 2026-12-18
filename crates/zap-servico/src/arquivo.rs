//! Arquivos gravados de forma atômica nas pastas da conta (o cache de mídia e as fotos): o
//! temporário de cada gravação, a gravação só para o dono e a varredura dos temporários
//! abandonados.

use std::fs::{self, File};
use std::io::{self, Write};
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use jiff::Timestamp;

/// Permissão dos arquivos: só o dono lê e escreve.
#[cfg(unix)]
const ARQUIVO: u32 = 0o600;

/// Permissão das pastas: só o dono entra.
#[cfg(unix)]
const PASTA: u32 = 0o700;

/// Parado há mais que isso, o temporário que ninguém usa é sobra de uma gravação que não
/// terminou (processo morto, disco cheio).
const ABANDONO: Duration = Duration::from_secs(3600);

/// Contador dos temporários do processo.
static TEMPORARIOS: AtomicU64 = AtomicU64::new(0);

/// O temporário de uma gravação, apagado ao soltar: a gravação que falha ou é cancelada não deixa
/// sobra. Depois do `rename`, o caminho já não existe e soltar não apaga nada.
pub(crate) struct Temporario(PathBuf);

impl Temporario {
    /// Um temporário de `nome` em `pasta` que nenhuma outra gravação usa:
    /// `.<prefixo>-<nome>.<processo>-<número>`. Duas gravações do mesmo arquivo ao mesmo tempo
    /// escrevem cada uma no seu, e a que termina por último fica.
    pub(crate) fn em(pasta: &Path, prefixo: &str, nome: &str) -> Self {
        let numero = TEMPORARIOS.fetch_add(1, Ordering::Relaxed);
        Self(pasta.join(format!(".{prefixo}-{nome}.{}-{numero}", std::process::id())))
    }

    /// Cria o arquivo de um temporário novo de `nome` em `pasta`, só para o dono.
    pub(crate) fn criar(pasta: &Path, prefixo: &str, nome: &str) -> io::Result<(Self, File)> {
        loop {
            let temporario = Self::em(pasta, prefixo, nome);
            let mut opcoes = File::options();
            opcoes.write(true).create_new(true);
            #[cfg(unix)]
            opcoes.mode(ARQUIVO);
            match opcoes.open(&temporario.0) {
                Ok(arquivo) => {
                    // O `mode` passa pela umask; a permissão final não depende dela.
                    so_do_dono(&arquivo)?;
                    return Ok((temporario, arquivo));
                }
                // Sobra de um processo morto com o mesmo número: soltá-la a apaga, e o próximo
                // número serve.
                Err(erro) if erro.kind() == io::ErrorKind::AlreadyExists => {}
                Err(erro) => return Err(erro),
            }
        }
    }

    pub(crate) fn caminho(&self) -> &Path {
        &self.0
    }
}

impl Drop for Temporario {
    fn drop(&mut self) {
        // Depois do `rename`, o temporário já não existe; sem ele, nada a apagar.
        let _ = fs::remove_file(&self.0);
    }
}

/// Cria a pasta só para o dono, se ainda não existir.
pub(crate) fn criar_pasta(pasta: &Path) -> io::Result<()> {
    let mut criar = fs::DirBuilder::new();
    criar.recursive(true);
    #[cfg(unix)]
    criar.mode(PASTA);
    criar.create(pasta)
}

/// Deixa o arquivo só para o dono. No Windows ele já herda a permissão da pasta do usuário.
pub(crate) fn so_do_dono(arquivo: &File) -> io::Result<()> {
    #[cfg(unix)]
    arquivo.set_permissions(fs::Permissions::from_mode(ARQUIVO))?;
    #[cfg(windows)]
    let _ = arquivo;
    Ok(())
}

/// Grava `dados` em `caminho` de forma atômica e só para o dono, criando a pasta se faltar. Com
/// `uso`, a data de modificação fica nele.
pub(crate) fn gravar(
    caminho: &Path,
    prefixo: &str,
    dados: &[u8],
    uso: Option<SystemTime>,
) -> io::Result<()> {
    let pasta = caminho.parent().unwrap_or(Path::new("."));
    criar_pasta(pasta)?;
    let nome = caminho
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    let (temporario, mut arquivo) = Temporario::criar(pasta, prefixo, nome)?;
    arquivo.write_all(dados)?;
    if let Some(uso) = uso {
        arquivo.set_modified(uso)?;
    }
    drop(arquivo);
    fs::rename(temporario.caminho(), caminho)
}

/// Apaga os temporários `.<prefixo>-…` de `pasta` parados há mais de uma hora, menos aqueles cujo
/// resto do nome `em_uso` reconhece.
pub(crate) fn varrer(
    pasta: &Path,
    prefixos: &[&str],
    agora: SystemTime,
    em_uso: impl Fn(&str) -> bool,
) {
    let Ok(entradas) = fs::read_dir(pasta) else {
        return;
    };
    for entrada in entradas {
        let Ok(entrada) = entrada else { continue };
        let nome = entrada.file_name();
        let Some(resto) = nome.to_str().and_then(|nome| {
            let nome = nome.strip_prefix('.')?;
            prefixos
                .iter()
                .find_map(|prefixo| nome.strip_prefix(prefixo)?.strip_prefix('-'))
        }) else {
            continue;
        };
        if em_uso(resto) {
            continue;
        }
        let abandonado = entrada
            .metadata()
            .and_then(|dados| dados.modified())
            .is_ok_and(|uso| {
                agora
                    .duration_since(uso)
                    .is_ok_and(|idade| idade > ABANDONO)
            });
        if abandonado {
            // Se não sair agora, sai na próxima varredura.
            let _ = fs::remove_file(entrada.path());
        }
    }
}

/// O instante do relógio do serviço como data de arquivo. Antes de 1970 não acontece com o
/// relógio do sistema; vira a época.
pub(crate) fn instante(agora: Timestamp) -> SystemTime {
    let segundos = u64::try_from(agora.as_second()).unwrap_or_default();
    let nanos = u32::try_from(agora.subsec_nanosecond()).unwrap_or_default();
    SystemTime::UNIX_EPOCH + Duration::new(segundos, nanos)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gravacao_nao_mexe_no_temporario_de_outra_do_mesmo_arquivo() {
        let pasta = tempfile::tempdir().expect("pasta");
        let caminho = pasta.path().join("F1.jpg");
        let (outra, mut arquivo) =
            Temporario::criar(pasta.path(), "gravando", "F1.jpg").expect("outra gravação");
        arquivo.write_all(b"metade").expect("escrever");

        gravar(&caminho, "gravando", b"inteira", None).expect("gravar");

        assert_eq!(fs::read(&caminho).expect("final"), b"inteira");
        assert_eq!(
            fs::read(outra.caminho()).expect("a outra gravação continua com o temporário dela"),
            b"metade"
        );
    }

    #[test]
    fn gravacao_que_falha_nao_deixa_temporario() {
        let pasta = tempfile::tempdir().expect("pasta");
        let caminho = pasta.path().join("F1.jpg");
        // Um diretório com conteúdo no lugar do arquivo final faz o `rename` falhar.
        fs::create_dir_all(caminho.join("ocupado")).expect("diretório no caminho");

        let resultado = gravar(&caminho, "gravando", b"inteira", None);

        assert!(resultado.is_err(), "{resultado:?}");
        let sobras: Vec<_> = fs::read_dir(pasta.path())
            .expect("pasta")
            .map(|e| e.expect("entrada").file_name())
            .filter(|n| n.to_string_lossy().starts_with('.'))
            .collect();
        assert!(sobras.is_empty(), "temporários que sobraram: {sobras:?}");
    }

    #[test]
    fn varredura_apaga_so_o_temporario_abandonado() {
        let pasta = tempfile::tempdir().expect("pasta");
        let agora = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let abandonado = pasta.path().join(".gravando-F1.jpg.1-0");
        let recente = pasta.path().join(".gravando-F2.jpg.1-1");
        let em_uso = pasta.path().join(".baixando-aa.1-2");
        let outro = pasta.path().join(".outro-F3.jpg");
        for (caminho, idade) in [
            (&abandonado, 2 * 3600),
            (&recente, 10 * 60),
            (&em_uso, 2 * 3600),
            (&outro, 2 * 3600),
        ] {
            fs::write(caminho, b"x").expect("gravar");
            File::options()
                .write(true)
                .open(caminho)
                .and_then(|f| f.set_modified(agora - Duration::from_secs(idade)))
                .expect("idade");
        }

        varrer(pasta.path(), &["gravando", "baixando"], agora, |resto| {
            resto.starts_with("aa")
        });

        assert!(!abandonado.exists(), "parado há 2 h sai");
        assert!(recente.exists(), "parado há 10 min fica");
        assert!(em_uso.exists(), "o que está em uso fica");
        assert!(
            outro.exists(),
            "o que não é temporário destes prefixos fica"
        );
    }
}
