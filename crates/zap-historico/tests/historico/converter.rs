//! Conversão do banco v12 em claro para cifrado (Tarefa 3.2), sobre a fixture com dados
//! fictícios.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use tempfile::TempDir;

use zap_api::{Automacao, Citacao, Reacao};
use zap_historico::{Chave, ErroHistorico, Historico, Mensagem, converter_se_em_claro};

use crate::apoio::{CHAVE, linha};

const BANCO_EM_CLARO: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/historico-v12-claro.db"
);
const CONTAGENS: &str = include_str!("../fixtures/historico-v12-claro.contagens.json");
const CABECALHO_EM_CLARO: &[u8; 16] = b"SQLite format 3\0";

// Identidades e relógio fixos da fixture.
/// Segunda-feira, 7/12/2026, 12:00 em São Paulo.
const BASE: i64 = 1_796_655_600;
const EU: &str = "5511999990001@s.whatsapp.net";
const ANA: &str = "5511999990011@s.whatsapp.net";
const BRUNO: &str = "5511999990012@s.whatsapp.net";
const CARLA: &str = "5511999990013@s.whatsapp.net";
const GRUPO: &str = "120363000000000001@g.us";
const COMUNIDADE: &str = "120363000000000010@g.us";
const AVISOS: &str = "120363000000000011@g.us";
const TRILHAS: &str = "120363000000000012@g.us";

/// Cópia da fixture numa pasta temporária, em WAL, como fica o banco em uso.
fn copia_em_wal() -> (TempDir, PathBuf) {
    let pasta = tempfile::tempdir().expect("pasta");
    let caminho = pasta.path().join("historico.db");
    fs::copy(BANCO_EM_CLARO, &caminho).expect("cópia");
    let go = rusqlite::Connection::open(&caminho).expect("conexão");
    let modo: String = go
        .query_row("PRAGMA journal_mode = WAL", [], |l| l.get(0))
        .expect("WAL");
    assert_eq!(modo, "wal");
    drop(go);
    (pasta, caminho)
}

/// A fixture convertida e aberta para escrita.
fn convertida() -> (TempDir, PathBuf, Historico) {
    let (pasta, caminho) = copia_em_wal();
    assert!(converter_se_em_claro(&caminho, &CHAVE).expect("converter"));
    let db = Historico::abrir(&caminho, &CHAVE).expect("abrir convertido");
    (pasta, caminho, db)
}

fn pre_rust(caminho: &Path) -> PathBuf {
    caminho.with_file_name("historico.db.pre-rust")
}

fn em_claro(caminho: &Path) -> bool {
    let conteudo = fs::read(caminho).expect("arquivo");
    conteudo.len() >= 16 && &conteudo[..16] == CABECALHO_EM_CLARO
}

