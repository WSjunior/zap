//! Abertura do histórico: a conexão cifrada de escrita do `serve` e a conexão de leitura da CLI e
//! do tray.

use std::fs;
use std::io::{self, Read};
#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use rusqlite::{Connection, OpenFlags};

use crate::chave::Chave;
use crate::erro::ErroHistorico;
use crate::esquema;

/// Cabeçalho de um arquivo SQLite em claro; o cifrado começa com bytes aleatórios.
const CABECALHO_EM_CLARO: &[u8; 16] = b"SQLite format 3\0";

/// Espera por trava de outro processo.
const ESPERA_TRAVA: Duration = Duration::from_secs(5);

/// O `historico.db` de uma conta.
///
/// Guarda uma conexão só, atrás de uma trava, o que evita disputa de lock dentro do próprio
/// processo. Pode ser compartilhado entre threads.
#[derive(Debug)]
pub struct Historico {
    conexao: Mutex<Connection>,
}

impl Historico {
    /// Abre o banco para escrita (só o `serve` e o `pair`), criando o esquema se preciso.
    ///
    /// A chave é a primeira instrução da conexão; depois vêm a conferência do SQLCipher, uma
    /// leitura (que falha com "file is not a database" quando a chave não é a do banco), o modo
    /// WAL, o `busy_timeout` de 5 s, o `synchronous` NORMAL e as migrações. O arquivo (e o `-wal` e o
    /// `-shm`) fica com permissão 0600.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::EmClaro`] quando o arquivo é um banco em claro (a conversão é do
    /// `serve`), [`ErroHistorico::ChaveRecusada`] quando o SQLCipher recusa a instrução da
    /// chave, [`ErroHistorico::SemSqlcipher`] sem SQLCipher, [`ErroHistorico::Sqlite`] com a
    /// chave errada ou outra falha do SQLite, [`ErroHistorico::Migracao`] e
    /// [`ErroHistorico::Io`] ao acertar a permissão.
    pub fn abrir(caminho: &Path, chave: &Chave) -> Result<Self, ErroHistorico> {
        if em_claro(caminho)? {
            return Err(ErroHistorico::EmClaro(caminho.to_path_buf()));
        }
        arquivo_privado(caminho)?;
        let conexao = Connection::open(caminho)?;
        aplicar_chave(&conexao, chave)?;
        configurar(&conexao)?;
        conexao.query_row("PRAGMA journal_mode = WAL", [], |l| l.get::<_, String>(0))?;
        conexao.execute_batch("PRAGMA synchronous = NORMAL;")?;
        esquema::migrar(&conexao)?;
        Ok(Self::nova(conexao))
    }

    /// Abre o banco só para leitura; convive com o `serve` gravando.
    ///
    /// Espera até 5 s por trava, sem migrar nem mexer no arquivo. Arquivo em claro (o de uma
    /// conta ainda não convertida) abre sem chave e sem conversão.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Ausente`] quando o arquivo não existe, [`ErroHistorico::ChaveRecusada`]
    /// quando o SQLCipher recusa a instrução da chave, [`ErroHistorico::SemSqlcipher`]
    /// sem SQLCipher e [`ErroHistorico::Sqlite`] com a chave errada ("file is not a database")
    /// ou outra falha do SQLite.
    pub fn abrir_leitura(caminho: &Path, chave: &Chave) -> Result<Self, ErroHistorico> {
        fs::metadata(caminho).map_err(|fonte| ErroHistorico::Ausente {
            caminho: caminho.to_path_buf(),
            fonte,
        })?;
        let claro = em_claro(caminho)?;
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_URI
            | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let conexao = Connection::open_with_flags(caminho, flags)?;
        if claro {
            conferir_sqlcipher(&conexao)?;
            ler_esquema(&conexao)?;
        } else {
            aplicar_chave(&conexao, chave)?;
        }
        configurar(&conexao)?;
        Ok(Self::nova(conexao))
    }

    fn nova(conexao: Connection) -> Self {
        Self {
            conexao: Mutex::new(conexao),
        }
    }

