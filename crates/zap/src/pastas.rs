//! Pastas e arquivos de cada conta: a pasta de dados pela especificação XDG, os arquivos dentro
//! dela e o arquivo da chave do histórico.

use std::fs::DirBuilder;
use std::io;
#[cfg(unix)]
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
/// falta ou não é um caminho absoluto (a especificação manda ignorar o relativo). No Windows,
/// `%LOCALAPPDATA%\zap`.
pub(crate) fn pasta_dados(ambiente: &dyn Fn(&str) -> Option<String>) -> PathBuf {
    pasta_xdg(
        ambiente,
        "XDG_DATA_HOME",
        "LOCALAPPDATA",
        &[".local", "share"],
    )
}

/// O arquivo da chave do histórico, uma só para todas as contas: `$XDG_CONFIG_HOME/zap/chave`, ou
/// `~/.config/zap/chave`, com a mesma regra da pasta de dados (no Windows, `%APPDATA%\zap\chave`).
/// Com `--data` (`data`), na própria pasta de dados.
pub(crate) fn caminho_chave(
    data: Option<&Path>,
    ambiente: &dyn Fn(&str) -> Option<String>,
) -> PathBuf {
    pasta_configuracao(data, ambiente).join("chave")
}

/// O `config.toml` do usuário, ao lado da chave.
pub(crate) fn caminho_configuracao(
    data: Option<&Path>,
    ambiente: &dyn Fn(&str) -> Option<String>,
) -> PathBuf {
    pasta_configuracao(data, ambiente).join(Configuracao::ARQUIVO)
}

fn pasta_configuracao(data: Option<&Path>, ambiente: &dyn Fn(&str) -> Option<String>) -> PathBuf {
    data.map_or_else(
        || pasta_xdg(ambiente, "XDG_CONFIG_HOME", "APPDATA", &[".config"]),
        Path::to_path_buf,
    )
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
/// No Windows a pasta herda a permissão da pasta do usuário.
pub(crate) fn garantir_pasta(pasta: &Path) -> io::Result<()> {
    let mut criar = DirBuilder::new();
    criar.recursive(true);
    #[cfg(unix)]
    criar.mode(0o700);
    criar.create(pasta)?;
    #[cfg(unix)]
    std::fs::set_permissions(pasta, std::fs::Permissions::from_mode(0o700))?;
    Ok(())
}

/// A pasta `zap` em `variavel` (XDG) ou, sem ela, no `padrao` dentro do `HOME`. No Windows, em
/// `windows` (a pasta do perfil) e nunca no XDG: a chave e o endereço da API não têm permissão
/// própria lá e dependem de a pasta ser do perfil, que só o usuário lê.
fn pasta_xdg(
    ambiente: &dyn Fn(&str) -> Option<String>,
    variavel: &str,
    windows: &str,
    padrao: &[&str],
) -> PathBuf {
    let absoluta = |nome: &str| {
        ambiente(nome)
            .map(PathBuf::from)
            .filter(|base| base.is_absolute())
    };
    let base = absoluta(if cfg!(windows) { windows } else { variavel }).unwrap_or_else(|| {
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

    use super::{caminho_chave, caminho_configuracao, caminhos_conta, pasta_dados};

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
        assert_eq!(caminho_chave(None, &com_xdg), PathBuf::from("/conf/zap/chave"));
        assert_eq!(
            caminho_chave(None, &sem_xdg),
            PathBuf::from("/casa/.config/zap/chave")
        );
    }

    /// Uma instalação à parte (a do Hangar) não usa a chave nem o `config.toml` da pessoa.
    #[test]
    fn chave_e_configuracao_seguem_a_pasta_de_dados_informada() {
        let ambiente = ambiente(&[("XDG_CONFIG_HOME", "/conf"), ("HOME", "/casa")]);
        let data = PathBuf::from("/outra/zap");
        assert_eq!(
            caminho_chave(Some(&data), &ambiente),
            PathBuf::from("/outra/zap/chave")
        );
        assert_eq!(
            caminho_configuracao(Some(&data), &ambiente),
            PathBuf::from("/outra/zap/config.toml")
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
