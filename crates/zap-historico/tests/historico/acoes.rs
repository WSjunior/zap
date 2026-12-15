//! Ações sobre conversas e mensagens: favoritas, limpar, apagar, remover só para mim e
//! temporárias.

use zap_api::Reacao;

use crate::apoio::{abrir_teste, linha, msg, salvar};

/// Grava a mensagem `texto <id>` na conversa, no horário dado.
fn salvar_em(db: &zap_historico::Historico, conversa: &str, id: &str, em: i64) {
    let mut m = msg(id, &format!("texto {id}"));
    m.conversa = conversa.to_owned();
    m.em = em;
    salvar(db, &m);
}

fn ids(ms: &[zap_api::MensagemUI]) -> Vec<&str> {
    ms.iter().map(|m| m.id.as_str()).collect()
}

#[test]
fn mensagem_favorita_aparece_na_lista() {
    let b = abrir_teste();
    salvar_em(&b.db, "g1@g.us", "A1", 100);
    salvar_em(&b.db, "g2@g.us", "B1", 200);
    salvar_em(&b.db, "g2@g.us", "B2", 300);
    b.db.definir_mensagem_favorita("g1@g.us", "A1", true)
        .expect("favoritar");
    b.db.definir_mensagem_favorita("g2@g.us", "B1", true)
        .expect("favoritar");
    assert!(
        b.db.mensagem_por_id("g1@g.us", "A1")
            .expect("mensagem")
            .favorita,
        "a mensagem deveria vir favorita"
    );
    let fs = b.db.listar_favoritas(200).expect("favoritas");
    assert_eq!(
        ids(&fs),
        ["B1", "A1"],
        "favoritas das mais recentes para as mais antigas"
    );
    assert_eq!(
        b.db.contar_favoritas().expect("contar"),
        2,
        "total de favoritas"
    );
    b.db.definir_mensagem_favorita("g2@g.us", "B1", false)
        .expect("desfavoritar");
    assert_eq!(
        ids(&b.db.listar_favoritas(200).expect("favoritas")),
        ["A1"],
        "desfavoritar tira da lista"
    );
    assert_eq!(
        b.db.listar_favoritas(1).expect("favoritas").len(),
        1,
        "limite"
    );
}

#[test]
fn favoritas_das_conversas() {
    let b = abrir_teste();
    b.db.definir_favoritas(&["b@g.us".to_owned(), "a@g.us".to_owned()])
        .expect("favoritas");
    assert_eq!(
        b.db.favoritas().expect("favoritas"),
        ["a@g.us", "b@g.us"],
        "favoritas"
    );
}

#[test]
fn limpar_conversa_mantem_favoritas_e_mensagens_novas() {
    let b = abrir_teste();
    for (i, id) in (100..).zip(["A1", "A2", "A3", "A4"]) {
        salvar_em(&b.db, "g1@g.us", id, i);
    }
    salvar_em(&b.db, "g2@g.us", "X1", 100);
    b.db.definir_mensagem_favorita("g1@g.us", "A2", true)
        .expect("favoritar");
    let r = Reacao {
        remetente: "x@s.whatsapp.net".to_owned(),
        emoji: "r".to_owned(),
        em: 1,
    };
    b.db.salvar_reacao("g1@g.us", "A1", &r).expect("reação");
    b.db.limpar_conversa("g1@g.us", 102).expect("limpar");
    assert_eq!(
        linha(
            &b.db,
            "SELECT group_concat(id, ',') FROM (SELECT id FROM mensagens WHERE conversa = 'g1@g.us' ORDER BY em)"
        ),
        ["A2,A4"],
        "limpar até 102 mantém a favorita e a que chegou depois"
    );
    assert_eq!(
        linha(&b.db, "SELECT count(*) FROM reacoes"),
        ["0"],
        "reações das mensagens apagadas saem junto"
    );
    assert_eq!(
        linha(
            &b.db,
            "SELECT count(*) FROM mensagens WHERE conversa = 'g2@g.us'"
        ),
        ["1"],
        "outra conversa intacta"
    );
    assert_eq!(
        linha(
            &b.db,
            "SELECT count(*) FROM mensagens_fts WHERE mensagens_fts MATCH 'A1'"
        ),
        ["0"],
        "busca não acha mais a apagada"
    );
    b.db.limpar_conversa("g1@g.us", 0).expect("limpar tudo");
    assert_eq!(
        linha(
            &b.db,
            "SELECT group_concat(id, ',') FROM mensagens WHERE conversa = 'g1@g.us'"
        ),
        ["A2"],
        "limpar tudo ainda mantém a favorita"
    );
}

#[test]
fn apagar_conversa_remove_conversa_e_mensagens() {
    let b = abrir_teste();
    salvar_em(&b.db, "g1@g.us", "A1", 100);
    salvar_em(&b.db, "g1@g.us", "A2", 200);
    b.db.definir_mensagem_favorita("g1@g.us", "A1", true)
        .expect("favoritar");
    let contagem = "SELECT count(*), (SELECT count(*) FROM conversas WHERE jid = 'g1@g.us') FROM mensagens WHERE conversa = 'g1@g.us'";
    b.db.apagar_conversa("g1@g.us", 150).expect("apagar");
    assert_eq!(
        linha(&b.db, contagem),
        ["1", "1"],
        "mensagem nova depois do apagar fica, e a conversa com ela"
    );
    b.db.apagar_conversa("g1@g.us", 0).expect("apagar tudo");
    assert_eq!(
        linha(&b.db, contagem),
        ["0", "0"],
        "conversa e mensagens apagadas"
    );
}

#[test]
fn remover_mensagem_so_para_mim() {
    let b = abrir_teste();
    salvar_em(&b.db, "g1@g.us", "A1", 100);
    salvar_em(&b.db, "g1@g.us", "A2", 200);
    b.db.remover_mensagem("g1@g.us", "A1").expect("remover");
    assert_eq!(
        linha(&b.db, "SELECT group_concat(id, ',') FROM mensagens"),
        ["A2"],
        "só a A1 sai"
    );
}

#[test]
fn temporarias_na_conversa() {
    let b = abrir_teste();
    salvar_em(&b.db, "g1@g.us", "A1", 100);
    b.db.definir_temporarias("g1@g.us", 604_800)
        .expect("temporárias");
    assert_eq!(
        b.db.temporarias_de("g1@g.us").expect("temporizador"),
        604_800,
        "temporizador"
    );
    assert_eq!(
        b.db.resumo_de("g1@g.us").expect("resumo").temporarias,
        604_800,
        "resumo"
    );
    b.db.definir_temporarias("g1@g.us", 0).expect("desligar");
    assert_eq!(
        b.db.temporarias_de("g1@g.us").expect("temporizador"),
        0,
        "desligado"
    );
    assert_eq!(
        b.db.temporarias_de("nova@g.us").expect("temporizador"),
        0,
        "conversa sem linha"
    );
}
