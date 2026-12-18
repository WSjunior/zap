//! A política da conta de agente: o `conta.toml` relido quando muda, antes de cada decisão de
//! autorização. Assim o `zap contas agente` e a tela mudam as listas sem reiniciar o serviço.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::SystemTime;

use zap_regras::agente::{self, Politica};

/// O que identifica uma versão do arquivo: a data de modificação, o inode e o tamanho (a data
/// tem a resolução grossa do relógio do núcleo; a gravação atômica troca o arquivo inteiro e o
/// inode, e a edição no lugar quase sempre muda o tamanho), ou o arquivo ausente.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Marca {
    Ausente,
    Presente(SystemTime, u64, u64),
}

/// De onde vem a política: o `conta.toml` da conta, ou uma fixa nos testes.
pub struct FontePolitica(Fonte);

enum Fonte {
    /// Uma política que nunca muda.
    Fixa(Politica),
    /// O `conta.toml` da conta, relido quando muda.
    Arquivo {
        arquivo: PathBuf,
        /// O nome da conta, que a leitura confere (a principal nunca é de agente).
        conta: String,
        guardada: Mutex<Guardada>,
    },
}

/// A última leitura: a marca do arquivo lido e a política (`None` quando ele não valia). Sem
/// marca, a próxima consulta lê de novo.
#[derive(Default)]
struct Guardada {
    marca: Option<Marca>,
    politica: Option<Politica>,
}

impl FontePolitica {
    /// A política do `conta.toml` da conta `conta` na pasta de dados `raiz`, lida na primeira
    /// consulta.
    ///
    /// # Errors
    ///
    /// [`zap_sock::ErroArquivoConta::Nome`] quando o nome não é de conta.
    pub fn da_conta(raiz: &Path, conta: &str) -> Result<Self, zap_sock::ErroArquivoConta> {
        Ok(Self(Fonte::Arquivo {
            arquivo: zap_sock::arquivo_da_conta(raiz, conta)?,
            conta: conta.to_owned(),
            guardada: Mutex::default(),
        }))
    }

    /// Uma política que nunca muda (testes e exemplos).
    pub fn fixa(politica: Politica) -> Self {
        Self(Fonte::Fixa(politica))
    }

    /// A política atual: relê o arquivo quando a marca muda. Arquivo ausente ou inválido nega
    /// tudo (`None`), com um aviso no log a cada versão nova dele; a falha transitória de leitura
    /// também nega, mas não fica guardada.
    pub(crate) async fn atual(&self) -> Option<Politica> {
        let (arquivo, conta, guardada) = match &self.0 {
            Fonte::Fixa(politica) => return Some(politica.clone()),
            Fonte::Arquivo {
                arquivo,
                conta,
                guardada,
            } => (arquivo, conta, guardada),
        };
        let travar = || guardada.lock().unwrap_or_else(PoisonError::into_inner);
        let marca = marca_de(arquivo).await;
        {
            let guardada = travar();
            if marca.is_some() && guardada.marca == marca {
                return guardada.politica.clone();
            }
        }
        let mut marca = marca;
        let politica = match marca {
            None => Err("sem acesso ao arquivo".to_owned()),
            Some(Marca::Ausente) => Err("conta sem marca de agente".to_owned()),
            Some(Marca::Presente(..)) => match tokio::fs::read_to_string(arquivo).await {
                Ok(texto) => agente::ler(conta, &texto).map_err(|erro| erro.to_string()),
                Err(erro) => {
                    marca = None;
                    Err(erro.to_string())
                }
            },
        };
        let politica = politica
            .inspect_err(|erro| log::warn!("{}: {erro}", arquivo.display()))
            .ok();
        *travar() = Guardada {
            marca,
            politica: politica.clone(),
        };
        politica
    }
}

/// A marca do arquivo; `None` quando a consulta falha por outro motivo que não a ausência (a
/// próxima consulta tenta de novo).
async fn marca_de(arquivo: &std::path::Path) -> Option<Marca> {
    match tokio::fs::metadata(arquivo).await {
        Ok(metadados) => Some(Marca::Presente(
            metadados.modified().ok()?,
            inode(&metadados),
            metadados.len(),
        )),
        Err(erro) if erro.kind() == std::io::ErrorKind::NotFound => Some(Marca::Ausente),
        Err(_) => None,
    }
}

/// O inode do arquivo, que muda quando ele é trocado por outro. No Windows fica zero, e a troca
/// aparece pela data e pelo tamanho.
#[cfg(unix)]
fn inode(metadados: &std::fs::Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt as _;
    metadados.ino()
}

#[cfg(windows)]
fn inode(_metadados: &std::fs::Metadata) -> u64 {
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    const DONO: &str = "5511900000001";
    const OUTRO: &str = "5511900000002";

    /// Troca o arquivo inteiro, como a gravação atômica do `zap`.
    fn trocar(arquivo: &std::path::Path, texto: &str) {
        let temporario = arquivo.with_extension("tmp");
        std::fs::write(&temporario, texto).expect("gravar");
        std::fs::rename(&temporario, arquivo).expect("trocar");
    }

    fn gravar(arquivo: &std::path::Path, dono: &str) {
        trocar(arquivo, &format!("tipo = \"agente\"\ndono = \"{dono}\"\n"));
    }

    #[tokio::test]
    async fn arquivo_trocado_vale_na_consulta_seguinte_e_o_invalido_nega() {
        let raiz = tempfile::tempdir().expect("pasta");
        let arquivo = zap_sock::arquivo_da_conta(raiz.path(), "bot").expect("caminho");
        std::fs::create_dir_all(arquivo.parent().expect("pasta da conta")).expect("pasta da conta");
        gravar(&arquivo, DONO);
        let fonte = FontePolitica::da_conta(raiz.path(), "bot").expect("fonte");
        let dono = |p: Option<Politica>| p.map(|p| p.dono().to_owned());
        assert_eq!(
            dono(fonte.atual().await).as_deref(),
            Some("5511900000001@s.whatsapp.net")
        );
        gravar(&arquivo, OUTRO);
        assert_eq!(
            dono(fonte.atual().await).as_deref(),
            Some("5511900000002@s.whatsapp.net"),
            "a troca do arquivo não valeu"
        );
        trocar(&arquivo, "tipo = \"outro\"\n");
        assert_eq!(fonte.atual().await, None, "arquivo inválido autorizou");
        std::fs::remove_file(&arquivo).expect("apagar");
        assert_eq!(fonte.atual().await, None, "arquivo ausente autorizou");
        assert_eq!(
            fonte.atual().await,
            None,
            "arquivo ausente autorizou na releitura"
        );
        gravar(&arquivo, DONO);
        assert_eq!(
            dono(fonte.atual().await).as_deref(),
            Some("5511900000001@s.whatsapp.net"),
            "o arquivo que voltou não valeu"
        );
    }
}
