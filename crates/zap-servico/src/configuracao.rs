//! O `config.toml` do usuário (`$XDG_CONFIG_HOME/zap/config.toml`), opcional. O modelo comentado é
//! o `config.exemplo.toml` do repositório.

use std::io::ErrorKind;
use std::path::Path;

use jiff::tz::TimeZone;
use serde::Deserialize;
use thiserror::Error;

/// Falha ao ler o `config.toml`. Arquivo ausente não é falha.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum ErroConfiguracao {
    /// O arquivo existe e não pôde ser lido.
    #[error("config.toml ilegível: {0}")]
    Leitura(#[from] std::io::Error),
    /// O arquivo não é TOML ou não segue o formato.
    #[error("config.toml inválido: {0}")]
    Formato(#[from] toml::de::Error),
    /// O fuso não existe na base de fusos.
    #[error("config.toml inválido: fuso {0:?} desconhecido")]
    Fuso(String),
}

/// A configuração do usuário, já conferida.
#[derive(Debug, Clone)]
pub struct Configuracao {
    /// O fuso da agenda e dos horários mostrados: o do arquivo ou o do sistema.
    pub fuso: TimeZone,
}

impl Default for Configuracao {
    fn default() -> Self {
        Self {
            fuso: TimeZone::system(),
        }
    }
}

/// O arquivo como foi escrito.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
struct Arquivo {
    fuso: Option<String>,
}

impl Configuracao {
    /// Nome do arquivo na pasta de configuração.
    pub const ARQUIVO: &str = "config.toml";

    /// Lê e confere o arquivo; ausente, a configuração padrão.
    ///
    /// # Errors
    ///
    /// [`ErroConfiguracao`] quando o arquivo existe e não pode ser lido, não é TOML, tem campo
    /// desconhecido ou um valor inválido.
    pub fn ler(caminho: &Path) -> Result<Self, ErroConfiguracao> {
        let texto = match std::fs::read_to_string(caminho) {
            Ok(texto) => texto,
            Err(erro) if erro.kind() == ErrorKind::NotFound => return Ok(Self::default()),
            Err(erro) => return Err(erro.into()),
        };
        let arquivo: Arquivo = toml::from_str(&texto)?;
        let fuso = match arquivo.fuso {
            Some(nome) => TimeZone::get(&nome).map_err(|_| ErroConfiguracao::Fuso(nome))?,
            None => TimeZone::system(),
        };
        Ok(Self { fuso })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ler(conteudo: &str) -> Result<Configuracao, ErroConfiguracao> {
        let pasta = tempfile::tempdir().expect("pasta");
        let caminho = pasta.path().join(Configuracao::ARQUIVO);
        std::fs::write(&caminho, conteudo).expect("config.toml");
        Configuracao::ler(&caminho)
    }

    /// O exemplo do repositório é um arquivo válido, com todos os campos.
    #[test]
    fn o_exemplo_do_repositorio_vale() {
        let exemplo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config.exemplo.toml");
        let config = Configuracao::ler(&exemplo).expect("exemplo");
        assert_eq!(config.fuso.iana_name(), Some("America/Sao_Paulo"));
    }

    #[test]
    fn valor_errado_diz_onde_esta() {
        for (conteudo, trecho) in [
            (
                "fuso = \"Marte/Olimpo\"",
                "fuso \"Marte/Olimpo\" desconhecido",
            ),
            ("[hermes]\ndono = \"x\"", "hermes"),
            ("fuso = ", "config.toml inválido"),
        ] {
            let erro = ler(conteudo).expect_err(conteudo).to_string();
            assert!(erro.contains(trecho), "{conteudo}: {erro}");
        }
    }
}