/// Os arquivos da pasta, em ordem.
fn arquivos(pasta: &Path) -> Vec<String> {
    let mut nomes: Vec<String> = fs::read_dir(pasta)
        .expect("listar")
        .map(|e| {
            e.expect("entrada")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    nomes.sort();
    nomes
}

#[test]
fn fixture_em_claro_sai_cifrada_com_as_mesmas_contagens() {
    let (pasta, caminho) = copia_em_wal();
    // Sem a visão, qualquer migração rodada depois da conversão a recriaria (a v3 refaz a
    // `v_mensagens`) ou falharia (a v1 cria tabelas que já existem).
    rusqlite::Connection::open(&caminho)
        .expect("conexão")
        .execute_batch("DROP VIEW v_mensagens")
        .expect("drop");

    assert!(converter_se_em_claro(&caminho, &CHAVE).expect("converter"));

    assert!(!em_claro(&caminho), "o histórico continua em claro");
    assert_eq!(
        fs::metadata(&caminho)
            .expect("metadados")
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    // O original fica guardado, em claro, só para o dono.
    let original = pre_rust(&caminho);
    assert!(em_claro(&original), "o pre-rust não é o original em claro");
    assert_eq!(
        fs::metadata(&original)
            .expect("metadados")
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    assert_eq!(
        arquivos(pasta.path()),
        ["historico.db", "historico.db.pre-rust"]
    );

    let db = Historico::abrir(&caminho, &CHAVE).expect("abrir convertido");
    assert_eq!(linha(&db, "PRAGMA user_version"), ["16"]);
    assert_eq!(linha(&db, "PRAGMA application_id"), ["0"]);
    assert_eq!(
        linha(
            &db,
            "SELECT count(*) FROM sqlite_master WHERE name = 'v_mensagens'"
        ),
        ["0"],
        "a abertura rodou migração"
    );
    let contagens: BTreeMap<String, i64> = serde_json::from_str(CONTAGENS).expect("json");
    for (tabela, esperado) in &contagens {
        // A marca do app state sai (a sessão nova do Rust ressincroniza do zero) e a v14 tira a
        // marca d'água do grupo e troca `hermes_` por `agente_` nas tabelas da fila.
        let esperado = if tabela == "meta" { 8 } else { *esperado };
        let tabela = tabela.replace("hermes_", "agente_");
        let veio = linha(&db, &format!("SELECT count(*) FROM {tabela}"));
        assert_eq!(veio, [esperado.to_string()], "contagem de {tabela}");
    }
    assert_eq!(
        linha(
            &db,
            "SELECT count(*) FROM meta WHERE chave = 'appstate_ressincronizado'"
        ),
        ["0"]
    );
    assert_eq!(
        linha(&db, "SELECT valor FROM meta WHERE chave = 'agente_visto'"),
        ["1796656800"]
    );

    // Os gatilhos do FTS vieram junto: mensagem nova entra na busca.
    db.salvar_mensagem(&Mensagem {
        conversa: ANA.to_owned(),
        id: "Z1".to_owned(),
        remetente: ANA.to_owned(),
        em: BASE + 5000,
        tipo: "texto".to_owned(),
        texto: "Palavra xilofone depois da conversão".to_owned(),
        ..Mensagem::default()
    })
    .expect("gravar");
    let achadas = db.buscar("xilofone", 10).expect("buscar");
    assert_eq!(
        achadas.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
        ["Z1"]
    );
    drop(db);

    // Converter de novo não faz nada.
    assert!(!converter_se_em_claro(&caminho, &CHAVE).expect("converter de novo"));
}

#[test]
fn converter_mantem_as_conversas_da_lista() {
    let (_pasta, _caminho, db) = convertida();
    let lista = db.listar_conversas(false).expect("listar");
    let resumo: Vec<(&str, &str, i64)> = lista
        .iter()
        .map(|c| (c.jid.as_str(), c.nome.as_str(), c.ultima_em))
        .collect();
    // A fixada primeiro; depois a mais recente. Comunidade, canal, status e a arquivada ficam
    // de fora.
    assert_eq!(
        resumo,
        [
            (ANA, "Ana Fictícia", BASE + 360),
            (BRUNO, "Bruno Exemplo", BASE + 1020),
            (TRILHAS, "Trilhas Fictícias", BASE + 820),
            (AVISOS, "Avisos da Comunidade", BASE + 800),
            (GRUPO, "Clube do Livro Fictício", BASE + 640),
        ]
    );
    let ana = &lista[0];
    assert_eq!(ana.fixada_em, BASE);
    assert_eq!(ana.foto_id, "foto-ficticia-1");
    assert_eq!(ana.ultima_tipo, "audio");
    // Lida até A3: ficam A4, A5 (apagada) e A7.
    assert_eq!(ana.nao_lidas, 3);
    let bruno = &lista[1];
    assert!(bruno.marcada_nao_lida && bruno.favorita);
    assert_eq!(bruno.ultima_texto, "Hermes, envie o relatório fictício.");
    let trilhas = &lista[2];
    assert_eq!(trilhas.comunidade, COMUNIDADE);
    assert_eq!(trilhas.comunidade_nome, "Comunidade Fictícia");
    assert!(lista[3].eh_avisos && lista[3].ultima_de_mim);
    assert_eq!(lista[4].silenciada_ate, -1);

    let arquivadas = db.listar_conversas(true).expect("arquivadas");
    assert_eq!(
        arquivadas
            .iter()
            .map(|c| (c.jid.as_str(), c.nome.as_str()))
            .collect::<Vec<_>>(),
        [(CARLA, "Carla Teste")]
    );
}

#[test]
fn converter_mantem_a_automacao_e_os_agendamentos() {
    let (_pasta, _caminho, db) = convertida();
    // A automação gravada na fixture tem as listas em ordem.
    assert_eq!(
        db.automacao().expect("automação"),
        Automacao {
            silenciar_arquivar: true,
            permitidas: vec![GRUPO.to_owned(), ANA.to_owned()],
        }
    );

    let agendamentos = db.listar_agendamentos().expect("agendamentos");
    let resumo: Vec<(&str, &str, &str, i64)> = agendamentos
        .iter()
        .map(|g| {
            let a = &g.agendamento;
            (
                a.conta.as_str(),
                a.conversa_nome.as_str(),
                a.texto.as_str(),
                a.proxima,
            )
        })
        .collect();
    // Todos ativos, pelo próximo envio.
    assert_eq!(
        resumo,
        [
            ("agentes", EU, "Resumo semanal fictício", BASE + 300),
            ("agentes", EU, "Aviso fictício dos agentes", BASE + 3600),
            (
                "pessoal",
                "Clube do Livro Fictício",
                "Reunião desta semana?",
                BASE + 27000
            ),
            (
                "pessoal",
                "Ana Fictícia",
                "Lembrete fictício do aniversário",
                BASE + 86400
            ),
        ]
    );
    let falhou = &agendamentos[0];
    assert_eq!(falhou.previsto, BASE);
    assert_eq!(falhou.agendamento.ultimo_erro, "sem conexão (fictício)");
    assert_eq!(falhou.agendamento.dias, [5]);
    assert_eq!(falhou.agendamento.hora, "08:00");
    let enquete = &agendamentos[2].agendamento;
    assert_eq!(enquete.tipo, "enquete");
    assert_eq!(enquete.opcoes, ["Sim", "Não"]);
    assert_eq!(enquete.dias, [1, 4]);
    assert_eq!(enquete.ultima, BASE - 86400);
    let unico = &agendamentos[3].agendamento;
    assert_eq!(unico.repeticao, "unico");
    assert_eq!(unico.data, BASE + 86400);
}

#[test]
fn converter_mantem_as_mensagens_e_a_busca() {
    let (_pasta, _caminho, db) = convertida();
    let mensagens = db.listar_mensagens(ANA, 0, 50).expect("mensagens");
    assert_eq!(
        mensagens.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
        ["A7", "A6", "A5", "A4", "A3", "A2", "A1"]
    );
    let [a7, a6, a5, a4, a3, a2, a1] = &mensagens[..] else {
        unreachable!("sete mensagens conferidas acima");
    };
    assert_eq!(
        (a7.tipo.as_str(), a7.autor.as_str()),
        ("audio", "Ana Fictícia")
    );
    assert!(a7.midia.as_ref().is_some_and(|m| m.voz && m.duracao == 7));
    assert!(a6.de_mim && a6.favorita);
    assert_eq!(
        (a6.autor.as_str(), a6.estado.as_str()),
        ("Você", "entregue")
    );
    assert_eq!(
        a6.midia.as_ref().map(|m| m.nome_arquivo.as_str()),
        Some("roteiro-ficticio.pdf")
    );
    assert!(a5.apagada);
    assert!(a4.editada);
    assert_eq!(a4.texto, "Texto corrigido depois");
    assert_eq!(a3.texto, "Foto do bolo fictício");
    assert_eq!(
        a3.midia.as_ref().map(|m| (m.largura, m.altura)),
        Some((640, 480))
    );
    assert_eq!(a2.estado, "lida");
    assert_eq!(
        a2.cita,
        Some(Citacao {
            id: "A1".to_owned(),
            autor: "Ana Fictícia".to_owned(),
            texto: "Oi! Tudo certo para sábado?".to_owned(),
            tipo: "texto".to_owned(),
            de_mim: false,
        })
    );
    assert_eq!(
        a2.reacoes,
        [Reacao {
            remetente: ANA.to_owned(),
            emoji: "👍".to_owned(),
            em: BASE + 90,
        }]
    );
    assert_eq!(
        (a1.em, a1.texto.as_str()),
        (BASE, "Oi! Tudo certo para sábado?")
    );

    let achadas = db.buscar("bolo", 10).expect("buscar");
    let resumo: Vec<(&str, &str, &str, &str)> = achadas
        .iter()
        .map(|r| {
            (
                r.id.as_str(),
                r.conversa_nome.as_str(),
                r.autor.as_str(),
                r.texto.as_str(),
            )
        })
        .collect();
    assert_eq!(
        resumo,
        [
            (
                "A3",
                "Ana Fictícia",
                "Ana Fictícia",
                "Foto do bolo fictício"
            ),
            ("A2", "Ana Fictícia", "Você", "Tudo certo, levo o bolo."),
        ]
    );
    let livro = db.buscar("livro", 10).expect("buscar livro");
    assert_eq!(
        livro.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
        ["G2", "G1"]
    );
}

#[test]
fn banco_convertido_nao_abre_sem_a_chave() {
    let (_pasta, caminho, db) = convertida();
    drop(db);
    let sem_chave = rusqlite::Connection::open(&caminho).expect("conexão");
    let erro = sem_chave
        .query_row("SELECT count(*) FROM mensagens", [], |l| l.get::<_, i64>(0))
        .expect_err("leu o banco cifrado sem a chave");
    assert!(
        erro.to_string().contains("file is not a database"),
        "{erro}"
    );
    let outra = Chave::de_bytes([0x11; 32]);
    let erro = Historico::abrir_leitura(&caminho, &outra).expect_err("abriu com outra chave");
    assert!(
        erro.to_string().contains("file is not a database"),
        "{erro}"
    );
}

#[test]
fn converter_com_o_banco_aberto_por_outro_processo_falha_sem_mexer_no_original() {
    let (pasta, caminho) = copia_em_wal();
    // Outro processo ainda rodando: uma conexão aberta, em WAL, com uma leitura feita.
    let go = rusqlite::Connection::open(&caminho).expect("conexão do outro processo");
    let mensagens: i64 = go
        .query_row("SELECT count(*) FROM mensagens", [], |l| l.get(0))
        .expect("leitura do outro processo");
    let antes = fs::read(&caminho).expect("arquivo");

    let erro = converter_se_em_claro(&caminho, &CHAVE).expect_err("converteu em uso");
    assert!(matches!(erro, ErroHistorico::ConversaoEmUso(_)), "{erro:?}");
    assert!(erro.to_string().contains("feche-o"), "{erro}");

    assert_eq!(fs::read(&caminho).expect("arquivo"), antes);
    assert!(!pre_rust(&caminho).exists(), "guardou cópia sem converter");
    assert!(
        !arquivos(pasta.path())
            .iter()
            .any(|n| n.contains("cifrando")),
        "sobrou a cópia cifrada parcial"
    );
    let depois: i64 = go
        .query_row("SELECT count(*) FROM mensagens", [], |l| l.get(0))
        .expect("o outro processo segue lendo");
    assert_eq!(depois, mensagens);
}

#[test]
fn converter_nao_sobrescreve_copia_pre_rust_de_outro_banco() {
    let (_pasta, caminho) = copia_em_wal();
    fs::write(pre_rust(&caminho), "cópia de outra conversão").expect("pre-rust antigo");
    let antes = fs::read(&caminho).expect("arquivo");

    let erro = converter_se_em_claro(&caminho, &CHAVE).expect_err("sobrescreveu a cópia");
    assert!(matches!(erro, ErroHistorico::CopiaExistente(_)), "{erro:?}");

    assert_eq!(
        fs::read_to_string(pre_rust(&caminho)).expect("pre-rust"),
        "cópia de outra conversão"
    );
    assert!(em_claro(&caminho));
    assert_eq!(fs::read(&caminho).expect("arquivo"), antes);
}

#[test]
fn converter_banco_cifrado_ou_ausente_nao_faz_nada() {
    let pasta = tempfile::tempdir().expect("pasta");
    let ausente = pasta.path().join("historico.db");
    assert!(!converter_se_em_claro(&ausente, &CHAVE).expect("ausente"));
    assert!(!ausente.exists(), "a conversão criou o arquivo");

    let db = Historico::abrir(&ausente, &CHAVE).expect("banco novo");
    drop(db);
    let antes = fs::read(&ausente).expect("arquivo");
    assert!(!converter_se_em_claro(&ausente, &CHAVE).expect("cifrado"));
    assert_eq!(fs::read(&ausente).expect("arquivo"), antes);
    assert!(!pre_rust(&ausente).exists());
}

#[test]
fn converter_banco_com_wal_nao_aplicado_leva_as_linhas_do_wal() {
    // O processo caiu com uma gravação só no `-wal`: copiamos o banco e o `-wal` com a conexão
    // viva.
    let vivo = tempfile::tempdir().expect("pasta do banco vivo");
    let banco_vivo = vivo.path().join("historico.db");
    fs::copy(BANCO_EM_CLARO, &banco_vivo).expect("cópia");
    let go = rusqlite::Connection::open(&banco_vivo).expect("conexão viva");
    go.execute_batch(
        "PRAGMA journal_mode = WAL; PRAGMA wal_autocheckpoint = 0;
         INSERT INTO meta (chave, valor) VALUES ('so_no_wal', 'gravada antes da queda');",
    )
    .expect("gravar no WAL");
    let wal_vivo = vivo.path().join("historico.db-wal");
    assert!(fs::metadata(&wal_vivo).expect("-wal").len() > 0);

    let pasta = tempfile::tempdir().expect("pasta");
    let caminho = pasta.path().join("historico.db");
    fs::copy(&banco_vivo, &caminho).expect("cópia do banco");
    fs::copy(&wal_vivo, pasta.path().join("historico.db-wal")).expect("cópia do -wal");
    drop(go);

    assert!(converter_se_em_claro(&caminho, &CHAVE).expect("converter"));

    assert_eq!(
        arquivos(pasta.path()),
        ["historico.db", "historico.db.pre-rust"]
    );
    let consulta = "SELECT valor FROM meta WHERE chave = 'so_no_wal'";
    let db = Historico::abrir_leitura(&caminho, &CHAVE).expect("cifrado");
    assert_eq!(linha(&db, consulta), ["gravada antes da queda"]);
    let guardado = rusqlite::Connection::open(pre_rust(&caminho)).expect("pre-rust");
    let valor: String = guardado
        .query_row(consulta, [], |l| l.get(0))
        .expect("linha do WAL no pre-rust");
    assert_eq!(valor, "gravada antes da queda");
}

#[test]
fn converter_retoma_com_pre_rust_ja_ligado_e_copia_velha() {
    let (pasta, caminho) = copia_em_wal();
    // Tentativa anterior interrompida: o `pre-rust` já é o original e a cópia ficou pela metade.
    fs::hard_link(&caminho, pre_rust(&caminho)).expect("pre-rust ligado");
    let inode = fs::metadata(&caminho).expect("metadados").ino();
    fs::write(
        pasta.path().join("historico.db.cifrando"),
        "cópia parcial da tentativa anterior",
    )
    .expect("cópia velha");

    assert!(converter_se_em_claro(&caminho, &CHAVE).expect("converter"));

    assert_eq!(
        arquivos(pasta.path()),
        ["historico.db", "historico.db.pre-rust"]
    );
    let guardado = fs::metadata(pre_rust(&caminho)).expect("pre-rust");
    assert_eq!(guardado.ino(), inode, "o pre-rust não é o link aproveitado");
    assert!(em_claro(&pre_rust(&caminho)));
    let db = Historico::abrir_leitura(&caminho, &CHAVE).expect("cifrado");
    assert_eq!(linha(&db, "SELECT count(*) FROM mensagens"), ["20"]);
}
