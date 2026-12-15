//! O cache de mídia em disco: nomes, abertura, gravação atômica e limpeza pelo uso. As funções
//! são síncronas e rodam no pool de bloqueio do tokio, por [`bloqueio`].

use std::collections::HashSet;
use std::fs::{self, File};
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use super::ErroMidia;
use crate::arquivo::{self, ARQUIVO};
use crate::tarefa;

/// Arquivos usados há menos que isso ficam fora da limpeza (podem estar sendo servidos).
const USO_RECENTE: Duration = Duration::from_secs(60);

/// Prefixo do temporário de um download.
pub(super) const BAIXANDO: &str = "baixando";

/// Prefixo do temporário de [`super::Midias::guardar`].
pub(super) const GUARDANDO: &str = "guardando";

/// O [`tarefa::bloqueio`] do cache: a falha e o cancelamento viram [`ErroMidia::Disco`].
pub(super) async fn bloqueio<T, F>(f: F) -> Result<T, ErroMidia>
where
    T: Send + 'static,
    F: FnOnce() -> io::Result<T> + Send + 'static,
{
    tarefa::bloqueio(f)
        .await
        .unwrap_or_else(|| {
            Err(io::Error::other(
                "o acesso ao cache de mídia foi cancelado com o serviço encerrando",
            ))
        })
        .map_err(|erro| ErroMidia::Disco(Arc::new(erro)))
}

/// Se o nome é o de um arquivo do cache: o SHA-256 em hexadecimal minúsculo. É também o que
/// impede um nome vindo de fora de virar caminho arbitrário.
pub(super) fn nome_valido(nome: &str) -> bool {
    nome.len() == 64 && nome.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Abre o arquivo do cache e renova o uso dele; `None` quando ele não está no cache.
pub(super) fn abrir(caminho: &Path, agora: SystemTime) -> io::Result<Option<File>> {
    match File::open(caminho) {
        Ok(arquivo) => {
            // O uso só ordena a limpeza: falhar em renovar não impede servir o arquivo.
            if let Err(erro) = arquivo.set_modified(agora) {
                log::debug!("uso de {} não renovado: {erro}", caminho.display());
            }
            Ok(Some(arquivo))
        }
        Err(erro) if erro.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(erro) => Err(erro),
    }
}

/// Põe o download terminado no cache: só para o dono, com o uso marcado e o nome final. A
/// permissão não depende de como o motor criou o arquivo.
pub(super) fn publicar(temporario: &Path, caminho: &Path, agora: SystemTime) -> io::Result<()> {
    let arquivo = File::options().write(true).open(temporario)?;
    arquivo.set_permissions(fs::Permissions::from_mode(ARQUIVO))?;
    arquivo.set_modified(agora)?;
    drop(arquivo);
    fs::rename(temporario, caminho)
}

/// Apaga os arquivos menos usados até o cache caber em `limite`, sem tocar em `manter` nem nos
/// usados no último minuto. Falhas de leitura e de remoção pulam o arquivo.
///
/// Apaga também os temporários abandonados por um processo morto ou por uma gravação que falhou,
/// que ficariam fora do teto; os dos downloads `em_andamento` (pelo nome do arquivo) ficam.
pub(super) fn limpar(
    pasta: &Path,
    limite: u64,
    manter: &Path,
    agora: SystemTime,
    em_andamento: &HashSet<String>,
) {
    arquivo::varrer(pasta, &[BAIXANDO, GUARDANDO], agora, |resto| {
        resto
            .get(..64)
            .is_some_and(|nome| em_andamento.contains(nome))
    });
    let Ok(entradas) = fs::read_dir(pasta) else {
        return;
    };
    let mut arquivos = Vec::new();
    let mut total = 0u64;
    for entrada in entradas {
        let Ok(entrada) = entrada else { continue };
        if !entrada.file_name().to_str().is_some_and(nome_valido) {
            continue;
        }
        let Ok(dados) = entrada.metadata() else {
            continue;
        };
        if !dados.is_file() {
            continue;
        }
        total += dados.len();
        let uso = dados.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        arquivos.push((entrada.path(), dados.len(), uso));
    }
    if total <= limite {
        return;
    }
    arquivos.sort_by_key(|&(_, _, uso)| uso);
    for (caminho, tamanho, uso) in arquivos {
        if total <= limite {
            return;
        }
        // Uso no futuro (relógio que voltou) conta como recente.
        let recente = agora
            .duration_since(uso)
            .map_or(true, |idade| idade < USO_RECENTE);
        if caminho == manter || recente {
            continue;
        }
        if fs::remove_file(&caminho).is_ok() {
            total -= tamanho;
        }
    }
}

/// Apaga todos os arquivos da pasta menos os temporários (nome com ponto). Falhas são ignoradas.
pub(super) fn limpar_tudo(pasta: &Path) {
    let Ok(entradas) = fs::read_dir(pasta) else {
        return;
    };
    for entrada in entradas {
        let Ok(entrada) = entrada else { continue };
        let temporario = entrada.file_name().to_string_lossy().starts_with('.');
        let arquivo = entrada.file_type().is_ok_and(|tipo| tipo.is_file());
        if arquivo && !temporario {
            // Sem o arquivo, a próxima busca baixa de novo; falhar aqui só deixa ele no cache.
            let _ = fs::remove_file(entrada.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nome_do_cache_e_o_hash_em_hexadecimal_minusculo() {
        let hash = "aabbccddeeff000102030405060708090a0b0c0d0e0f10111213141516171819";
        assert!(nome_valido(hash));
        assert!(!nome_valido(&hash.to_uppercase()));
        assert!(!nome_valido(&hash[1..]));
        assert!(!nome_valido("../../../../etc/passwd"));
    }

    #[test]
    fn limpeza_poupa_o_usado_no_ultimo_minuto() {
        let pasta = tempfile::tempdir().expect("pasta");
        let agora = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let recente = pasta.path().join("a".repeat(64));
        let antigo = pasta.path().join("b".repeat(64));
        let manter = pasta.path().join("c".repeat(64));
        for (caminho, uso) in [
            (&recente, agora - Duration::from_secs(30)),
            (&antigo, agora - Duration::from_secs(3600)),
            (&manter, agora - Duration::from_secs(7200)),
        ] {
            fs::write(caminho, b"0123456789").expect("gravar");
            File::options()
                .write(true)
                .open(caminho)
                .and_then(|f| f.set_modified(uso))
                .expect("uso");
        }

        limpar(pasta.path(), 0, &manter, agora, &HashSet::new());

        assert!(recente.exists(), "usado há 30 s fica");
        assert!(!antigo.exists(), "usado há 1 h sai");
        assert!(manter.exists(), "o recém-gravado fica");
    }
}
