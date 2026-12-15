//! Gravação de conversas, contatos e mensagens, visão das mensagens, busca, leitura concorrente,
//! consultas SQL e candidatos a destino.

use std::collections::BTreeMap;

use zap_historico::{Historico, Mensagem, tipo_do_jid};

use crate::apoio::{abrir_teste, contato, conversa, linha, msg};

#[test]
fn gravacao_idempotente() {
    let b = abrir_teste();
    assert!(
        b.db.salvar_mensagem(&msg("A1", "oi")).expect("primeira"),
        "primeira gravação"
    );
    assert!(
        !b.db.salvar_mensagem(&msg("A1", "oi")).expect("segunda"),
        "segunda gravação deveria ser ignorada"
    );
    let r =
        b.db.consultar("SELECT count(*) FROM mensagens", 10)
            .expect("consulta");
    assert_eq!(r.linhas[0][0], "1");
}

#[test]
fn mensagem_cria_conversa_e_atualiza_ultima() {
    let b = abrir_teste();
    let mut m = msg("A1", "oi");
    m.em = 100;
    b.db.salvar_mensagem(&m).expect("salvar");
    let mut m2 = msg("A2", "de novo");
    m2.em = 50;
    b.db.salvar_mensagem(&m2).expect("salvar");
    let r =
        b.db.consultar(
            "SELECT tipo, ultima_em FROM conversas WHERE jid='g1@g.us'",
            10,
        )
        .expect("consulta");
    assert_eq!(r.linhas, [["grupo", "100"]]);
}

#[test]
fn salvar_conversa_nao_apaga_nome() {
    let b = abrir_teste();
    b.db.salvar_conversa(&conversa("g1@g.us", "Família", "grupo", ""))
        .expect("salvar");
    b.db.salvar_conversa(&conversa("g1@g.us", "", "grupo", ""))
        .expect("salvar");
    assert_eq!(
        linha(&b.db, "SELECT nome FROM conversas WHERE jid='g1@g.us'"),
        ["Família"]
    );
}

#[test]
fn contato_sobrescrita_de_nome() {
    let b = abrir_teste();
    b.db.salvar_contato(
        &contato("5562@s.whatsapp.net", "5562", "Maria Agenda"),
        true,
    )
    .expect("salvar");
    b.db.salvar_contato(&contato("5562@s.whatsapp.net", "", "mari push"), false)
        .expect("salvar");
    assert_eq!(
        linha(&b.db, "SELECT nome, numero FROM contatos"),
        ["Maria Agenda", "5562"],
        "push name não deveria sobrescrever agenda"
    );
    b.db.salvar_contato(&contato("5562@s.whatsapp.net", "", "Maria Nova"), true)
        .expect("salvar");
    assert_eq!(
        linha(&b.db, "SELECT nome FROM contatos"),
        ["Maria Nova"],
        "agenda deveria sobrescrever"
    );
}

#[test]
fn visao_resolve_remetente_lid() {
    let b = abrir_teste();
    b.db.salvar_contato(
        &contato("5562999990000@s.whatsapp.net", "5562999990000", "João"),
        true,
    )
    .expect("salvar");
    b.db.salvar_contato(&contato("12345@lid", "5562999990000", ""), false)
        .expect("salvar");
    let mut m = msg("A1", "oi");
    m.remetente = "12345@lid".to_owned();
    b.db.salvar_mensagem(&m).expect("salvar");
    assert_eq!(
        linha(&b.db, "SELECT remetente_nome FROM v_mensagens"),
        ["João"]
    );
}

#[test]
fn visao_mensagem_minha_e_eu() {
    let b = abrir_teste();
    let mut m = msg("A1", "oi");
    m.de_mim = true;
    b.db.salvar_mensagem(&m).expect("salvar");
    assert_eq!(
        linha(&b.db, "SELECT remetente_nome FROM v_mensagens"),
        ["eu"]
    );
}

