//! As contas que existem na pasta de dados.

use std::io;
use std::path::{Path, PathBuf};

use thiserror::Error;

use zap_regras::agente::{self, ErroConta, Politica};
use zap_regras::contas::{self, ErroContas, PASTA_CONTAS, PESSOAL, nome_valido};

/// Falha ao ler ou gravar o `conta.toml` de uma conta.
#[derive(Debug, Error)]
pub enum ErroArquivoConta {
    /// Nome de conta fora do formato.
    #[error(transparent)]
    Nome(#[from] ErroContas),
    /// O arquivo não pôde ser lido ou gravado.
    #[error("{}: {origem}", caminho.display())]
    Io {
        caminho: PathBuf,
        #[source]
        origem: io::Error,
    },
    /// O conteúdo não é uma configuração de conta válida.
    #[error("{}: {origem}", caminho.display())]
    Conta {
        caminho: PathBuf,
        #[source]
        origem: ErroConta,
    },
}

/// A política da conta `nome`, se ela for conta de agente; `None` para conta comum (sem
/// `conta.toml`).
///
/// # Errors
///
/// [`ErroArquivoConta`] com o caminho do arquivo.
pub fn ler_conta(raiz: &Path, nome: &str) -> Result<Option<Politica>, ErroArquivoConta> {
    let caminho = arquivo_da_conta(raiz, nome)?;
    let conteudo = match std::fs::read_to_string(&caminho) {
        Ok(conteudo) => conteudo,
        Err(erro) if erro.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(origem) => return Err(ErroArquivoConta::Io { caminho, origem }),
    };
    agente::ler(nome, &conteudo)
        .map(Some)
        .map_err(|origem| ErroArquivoConta::Conta { caminho, origem })
}

/// Grava a `politica` no `conta.toml` da conta `nome`, marcando-a como de agente. A gravação é
/// atômica (arquivo temporário na mesma pasta e troca), com permissão só do dono.
///
/// # Errors
///
/// [`ErroArquivoConta`] com o caminho do arquivo; a conta principal é recusada.
pub fn gravar_conta(raiz: &Path, nome: &str, politica: &Politica) -> Result<(), ErroArquivoConta> {
    let caminho = arquivo_da_conta(raiz, nome)?;
    if contas::e_principal(nome) {
        return Err(ErroArquivoConta::Conta {
            caminho,
            origem: ErroConta::Principal,
        });
    }
    let texto = agente::gravar(politica).map_err(|origem| ErroArquivoConta::Conta {
        caminho: caminho.clone(),
        origem,
    })?;
    trocar(&caminho, texto.as_bytes())
}

/// Devolve o `conta.toml` da conta `nome` ao `conteudo` de antes, tal como era (`None` tira a
/// marca), com a mesma troca atômica e permissão de [`gravar_conta`]. Serve para desfazer uma
/// mudança: o conteúdo não é conferido.
///
/// # Errors
///
/// [`ErroArquivoConta`] com o caminho do arquivo.
pub fn restaurar_conta(
    raiz: &Path,
    nome: &str,
    conteudo: Option<&[u8]>,
) -> Result<(), ErroArquivoConta> {
    match conteudo {
        Some(conteudo) => trocar(&arquivo_da_conta(raiz, nome)?, conteudo),
        None => desmarcar_conta(raiz, nome),
    }
}

/// Troca o `caminho` pelo `conteudo`: o temporário nasce 0600 na mesma pasta, então a troca é
/// atômica e ninguém lê a política pela metade.
fn trocar(caminho: &Path, conteudo: &[u8]) -> Result<(), ErroArquivoConta> {
    let io = |origem| ErroArquivoConta::Io {
        caminho: caminho.to_path_buf(),
        origem,
    };
    let pasta = caminho.parent().unwrap_or(Path::new("."));
    let mut temporario = tempfile::NamedTempFile::new_in(pasta).map_err(io)?;
    io::Write::write_all(&mut temporario, conteudo).map_err(io)?;
    // No disco antes da troca: uma queda logo depois não deixa o arquivo vazio.
    temporario.as_file().sync_all().map_err(io)?;
    temporario.persist(caminho).map_err(|e| io(e.error))?;
    Ok(())
}

/// Tira a marca de agente da conta `nome`; sem marca, não faz nada.
///
/// # Errors
///
/// [`ErroArquivoConta`] com o caminho do arquivo.
pub fn desmarcar_conta(raiz: &Path, nome: &str) -> Result<(), ErroArquivoConta> {
    let caminho = arquivo_da_conta(raiz, nome)?;
    match std::fs::remove_file(&caminho) {
        Err(erro) if erro.kind() != io::ErrorKind::NotFound => Err(ErroArquivoConta::Io {
            caminho,
            origem: erro,
        }),
        _ => Ok(()),
    }
}

/// As contas de agente em `raiz`, em ordem alfabética, com a política de cada uma.
///
/// # Errors
///
/// A falha ao listar as contas ou ao ler o `conta.toml` de qualquer uma delas.
pub fn contas_de_agente(raiz: &Path) -> Result<Vec<(String, Politica)>, ErroArquivoConta> {
    let mut saida = Vec::new();
    for (nome, lida) in papeis_das_contas(raiz)? {
        if let Some(politica) = lida? {
            saida.push((nome, politica));
        }
    }
    Ok(saida)
}

/// A leitura do `conta.toml` de uma conta: `None` é conta comum, `Some` é conta de agente.
pub type LeituraConta = Result<Option<Politica>, ErroArquivoConta>;

/// As contas de `raiz`, na ordem de [`listar_contas`], cada uma com a leitura do `conta.toml`
/// dela: quem chama decide o que fazer com o arquivo inválido. A principal nunca é de agente e
/// não lê o disco.
///
/// # Errors
///
/// A falha ao listar as contas.
pub fn papeis_das_contas(raiz: &Path) -> Result<Vec<(String, LeituraConta)>, ErroArquivoConta> {
    let nomes = listar_contas(raiz).map_err(|origem| ErroArquivoConta::Io {
        caminho: raiz.join(PASTA_CONTAS),
        origem,
    })?;
    Ok(nomes
        .into_iter()
        .map(|nome| {
            let lida = if contas::e_principal(&nome) {
                Ok(None)
            } else {
                ler_conta(raiz, &nome)
            };
            (nome, lida)
        })
        .collect())
}

/// O `conta.toml` da conta `nome`, na pasta dela.
///
/// # Errors
///
/// [`ErroArquivoConta::Nome`] quando o nome não é de conta.
pub fn arquivo_da_conta(raiz: &Path, nome: &str) -> Result<PathBuf, ErroArquivoConta> {
    Ok(contas::pasta(raiz, nome)?.join(agente::ARQUIVO))
}

/// Os nomes das contas em `raiz`: a pessoal primeiro e depois as de `contas/`, em ordem
/// alfabética.
///
/// # Errors
///
/// A falha ao ler `contas/`; a pasta que não existe é só a conta pessoal.
pub fn listar_contas(raiz: &Path) -> io::Result<Vec<String>> {
    let mut outras = Vec::new();
    match std::fs::read_dir(raiz.join(PASTA_CONTAS)) {
        Ok(pastas) => {
            for pasta in pastas {
                let pasta = pasta?;
                if let Ok(nome) = pasta.file_name().into_string()
                    && nome_valido(&nome)
                    && nome != PESSOAL
                    && pasta.file_type()?.is_dir()
                {
                    outras.push(nome);
                }
            }
        }
        Err(erro) if erro.kind() == io::ErrorKind::NotFound => {}
        Err(erro) => return Err(erro),
    }
    outras.sort();
    outras.insert(0, PESSOAL.to_owned());
    Ok(outras)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    fn politica(dono: &str) -> Politica {
        Politica::nova(dono, &[], &["120363000000000001@g.us".to_owned()]).expect("política")
    }

    #[test]
    fn conta_marcada_e_lida_de_volta_e_desmarcada() {
        let raiz = tempfile::tempdir().expect("pasta");
        fs::create_dir_all(raiz.path().join("contas/loja")).expect("pasta da conta");
        assert_eq!(ler_conta(raiz.path(), "loja").expect("sem arquivo"), None);
        let p = politica("5511900000001");
        gravar_conta(raiz.path(), "loja", &p).expect("gravada");
        let arquivo = raiz.path().join("contas/loja/conta.toml");
        let modo = fs::metadata(&arquivo)
            .expect("arquivo")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(modo, 0o600, "só o dono lê a política");
        assert_eq!(ler_conta(raiz.path(), "loja").expect("lida"), Some(p));
        desmarcar_conta(raiz.path(), "loja").expect("desmarcada");
        assert!(!arquivo.exists());
        assert_eq!(ler_conta(raiz.path(), "loja").expect("sem arquivo"), None);
        desmarcar_conta(raiz.path(), "loja").expect("desmarcar de novo não falha");
    }

    #[test]
    fn restaurar_volta_o_conteudo_de_antes_so_para_o_dono() {
        let raiz = tempfile::tempdir().expect("pasta");
        fs::create_dir_all(raiz.path().join("contas/loja")).expect("pasta da conta");
        let arquivo = raiz.path().join("contas/loja/conta.toml");
        // O de antes pode ser inválido: volta tal como era.
        let anterior = b"tipo = \"outro\"\n";
        restaurar_conta(raiz.path(), "loja", Some(anterior)).expect("restaurada");
        assert_eq!(fs::read(&arquivo).expect("arquivo"), anterior);
        let modo = fs::metadata(&arquivo)
            .expect("arquivo")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(modo, 0o600, "só o dono lê a política");
        restaurar_conta(raiz.path(), "loja", None).expect("sem marca");
        assert!(!arquivo.exists());
    }

    #[test]
    fn so_as_contas_marcadas_sao_de_agente() {
        let raiz = tempfile::tempdir().expect("pasta");
        for nome in ["loja", "agentes", "familia"] {
            fs::create_dir_all(raiz.path().join("contas").join(nome)).expect("pasta da conta");
        }
        gravar_conta(raiz.path(), "loja", &politica("5511900000002")).expect("loja");
        gravar_conta(raiz.path(), "agentes", &politica("5511900000001")).expect("agentes");
        let nomes: Vec<String> = contas_de_agente(raiz.path())
            .expect("lista")
            .into_iter()
            .map(|(nome, _)| nome)
            .collect();
        assert_eq!(nomes, ["agentes", "loja"]);
    }

    #[test]
    fn principal_e_arquivo_invalido_sao_recusados_com_o_caminho() {
        let raiz = tempfile::tempdir().expect("pasta");
        assert!(gravar_conta(raiz.path(), "pessoal", &politica("5511900000001")).is_err());
        fs::create_dir_all(raiz.path().join("contas/loja")).expect("pasta da conta");
        fs::write(raiz.path().join("contas/loja/conta.toml"), "tipo = \"bot\"").expect("arquivo");
        let erro = ler_conta(raiz.path(), "loja")
            .expect_err("tipo inválido")
            .to_string();
        assert!(erro.contains("contas/loja/conta.toml"), "{erro}");
        assert!(
            contas_de_agente(raiz.path()).is_err(),
            "arquivo inválido não some da lista"
        );
    }

    #[test]
    fn sem_outras_contas_so_a_pessoal() {
        let raiz = tempfile::tempdir().expect("pasta");
        assert_eq!(listar_contas(raiz.path()).expect("lista"), ["pessoal"]);
    }

    #[test]
    fn lista_as_pastas_com_nome_de_conta() {
        let raiz = tempfile::tempdir().expect("pasta");
        let contas = raiz.path().join("contas");
        for nome in ["loja", "agentes", "Cópia de loja", "pessoal"] {
            fs::create_dir_all(contas.join(nome)).expect("pasta da conta");
        }
        fs::write(contas.join("anotacao"), "").expect("arquivo");
        assert_eq!(
            listar_contas(raiz.path()).expect("lista"),
            ["pessoal", "agentes", "loja"]
        );
    }
}
