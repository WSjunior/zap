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

/// A pasta de dados de um comando e, junto dela, a chave do histórico e o `config.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Pastas {
    pub(crate) raiz: PathBuf,
    pub(crate) chave: PathBuf,
    pub(crate) config: PathBuf,
}

/// As pastas pelo `--data` (`data`). Sem ele, a de dados é a [`pasta_dados`], e a chave (uma só
/// para todas as contas) e o `config.toml` ficam em `$XDG_CONFIG_HOME/zap`, ou `~/.config/zap`, com a
/// mesma regra (no Windows, `%APPDATA%\zap`). Com ele, os três ficam na pasta informada.
pub(crate) fn pastas(data: Option<PathBuf>, ambiente: &dyn Fn(&str) -> Option<String>) -> Pastas {
    let configuracao = data
        .clone()
        .unwrap_or_else(|| pasta_xdg(ambiente, "XDG_CONFIG_HOME", "APPDATA", &[".config"]));
    Pastas {
        chave: configuracao.join("chave"),
        config: configuracao.join(Configuracao::ARQUIVO),
        raiz: data.unwrap_or_else(|| pasta_dados(ambiente)),
    }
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

    use super::{caminhos_conta, pasta_dados, pastas};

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
        assert_eq!(
            pastas(None, &com_xdg).chave,
            PathBuf::from("/conf/zap/chave")
        );
        assert_eq!(
            pastas(None, &sem_xdg).chave,
            PathBuf::from("/casa/.config/zap/chave")
        );
    }

    /// Uma instalação à parte (a do Hangar) não usa a chave nem o `config.toml` da pessoa.
    #[test]
    fn chave_e_configuracao_seguem_a_pasta_de_dados_informada() {
        let ambiente = ambiente(&[("XDG_CONFIG_HOME", "/conf"), ("HOME", "/casa")]);
        let outra = pastas(Some(PathBuf::from("/outra/zap")), &ambiente);
        assert_eq!(outra.raiz, PathBuf::from("/outra/zap"));
        assert_eq!(outra.chave, PathBuf::from("/outra/zap/chave"));
        assert_eq!(outra.config, PathBuf::from("/outra/zap/config.toml"));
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
