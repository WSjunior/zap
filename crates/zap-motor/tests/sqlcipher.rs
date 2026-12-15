//! Prova do bloqueio B1 no motor: a conexão Diesel do storage SQLite da whatsapp-rust usa o
//! SQLCipher do workspace, e a chave entra pelo `with_connection_init`.

use std::error::Error;
use std::sync::{Arc, Mutex};

use diesel::{QueryableByName, RunQueryDsl};
use whatsapp_rust_sqlite_storage::{SqliteDatabase, SqliteDatabaseConfig};

/// Chave bruta de 32 bytes no formato que o `PRAGMA key` do SQLCipher aceita.
const CHAVE: &str = "x'00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff'";

#[derive(QueryableByName)]
struct VersaoCifra {
    #[diesel(sql_type = diesel::sql_types::Text)]
    cipher_version: String,
}

#[tokio::test]
async fn storage_do_motor_abre_cifrado_com_a_chave() -> Result<(), Box<dyn Error>> {
    let pasta = tempfile::tempdir()?;
    let caminho = pasta.path().join("sessao.db");
    let url = caminho.to_str().ok_or("caminho temporário fora de UTF-8")?;
    let versoes = Arc::new(Mutex::new(Vec::new()));

    let config = SqliteDatabaseConfig::default().with_connection_init({
        let versoes = Arc::clone(&versoes);
        move |conexao| {
            diesel::sql_query(format!("PRAGMA key = \"{CHAVE}\";")).execute(conexao)?;
            let linhas: Vec<VersaoCifra> =
                diesel::sql_query("PRAGMA cipher_version").load(conexao)?;
            let versao = linhas.into_iter().next().map(|l| l.cipher_version);
            versoes.lock().map_err(|e| e.to_string())?.push(versao);
            Ok(())
        }
    });
    let banco = SqliteDatabase::open(url, config).await?;
    banco.create_device().await?;
    drop(banco);

    let versoes = versoes.lock().map_err(|e| e.to_string())?;
    assert!(!versoes.is_empty(), "o init de conexão não rodou");
    assert!(
        versoes
            .iter()
            .all(|v| v.as_deref().is_some_and(|v| !v.is_empty())),
        "cipher_version vazio na conexão do Diesel: {versoes:?}"
    );
    let conteudo = std::fs::read(&caminho)?;
    assert!(conteudo.len() >= 16, "arquivo da sessão vazio");
    assert_ne!(
        &conteudo[..16],
        b"SQLite format 3\0",
        "o arquivo da sessão ficou em claro"
    );
    Ok(())
}
