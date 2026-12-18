//! A sessão do motor (`sessao.db`) no storage SQLite da whatsapp-rust, cifrada com SQLCipher.

#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::sync::Arc;

use diesel::{Connection, QueryableByName, RunQueryDsl, SqliteConnection};
// Só pelo efeito na ligação: o rusqlite liga o SQLCipher no libsqlite3-sys que o Diesel do storage
// usa. Sem ele, o motor compilado sozinho traz o SQLite sem cifra e a sessão não abre.
use rusqlite as _;
use whatsapp_rust::wacore::store::error::StoreError;
use whatsapp_rust_sqlite_storage::{SqliteDatabase, SqliteDatabaseConfig, SqliteStore};

use crate::erro::ErroInicio;

/// Nome do arquivo da sessão na pasta da conta.
pub(crate) const ARQUIVO_SESSAO: &str = "sessao.db";

/// Linha do `PRAGMA cipher_version`.
#[derive(QueryableByName)]
struct VersaoCifra {
    #[diesel(sql_type = diesel::sql_types::Text)]
    cipher_version: String,
}

/// Abre (ou cria) a sessão da conta em `pasta/sessao.db`, cifrada com `chave`.
///
/// Toda conexão do storage passa por [`preparar_conexao`] antes de qualquer outra instrução. A
/// chave é conferida antes numa conexão avulsa: com a chave errada, o pool do storage só desiste
/// depois do prazo de conexão do r2d2 (30 s), e a conferência avulsa falha na hora. Devolve o store
/// da conta que já existe no banco, ou cria uma conta nova quando o banco está vazio (antes de
/// parear).
///
/// O arquivo fica com permissão 0600 antes da primeira conexão: o SQLite cria o `-wal` e o `-shm`
/// com a permissão do banco, e eles também ficam só para o dono.
pub(crate) async fn abrir_sessao(
    pasta: &Path,
    chave: &[u8; 32],
) -> Result<SqliteStore, ErroInicio> {
    let caminho = pasta.join(ARQUIVO_SESSAO);
    let url = caminho
        .to_str()
        .ok_or_else(|| ErroInicio::CaminhoInvalido(caminho.clone()))?
        .to_owned();
    let falha_sessao = |causa: Box<dyn std::error::Error + Send + Sync>| ErroInicio::Sessao {
        caminho: caminho.clone(),
        causa,
    };
    let pragma_chave = Arc::new(format!("PRAGMA key = \"x'{}'\";", hexadecimal(chave)));
    reservar_arquivo(&caminho).map_err(|causa| ErroInicio::Permissao {
        caminho: caminho.clone(),
        causa,
    })?;

    let conferencia = {
        let url = url.clone();
        let pragma_chave = Arc::clone(&pragma_chave);
        tokio::task::spawn_blocking(move || conferir_chave(&url, &pragma_chave)).await
    };
    conferencia
        .map_err(|erro| falha_sessao(Box::new(erro)))?
        .map_err(falha_sessao)?;

    let config = SqliteDatabaseConfig::default()
        .with_connection_init(move |conexao| preparar_conexao(conexao, &pragma_chave));
    let falha = |causa: StoreError| falha_sessao(Box::new(causa));
    let banco = SqliteDatabase::open(&url, config).await.map_err(falha)?;
    let contas = banco.list_devices().await.map_err(falha)?;
    match contas.first() {
        Some(conta) => Ok(banco.store(conta.id)),
        None => banco.create_device().await.map_err(falha),
    }
}

/// Apaga a sessão da conta em `pasta` (o `sessao.db` e os arquivos do WAL) quando o celular
/// desvincula o aparelho: a whatsapp-rust não apaga nada no `logout`, e a credencial revogada
/// faria o `zap serve` reconectar em laço e o `zap pair` recusar por "já existe sessão". Arquivo
/// que já não existe não é erro.
///
/// # Errors
///
/// A falha do sistema ao remover um dos arquivos.
pub fn apagar_sessao(pasta: &Path) -> std::io::Result<()> {
    for sufixo in ["", "-wal", "-shm"] {
        match std::fs::remove_file(pasta.join(format!("{ARQUIVO_SESSAO}{sufixo}"))) {
            Err(erro) if erro.kind() != std::io::ErrorKind::NotFound => return Err(erro),
            _ => {}
        }
    }
    Ok(())
}

/// Cria o banco vazio com permissão 0600, ou ajusta a permissão do que já existe.
fn reservar_arquivo(caminho: &Path) -> std::io::Result<()> {
    let mut opcoes = std::fs::OpenOptions::new();
    opcoes.write(true).create(true).truncate(false);
    // No Windows o arquivo herda a permissão da pasta do usuário.
    #[cfg(unix)]
    opcoes.mode(0o600);
    opcoes.open(caminho)?;
    #[cfg(unix)]
    std::fs::set_permissions(caminho, std::fs::Permissions::from_mode(0o600))?;
    Ok(())
}

/// Abre uma conexão avulsa e a prepara como o storage faria, só para conferir a chave.
fn conferir_chave(
    url: &str,
    pragma_chave: &str,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let mut conexao = SqliteConnection::establish(url)?;
    preparar_conexao(&mut conexao, pragma_chave)
}