#[test]
fn busca_fts_ignora_acento_e_maiuscula() {
    let b = abrir_teste();
    b.db.salvar_mensagem(&msg("A1", "Vamos planejar a viagem"))
        .expect("salvar");
    b.db.salvar_mensagem(&msg("A2", "Essa ação foi ótima"))
        .expect("salvar");
    b.db.salvar_mensagem(&msg("A3", "nada a ver"))
        .expect("salvar");
    for (termo, esperado) in [("VIAGEM", "A1"), ("acao", "A2"), ("otima", "A2")] {
        let r = b
            .db
            .consultar(
                &format!("SELECT m.id FROM mensagens_fts f JOIN mensagens m ON m.seq = f.rowid WHERE mensagens_fts MATCH '{termo}'"),
                10,
            )
            .expect("busca");
        assert_eq!(r.linhas, [[esperado]], "busca {termo:?}");
    }
}

#[test]
fn leitura_concorrente_e_somente_leitura() {
    let b = abrir_teste(); // escritor continua aberto, como o serve
    b.db.salvar_mensagem(&msg("A1", "oi")).expect("salvar");
    let leitor = Historico::abrir_leitura(&b.caminho, &crate::apoio::CHAVE).expect("abrir_leitura");
    b.db.salvar_mensagem(&msg("A2", "escrita com leitor aberto"))
        .expect("salvar");
    let r = leitor
        .consultar("SELECT count(*) FROM mensagens", 10)
        .expect("leitura concorrente");
    assert_eq!(r.linhas[0][0], "2");
    assert!(
        leitor.consultar("DELETE FROM mensagens", 10).is_err(),
        "leitor somente leitura conseguiu escrever"
    );
}

#[test]
fn leitura_com_escritor_fechado() {
    let b = abrir_teste();
    b.db.salvar_mensagem(&msg("A1", "oi")).expect("salvar");
    let caminho = b.caminho.clone();
    drop(b.db);
    let leitor = Historico::abrir_leitura(&caminho, &crate::apoio::CHAVE).expect("abrir_leitura");
    let r = leitor
        .consultar("SELECT count(*) FROM mensagens", 10)
        .expect("consulta");
    assert_eq!(r.linhas[0][0], "1");
}

#[test]
fn consultar_trunca_no_limite() {
    let b = abrir_teste();
    for id in ["A1", "A2", "A3"] {
        b.db.salvar_mensagem(&msg(id, "x")).expect("salvar");
    }
    let r =
        b.db.consultar("SELECT id FROM mensagens ORDER BY id", 2)
            .expect("consulta");
    assert_eq!(r.linhas.len(), 2);
    assert!(r.truncado);
    assert_eq!(r.colunas[0], "id");
}

#[test]
fn candidatos() {
    let b = abrir_teste();
    b.db.salvar_conversa(&conversa("g1@g.us", "Teste", "grupo", ""))
        .expect("salvar");
    b.db.salvar_conversa(&conversa("999@lid", "", "direta", "556299990000"))
        .expect("salvar");
    b.db.salvar_contato(&contato("999@lid", "556299990000", "João"), true)
        .expect("salvar");
    b.db.salvar_contato(
        &contato("5511988887777@s.whatsapp.net", "5511988887777", "Ana"),
        true,
    )
    .expect("salvar");
    let cs = b.db.candidatos().expect("candidatos");
    let por_jid: BTreeMap<&str, String> = cs
        .iter()
        .map(|c| (c.jid.as_str(), format!("{}|{}", c.nome, c.numero)))
        .collect();
    for (jid, v) in [
        ("g1@g.us", "Teste|"),
        ("999@lid", "João|556299990000"),
        ("5511988887777@s.whatsapp.net", "Ana|5511988887777"),
    ] {
        assert_eq!(
            por_jid.get(jid).map(String::as_str),
            Some(v),
            "candidato {jid}"
        );
    }
    assert!(
        cs[0].jid == "999@lid" || cs[0].jid == "g1@g.us",
        "conversas devem vir antes de contatos soltos: {cs:?}"
    );
}

/// A agenda fica no JID do telefone; o contato `@lid` só tem o push name.
fn salvar_pessoa_lid_com_agenda(db: &Historico) {
    db.salvar_contato(
        &contato("556299990000@s.whatsapp.net", "556299990000", "João Silva"),
        true,
    )
    .expect("salvar");
    db.salvar_contato(&contato("999@lid", "556299990000", "Jão"), false)
        .expect("salvar");
    db.salvar_conversa(&conversa("999@lid", "", "direta", "556299990000"))
        .expect("salvar");
}

