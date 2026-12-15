//! Pastas e arquivos de cada conta: a pasta de dados pela especificação XDG, os arquivos dentro
//! dela e o arquivo da chave do histórico.

use std::fs::{self, DirBuilder};
use std::io;
use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};

use zap_regras::contas::{self, ErroContas};
use zap_servico::Configuracao;

/// Os arquivos de uma conta, todos na pasta dela.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Caminhos {
    pub(crate) pasta: PathBuf,
    pub(crate) historico: PathBuf,
    pub(crate) socket: PathBuf,
}

/// A pasta de dados do usuário: `$XDG_DATA_HOME/zap`, ou `~/.local/share/zap` quando a variável
/// falta ou não é um caminho absoluto (a especificação manda ignorar o relativo).
pub(crate) fn pasta_dados(ambiente: &dyn Fn(&str) -> Option<String>) -> PathBuf {
    pasta_xdg(ambiente, "XDG_DATA_HOME", &[".local", "share"])
}

/// O arquivo da chave do histórico, uma só para todas as contas: `$XDG_CONFIG_HOME/zap/chave`, ou
/// `~/.config/zap/chave`, com a mesma regra da pasta de dados.
pub(crate) fn caminho_chave(ambiente: &dyn Fn(&str) -> Option<String>) -> PathBuf {
    pasta_xdg(ambiente, "XDG_CONFIG_HOME", &[".config"]).join("chave")
}

/// O `config.toml` do usuário, ao lado da chave.
pub(crate) fn caminho_configuracao(ambiente: &dyn Fn(&str) -> Option<String>) -> PathBuf {
    pasta_xdg(ambiente, "XDG_CONFIG_HOME", &[".config"]).join(Configuracao::ARQUIVO)
}

/// Os arquivos da `conta` (a `pessoal` na raiz, as outras em `contas/<nome>`).
///
/// # Errors
///
/// [`ErroContas::NomeInvalido`] para um nome que não serve de conta.
pub(crate) fn caminhos_conta(raiz: &Path, conta: &str) -> Result<Caminhos, ErroContas> {
    Ok(caminhos(contas::pasta(raiz, conta)?))
}

/// Os arquivos numa pasta.
pub(crate) fn caminhos(pasta: PathBuf) -> Caminhos {
    Caminhos {
        historico: pasta.join("historico.db"),
        socket: pasta.join(contas::ARQUIVO_SOCKET),
        pasta,
    }
}

/// Cria a pasta (e as de cima) e a deixa só para o dono.
///
/// # Errors
///
/// A falha do sistema ao criar ou ao acertar a permissão.
pub(crate) fn garantir_pasta(pasta: &Path) -> io::Result<()> {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(pasta)?;
    fs::set_permissions(pasta, fs::Permissions::from_mode(0o700))
}

fn pasta_xdg(
    ambiente: &dyn Fn(&str) -> Option<String>,
    variavel: &str,
    padrao: &[&str],
) -> PathBuf {
    let base = ambiente(variavel)
        .map(PathBuf::from)
        .filter(|base| base.is_absolute())
        .unwrap_or_else(|| {
            padrao.iter().fold(
                PathBuf::from(ambiente("HOME").unwrap_or_default()),
                |p, parte| p.join(parte),
            )
        });
    base.join("zap")
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::path::PathBuf;

    use super::{caminho_chave, caminhos_conta, pasta_dados};

    fn ambiente(pares: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let mapa: HashMap<String, String> = pares
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        move |chave| mapa.get(chave).cloned()
    }

    #[test]
    fn pasta_dados_usa_xdg_data_home() {
        let ambiente = ambiente(&[("XDG_DATA_HOME", "/dados"), ("HOME", "/casa")]);
        assert_eq!(pasta_dados(&ambiente), PathBuf::from("/dados/zap"));
    }

    #[test]
    fn pasta_dados_sem_xdg_usa_local_share() {
        let ambiente = ambiente(&[("HOME", "/casa")]);
        assert_eq!(
            pasta_dados(&ambiente),
            PathBuf::from("/casa/.local/share/zap")
        );
    }

    #[test]
    fn pasta_dados_ignora_xdg_relativo() {
        let ambiente = ambiente(&[("XDG_DATA_HOME", "relativo"), ("HOME", "/casa")]);
        assert_eq!(
            pasta_dados(&ambiente),
            PathBuf::from("/casa/.local/share/zap")
        );
    }

    #[test]
    fn chave_fica_na_pasta_de_configuracao_xdg() {
        let com_xdg = ambiente(&[("XDG_CONFIG_HOME", "/conf"), ("HOME", "/casa")]);
        let sem_xdg = ambiente(&[("XDG_CONFIG_HOME", "conf"), ("HOME", "/casa")]);
        assert_eq!(caminho_chave(&com_xdg), PathBuf::from("/conf/zap/chave"));
        assert_eq!(
            caminho_chave(&sem_xdg),
            PathBuf::from("/casa/.config/zap/chave")
        );
    }

    #[test]
    fn conta_dos_agentes_tem_pasta_propria_e_nome_invalido_falha() {
        let agentes = caminhos_conta(&PathBuf::from("/d"), "agentes").expect("agentes");
        let pessoal = caminhos_conta(&PathBuf::from("/d"), "pessoal").expect("pessoal");
        assert_eq!(agentes.socket, PathBuf::from("/d/contas/agentes/zap.sock"));
        assert_eq!(pessoal.historico, PathBuf::from("/d/historico.db"));
        let erro = caminhos_conta(&PathBuf::from("/d"), "../outra").expect_err("conta inválida");
        assert!(erro.to_string().starts_with("nome de conta inválido"));
    }
}
