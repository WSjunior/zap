//! Prova do bloqueio B1 no histórico: o SQLite que o rusqlite liga é o SQLCipher.

use std::error::Error;

use rusqlite::{Connection, OptionalExtension};

/// Chave bruta de 32 bytes no formato que o `PRAGMA key` do SQLCipher aceita.
const CHAVE: &str = "x'00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff'";

#[test]
fn banco_com_chave_sai_cifrado_e_nao_abre_sem_chave() -> Result<(), Box<dyn Error>> {
    let pasta = tempfile::tempdir()?;
    let caminho = pasta.path().join("historico.db");

    let conexao = Connection::open(&caminho)?;
    conexao.execute_batch(&format!("PRAGMA key = \"{CHAVE}\";"))?;
    conexao.execute_batch("CREATE TABLE prova (valor INTEGER); INSERT INTO prova VALUES (1);")?;
    let versao: Option<String> = conexao
        .query_row("PRAGMA cipher_version", [], |linha| linha.get(0))
        .optional()?;
    drop(conexao);

    assert!(
        versao.as_deref().is_some_and(|v| !v.is_empty()),
        "cipher_version vazio: o rusqlite não está com SQLCipher ({versao:?})"
    );
    let conteudo = std::fs::read(&caminho)?;
    assert!(conteudo.len() >= 16, "arquivo do banco vazio");
    assert_ne!(
        &conteudo[..16],
        b"SQLite format 3\0",
        "o arquivo ficou em claro"
    );

    let sem_chave = Connection::open(&caminho)?;
    let leitura = sem_chave.query_row("SELECT count(*) FROM sqlite_master", [], |linha| {
        linha.get::<_, i64>(0)
    });
    let erro = leitura.err().ok_or("o banco abriu sem a chave")?;
    assert!(
        erro.to_string().contains("file is not a database"),
        "erro inesperado sem a chave: {erro}"
    );
    Ok(())
}