#[test]
fn visao_prefere_nome_da_agenda_para_lid() {
    let b = abrir_teste();
    salvar_pessoa_lid_com_agenda(&b.db);
    let m = Mensagem {
        conversa: "999@lid".to_owned(),
        remetente: "999@lid".to_owned(),
        ..msg("A1", "oi")
    };
    b.db.salvar_mensagem(&m).expect("salvar");
    assert_eq!(
        linha(
            &b.db,
            "SELECT conversa_nome, remetente_nome FROM v_mensagens"
        ),
        ["João Silva", "João Silva"],
        "esperava nome da agenda na conversa e no remetente"
    );
}

#[test]
fn candidatos_usa_nome_da_agenda_para_conversa_lid() {
    let b = abrir_teste();
    salvar_pessoa_lid_com_agenda(&b.db);
    let cs = b.db.candidatos().expect("candidatos");
    assert!(!cs.is_empty());
    assert_eq!(
        (cs[0].jid.as_str(), cs[0].nome.as_str()),
        ("999@lid", "João Silva")
    );
}

#[test]
fn lids_sem_numero_e_definir_numero() {
    let b = abrir_teste();
    b.db.salvar_contato(&contato("111@lid", "", "Sem número"), false)
        .expect("salvar");
    b.db.salvar_conversa(&conversa("222@lid", "", "direta", ""))
        .expect("salvar");
    b.db.salvar_contato(&contato("333@lid", "5562", ""), false)
        .expect("salvar");
    b.db.salvar_contato(&contato("5562@s.whatsapp.net", "", ""), false)
        .expect("salvar");
    assert_eq!(
        b.db.lids_sem_numero().expect("lids"),
        ["111@lid", "222@lid"]
    );
    b.db.definir_numero("222@lid", "556299990000")
        .expect("definir");
    b.db.definir_numero("111@lid", "5511988887777")
        .expect("definir");
    assert_eq!(
        linha(
            &b.db,
            "SELECT (SELECT numero FROM conversas WHERE jid='222@lid'), (SELECT numero FROM contatos WHERE jid='111@lid'), (SELECT count(*) FROM conversas)"
        ),
        ["556299990000", "5511988887777", "1"],
        "DefinirNumero não gravou ou criou conversa indevida"
    );
    assert!(
        b.db.lids_sem_numero().expect("lids").is_empty(),
        "ainda há LIDs sem número"
    );
}

#[test]
fn tipo_do_jid_classifica_pelo_servidor() {
    for (jid, esperado) in [
        ("1203@g.us", "grupo"),
        ("5562@s.whatsapp.net", "direta"),
        ("123@lid", "direta"),
        ("status@broadcast", "outro"),
    ] {
        assert_eq!(tipo_do_jid(jid), esperado, "tipo_do_jid({jid:?})");
    }
}

#[test]
fn consulta_com_varios_comandos_devolve_as_linhas_do_ultimo() {
    // O `zap sql "a; b"`: cada comando roda, e as linhas que voltam são as do último. O comando
    // vazio do meio (`;;`) e o comentário do fim não contam.
    let b = abrir_teste();
    b.db.salvar_mensagem(&msg("A1", "oi")).expect("salvar");
    let r =
        b.db.consultar(
            "SELECT 'primeiro'; ; SELECT id, texto FROM mensagens; -- fim",
            10,
        )
        .expect("consulta com vários comandos");
    assert_eq!(r.colunas, ["id", "texto"]);
    assert_eq!(r.linhas, [["A1", "oi"]]);
}

#[test]
fn consulta_com_varios_comandos_executa_os_anteriores() {
    // O comando anterior roda de fato: numa conexão de leitura, a escrita dele falha.
    let b = abrir_teste();
    let leitor = Historico::abrir_leitura(&b.caminho, &crate::apoio::CHAVE).expect("abrir_leitura");
    assert!(
        leitor
            .consultar("DELETE FROM mensagens; SELECT 1", 10)
            .is_err(),
        "a escrita do primeiro comando passou sem erro"
    );
    let r =
        b.db.consultar(
            "CREATE TEMP TABLE t(x); INSERT INTO t VALUES (7); SELECT x FROM t",
            10,
        )
        .expect("comandos em sequência");
    assert_eq!(r.linhas, [["7"]]);
}
