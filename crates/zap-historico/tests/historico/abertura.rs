//! Abertura cifrada, esquema e leitura do banco em claro de versões anteriores (contrato 4 do
//! plano).

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;

use zap_historico::{Chave, ErroHistorico, Historico, converter_se_em_claro};

use crate::apoio::{Banco, CHAVE, abrir_teste, linha};

const BANCO_EM_CLARO: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/historico-v12-claro.db"
);
const CONTAGENS: &str = include_str!("../fixtures/historico-v12-claro.contagens.json");

/// O `sqlite_master` inteiro, um objeto por linha, em ordem.
fn dump_do_esquema(db: &Historico) -> Vec<Vec<String>> {
    db.consultar(
        "SELECT type, name, tbl_name, COALESCE(sql, 'NULL') FROM sqlite_master ORDER BY type, name",
        10_000,
    )
    .expect("sqlite_master")
    .linhas
}

/// As migrações v1 a v12 têm o texto das que criaram os bancos v12: um banco novo e o banco v12
/// da fixture, convertido e migrado na abertura, terminam com o mesmo esquema, objeto por objeto.
#[test]
fn banco_novo_tem_o_mesmo_esquema_do_banco_do_go_migrado() {
    let b = abrir_teste();
    let pasta = tempfile::tempdir().expect("pasta");
    let caminho = pasta.path().join("historico.db");
    fs::copy(BANCO_EM_CLARO, &caminho).expect("cópia");
    assert!(converter_se_em_claro(&caminho, &CHAVE).expect("converter"));
    let migrado = Historico::abrir(&caminho, &CHAVE).expect("abrir migrado");
    assert_eq!(dump_do_esquema(&b.db), dump_do_esquema(&migrado));
    assert_eq!(linha(&b.db, "PRAGMA user_version"), ["14"]);
    assert_eq!(linha(&migrado, "PRAGMA user_version"), ["14"]);
}

#[test]
fn banco_novo_sai_cifrado_em_wal_e_com_permissao_0600() {
    let b = abrir_teste();
    b.db.consultar("SELECT 1", 1).expect("consulta");
    let conteudo = fs::read(&b.caminho).expect("arquivo");
    assert_ne!(&conteudo[..16], b"SQLite format 3\0");
    // Com a conexão aberta, o `-wal` e o `-shm` existem e herdam a permissão do banco.
    for sufixo in ["", "-wal", "-shm"] {
        let arquivo = format!("{}{sufixo}", b.caminho.display());
        let modo = fs::metadata(&arquivo).expect(&arquivo).permissions().mode() & 0o777;
        assert_eq!(modo, 0o600, "permissão de {arquivo}");
    }
    assert_eq!(linha(&b.db, "PRAGMA journal_mode"), ["wal"]);
    assert_eq!(linha(&b.db, "PRAGMA synchronous"), ["1"]);
    assert_eq!(linha(&b.db, "PRAGMA busy_timeout"), ["5000"]);
    assert_eq!(linha(&b.db, "PRAGMA foreign_keys"), ["0"]);
}

#[test]
fn chave_errada_falha_com_file_is_not_a_database() {
    let b = abrir_teste();
    let caminho = b.caminho.clone();
    drop(b.db);
    let outra = Chave::de_bytes([0x11; 32]);
    let erro = Historico::abrir_leitura(&caminho, &outra).expect_err("abriu com a chave errada");
    assert!(
        erro.to_string().contains("file is not a database"),
        "{erro}"
    );
    let erro = Historico::abrir(&caminho, &outra).expect_err("abriu com a chave errada");
    assert!(
        erro.to_string().contains("file is not a database"),
        "{erro}"
    );
}

#[test]
fn migracao_de_banco_atual_nao_roda_nada() {
    let Banco {
        db,
        caminho,
        _pasta,
    } = abrir_teste();
    // Sem a visão, qualquer migração rodada de novo a recriaria (a v3 refaz a v_mensagens) ou
    // falharia (a v1 cria tabelas que já existem).
    db.consultar("DROP VIEW v_mensagens", 1).expect("drop");
    drop(db);
    let db = Historico::abrir(&caminho, &CHAVE).expect("reabrir");
    assert_eq!(
        linha(
            &db,
            "SELECT count(*) FROM sqlite_master WHERE name = 'v_mensagens'"
        ),
        ["0"]
    );
    assert_eq!(linha(&db, "PRAGMA user_version"), ["14"]);
}

#[test]
fn banco_em_claro_do_go_abre_para_leitura_sem_converter() {
    let pasta = tempfile::tempdir().expect("pasta");
    let caminho = pasta.path().join("historico.db");
    fs::copy(BANCO_EM_CLARO, &caminho).expect("cópia");
    let db = Historico::abrir_leitura(&caminho, &CHAVE).expect("abrir_leitura");
    assert_eq!(linha(&db, "PRAGMA user_version"), ["12"]);
    let contagens: BTreeMap<String, i64> = serde_json::from_str(CONTAGENS).expect("json");
    assert_eq!(contagens.len(), 16);
    for (tabela, esperado) in &contagens {
        let veio = linha(&db, &format!("SELECT count(*) FROM {tabela}"));
        assert_eq!(veio, [esperado.to_string()], "contagem de {tabela}");
    }
    drop(db);
    let conteudo = fs::read(&caminho).expect("arquivo");
    assert_eq!(
        &conteudo[..16],
        b"SQLite format 3\0",
        "a leitura converteu o banco"
    );
}

#[test]
fn abrir_para_escrita_um_banco_em_claro_falha_sem_converter() {
    let pasta = tempfile::tempdir().expect("pasta");
    let caminho = pasta.path().join("historico.db");
    fs::copy(BANCO_EM_CLARO, &caminho).expect("cópia");
    let erro = Historico::abrir(&caminho, &CHAVE).expect_err("abriu em claro para escrita");
    assert!(matches!(erro, ErroHistorico::EmClaro(_)), "{erro:?}");
    assert!(
        erro.to_string().contains("só o `zap serve` converte"),
        "{erro}"
    );
    let conteudo = fs::read(&caminho).expect("arquivo");
    assert_eq!(
        &conteudo[..16],
        b"SQLite format 3\0",
        "a abertura converteu o banco"
    );
}

#[test]
fn abrir_leitura_de_arquivo_ausente_falha() {
    let pasta = tempfile::tempdir().expect("pasta");
    let caminho = pasta.path().join("nada.db");
    let erro = Historico::abrir_leitura(&caminho, &CHAVE).expect_err("abriu arquivo ausente");
    assert!(matches!(erro, ErroHistorico::Ausente { .. }), "{erro:?}");
    assert!(!caminho.exists(), "a leitura criou o arquivo");
}