/// Aplica a chave, confere que o SQLite é o SQLCipher (`cipher_version` não vazio) e lê o
/// `sqlite_master`, que falha quando a chave não é a do banco.
fn preparar_conexao(
    conexao: &mut SqliteConnection,
    pragma_chave: &str,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    diesel::sql_query(pragma_chave).execute(conexao)?;
    let linhas: Vec<VersaoCifra> = diesel::sql_query("PRAGMA cipher_version").load(conexao)?;
    conferir_versao(linhas.first().map(|linha| linha.cipher_version.as_str()))?;
    diesel::sql_query("SELECT count(*) FROM sqlite_master").execute(conexao)?;
    Ok(())
}

/// Confere o `PRAGMA cipher_version`: vazio ou ausente quer dizer SQLite sem SQLCipher, e a
/// sessão nunca é gravada em claro.
fn conferir_versao(versao: Option<&str>) -> Result<(), &'static str> {
    match versao {
        Some(versao) if !versao.trim().is_empty() => Ok(()),
        _ => Err("SQLite sem SQLCipher: cipher_version vazio, a sessão não abre em claro"),
    }
}

/// A chave em hexadecimal minúsculo, no formato do `PRAGMA key = "x'...'"`.
fn hexadecimal(chave: &[u8; 32]) -> String {
    chave.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::{ARQUIVO_SESSAO, abrir_sessao, apagar_sessao, conferir_versao};
    use crate::erro::ErroInicio;

    const CHAVE: [u8; 32] = [0x5a; 32];

    #[tokio::test]
    async fn sessao_nova_fica_cifrada_e_reabre_na_mesma_conta() {
        let pasta = tempfile::tempdir().expect("pasta temporária");

        let primeira = abrir_sessao(pasta.path(), &CHAVE)
            .await
            .expect("abriu a sessão nova");
        let conta = primeira.device_id();
        drop(primeira);
        let segunda = abrir_sessao(pasta.path(), &CHAVE)
            .await
            .expect("reabriu a sessão");

        assert_eq!(segunda.device_id(), conta);
        let caminho = pasta.path().join(ARQUIVO_SESSAO);
        let cabecalho = std::fs::read(&caminho).expect("arquivo da sessão");
        assert!(cabecalho.len() >= 16, "arquivo da sessão vazio");
        assert_ne!(
            &cabecalho[..16],
            b"SQLite format 3\0",
            "a sessão ficou em claro"
        );
        let modo = std::fs::metadata(&caminho)
            .expect("metadados da sessão")
            .permissions()
            .mode();
        assert_eq!(modo & 0o777, 0o600);
    }

    #[tokio::test]
    async fn banco_e_arquivos_do_wal_ficam_so_para_o_dono() {
        let pasta = tempfile::tempdir().expect("pasta temporária");

        // A sessão aberta segura o WAL: `-wal` e `-shm` existem enquanto ela vive.
        let _sessao = abrir_sessao(pasta.path(), &CHAVE)
            .await
            .expect("abriu a sessão nova");

        for sufixo in ["", "-wal", "-shm"] {
            let caminho = pasta.path().join(format!("{ARQUIVO_SESSAO}{sufixo}"));
            let modo = std::fs::metadata(&caminho)
                .unwrap_or_else(|erro| panic!("{} não existe: {erro}", caminho.display()))
                .permissions()
                .mode();
            assert_eq!(modo & 0o777, 0o600, "{}", caminho.display());
        }
    }

    #[tokio::test]
    async fn apagar_sessao_tira_o_banco_e_os_arquivos_do_wal() {
        let pasta = tempfile::tempdir().expect("pasta temporária");
        // Aberta, como no `zap serve` desvinculado: o cliente ainda segura o pool do storage.
        let _sessao = abrir_sessao(pasta.path(), &CHAVE)
            .await
            .expect("abriu a sessão nova");
        let outro = pasta.path().join("historico.db");
        std::fs::write(&outro, b"x").expect("outro arquivo da conta");

        apagar_sessao(pasta.path()).expect("apagou a sessão");

        for sufixo in ["", "-wal", "-shm"] {
            let caminho = pasta.path().join(format!("{ARQUIVO_SESSAO}{sufixo}"));
            assert!(!caminho.exists(), "{} ficou", caminho.display());
        }
        assert!(outro.exists(), "só a sessão sai da pasta");
        apagar_sessao(pasta.path()).expect("sem sessão, apagar de novo não é erro");
    }

    #[tokio::test]
    async fn sessao_nao_abre_com_outra_chave() {
        let pasta = tempfile::tempdir().expect("pasta temporária");
        drop(
            abrir_sessao(pasta.path(), &CHAVE)
                .await
                .expect("abriu a sessão nova"),
        );

        let erro = abrir_sessao(pasta.path(), &[0x11; 32]).await.err();

        assert!(
            matches!(erro, Some(ErroInicio::Sessao { .. })),
            "a chave errada não deu erro de sessão: {erro:?}"
        );
    }

    #[test]
    fn sem_sqlcipher_a_versao_vem_vazia_e_a_abertura_falha() {
        assert!(conferir_versao(None).is_err());
        assert!(conferir_versao(Some("")).is_err());
        assert!(conferir_versao(Some("4.6.1 community")).is_ok());
    }
}
