//! Arquivo da chave do histórico: criação 0600 na pasta 0700, leitura e recusas.

use std::fs;
use std::os::unix::fs::PermissionsExt;

use zap_historico::{Chave, ErroHistorico, Historico};

const BANCO_EM_CLARO: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/historico-v12-claro.db"
);

/// O `historico.db` ao lado da chave.
fn banco_de(chave: &std::path::Path) -> std::path::PathBuf {
    chave.with_file_name("historico.db")
}

fn modo(caminho: &std::path::Path) -> u32 {
    fs::metadata(caminho)
        .expect("metadados")
        .permissions()
        .mode()
        & 0o777
}

#[test]
fn cria_a_chave_com_0600_na_pasta_0700_e_le_a_mesma_depois() {
    let raiz = tempfile::tempdir().expect("pasta");
    let pasta = raiz.path().join("contas").join("agentes");
    let caminho = pasta.join("historico.chave");

    let criada = Chave::carregar_ou_criar(&caminho, &banco_de(&caminho)).expect("criar");
    assert_eq!(modo(&caminho), 0o600);
    assert_eq!(modo(&pasta), 0o700);
    let gravada = fs::read_to_string(&caminho).expect("ler");
    assert_eq!(Chave::de_hex(&gravada), Ok(criada.clone()));
    // Nada de arquivo temporário sobrando ao lado da chave.
    let nomes: Vec<_> = fs::read_dir(&pasta)
        .expect("listar")
        .map(|e| e.expect("entrada").file_name())
        .collect();
    assert_eq!(nomes, ["historico.chave"]);

    let lida = Chave::carregar_ou_criar(&caminho, &banco_de(&caminho)).expect("ler de novo");
    assert_eq!(lida, criada);
    assert_eq!(fs::read_to_string(&caminho).expect("ler"), gravada);

    // Outra conta ganha outra chave.
    let outra_chave = raiz.path().join("outra").join("historico.chave");
    let outra =
        Chave::carregar_ou_criar(&outra_chave, &banco_de(&outra_chave)).expect("criar outra");
    assert_ne!(outra, criada);
}

#[test]
fn recusa_chave_com_permissao_aberta() {
    let pasta = tempfile::tempdir().expect("pasta");
    let caminho = pasta.path().join("historico.chave");
    let chave = Chave::carregar_ou_criar(&caminho, &banco_de(&caminho)).expect("criar");
    for aberto in [0o640, 0o604, 0o644] {
        fs::set_permissions(&caminho, fs::Permissions::from_mode(aberto)).expect("chmod");
        let erro = Chave::carregar_ou_criar(&caminho, &banco_de(&caminho))
            .expect_err("leu a chave exposta");
        assert!(
            matches!(erro, ErroHistorico::ChaveExposta { modo, .. } if modo == aberto),
            "{erro:?}"
        );
        assert!(erro.to_string().contains("chmod 600"), "{erro}");
        assert!(!format!("{erro:?}").contains(&chave.hex()), "{erro:?}");
    }
    // A recusa não mexe no arquivo.
    assert_eq!(
        Chave::de_hex(&fs::read_to_string(&caminho).expect("ler")),
        Ok(chave)
    );
}

#[test]
fn recusa_chave_com_conteudo_invalido_sem_mostrar_o_conteudo() {
    let pasta = tempfile::tempdir().expect("pasta");
    let caminho = pasta.path().join("historico.chave");
    fs::write(&caminho, "SEGREDO-que-nao-e-hexa").expect("gravar");
    fs::set_permissions(&caminho, fs::Permissions::from_mode(0o600)).expect("chmod");
    let erro =
        Chave::carregar_ou_criar(&caminho, &banco_de(&caminho)).expect_err("leu chave inválida");
    assert!(matches!(erro, ErroHistorico::ChaveInvalida(_)), "{erro:?}");
    assert!(!format!("{erro:?}").contains("SEGREDO"), "{erro:?}");
    assert!(!erro.to_string().contains("SEGREDO"), "{erro}");
    // O arquivo inválido não é trocado por uma chave nova: o banco pode depender dele.
    assert_eq!(
        fs::read_to_string(&caminho).expect("ler"),
        "SEGREDO-que-nao-e-hexa"
    );
}

#[test]
fn chave_sumida_com_banco_cifrado_ao_lado_nao_e_recriada() {
    let pasta = tempfile::tempdir().expect("pasta");
    let caminho = pasta.path().join("historico.chave");
    let banco = banco_de(&caminho);
    let chave = Chave::carregar_ou_criar(&caminho, &banco).expect("criar");
    drop(Historico::abrir(&banco, &chave).expect("banco cifrado"));
    fs::remove_file(&caminho).expect("a chave some");

    let erro = Chave::carregar_ou_criar(&caminho, &banco).expect_err("gerou outra chave");
    assert!(
        matches!(erro, ErroHistorico::ChaveAusente { .. }),
        "{erro:?}"
    );
    assert!(erro.to_string().contains("sumiu"), "{erro}");
    assert!(!caminho.exists(), "criou uma chave nova");
}

#[test]
fn chave_nova_para_banco_em_claro_ou_vazio_ao_lado() {
    for conteudo in [None, Some(Vec::new())] {
        let pasta = tempfile::tempdir().expect("pasta");
        let caminho = pasta.path().join("historico.chave");
        let banco = banco_de(&caminho);
        match &conteudo {
            None => {
                fs::copy(BANCO_EM_CLARO, &banco).expect("banco em claro");
            }
            Some(vazio) => fs::write(&banco, vazio).expect("banco vazio"),
        }
        Chave::carregar_ou_criar(&caminho, &banco).expect("criar ao lado do banco");
        assert!(caminho.exists());
    }
}

#[test]
fn chave_entrega_os_32_bytes_para_a_sessao_do_motor() {
    let bytes = [0x7e; zap_historico::TAMANHO_CHAVE];
    assert_eq!(zap_historico::Chave::de_bytes(bytes).bytes(), &bytes);
}