    /// A conexão, com a trava. Uma thread que entrou em pânico com ela não estraga o banco (o
    /// SQLite desfaz a transação aberta), então a trava envenenada é aproveitada.
    pub(crate) fn conexao(&self) -> MutexGuard<'_, Connection> {
        self.conexao.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// O arquivo existe e começa com o cabeçalho do SQLite em claro.
pub(crate) fn em_claro(caminho: &Path) -> io::Result<bool> {
    let mut arquivo = match fs::File::open(caminho) {
        Ok(arquivo) => arquivo,
        Err(erro) if erro.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(erro) => return Err(erro),
    };
    let mut cabecalho = [0u8; 16];
    match arquivo.read_exact(&mut cabecalho) {
        Ok(()) => Ok(&cabecalho == CABECALHO_EM_CLARO),
        Err(erro) if erro.kind() == io::ErrorKind::UnexpectedEof => Ok(false),
        Err(erro) => Err(erro),
    }
}

/// Cria o arquivo com 0600 antes de o SQLite abri-lo e acerta a permissão do que já existia: o
/// `-wal` e o `-shm` herdam a permissão do banco na criação.
/// No Windows a pasta do usuário já é só dele, e o arquivo herda essa permissão.
pub(crate) fn arquivo_privado(caminho: &Path) -> io::Result<()> {
    let mut opcoes = fs::OpenOptions::new();
    opcoes.create(true).write(true).truncate(false);
    #[cfg(unix)]
    opcoes.mode(0o600);
    opcoes.open(caminho)?;
    #[cfg(unix)]
    fs::set_permissions(caminho, fs::Permissions::from_mode(0o600))?;
    Ok(())
}

/// O `fsync` da pasta, que grava a criação ou a troca de um arquivo nela. No Windows a pasta não
/// abre como arquivo, e o NTFS já registra a troca no diário.
pub(crate) fn sincronizar_pasta(pasta: &Path) -> io::Result<()> {
    #[cfg(unix)]
    fs::File::open(pasta)?.sync_all()?;
    #[cfg(windows)]
    let _ = pasta;
    Ok(())
}

/// A pasta do arquivo (a atual quando o caminho não tem pasta), para o `fsync` depois de criar ou
/// trocar o arquivo.
pub(crate) fn pasta_de(caminho: &Path) -> PathBuf {
    match caminho.parent() {
        Some(pasta) if !pasta.as_os_str().is_empty() => pasta.to_path_buf(),
        _ => PathBuf::from("."),
    }
}

/// Entrega a chave (primeira instrução da conexão), confere o SQLCipher e lê o esquema.
pub(crate) fn aplicar_chave(conexao: &Connection, chave: &Chave) -> Result<(), ErroHistorico> {
    executar_com_chave(conexao, &chave.pragma())?;
    conferir_sqlcipher(conexao)?;
    ler_esquema(conexao)
}

/// Executa uma instrução que leva a chave no texto. O erro do rusqlite traria a instrução inteira
/// (o `SqlInputError` guarda o SQL e o `Display` dele o mostra), então sai só
/// [`ErroHistorico::ChaveRecusada`].
fn executar_com_chave(conexao: &Connection, instrucao: &str) -> Result<(), ErroHistorico> {
    conexao
        .execute_batch(instrucao)
        .map_err(|_| ErroHistorico::ChaveRecusada)
}

/// Sem SQLCipher, o `PRAGMA key` é ignorado e o banco sairia em claro.
fn conferir_sqlcipher(conexao: &Connection) -> Result<(), ErroHistorico> {
    let versao: Option<String> = conexao
        .query_row("PRAGMA cipher_version", [], |linha| linha.get(0))
        .or_else(|erro| match erro {
            rusqlite::Error::QueryReturnedNoRows => Ok(None),
            outro => Err(outro),
        })?;
    match versao {
        Some(versao) if !versao.is_empty() => Ok(()),
        _ => Err(ErroHistorico::SemSqlcipher),
    }
}

/// A primeira leitura decifra a página 1: com a chave errada, "file is not a database".
fn ler_esquema(conexao: &Connection) -> Result<(), ErroHistorico> {
    conexao.query_row("SELECT count(*) FROM sqlite_master", [], |l| {
        l.get::<_, i64>(0)
    })?;
    Ok(())
}

/// O que vale para as duas aberturas.
///
/// As chaves estrangeiras ficam desligadas: o `libsqlite3-sys` compila o SQLite com elas
/// ligadas por padrão, e com elas ligadas a referência de `agente_entradas` a `mensagens`
/// impediria apagar mensagens (unificação do `@lid`, limpeza da conversa).
fn configurar(conexao: &Connection) -> Result<(), ErroHistorico> {
    conexao.busy_timeout(ESPERA_TRAVA)?;
    conexao.execute_batch("PRAGMA foreign_keys = OFF;")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chave_recusada_nao_leva_a_instrucao_para_o_erro() {
        let conexao = Connection::open_in_memory().expect("conexão");
        let erro = executar_com_chave(&conexao, "PRAGMA key = \"x'SEGREDO'\" lixo;")
            .expect_err("instrução malformada passou");
        assert!(matches!(erro, ErroHistorico::ChaveRecusada), "{erro}");
        assert!(!format!("{erro:?}").contains("SEGREDO"), "{erro:?}");
        assert!(!erro.to_string().contains("SEGREDO"), "{erro}");
    }
}
