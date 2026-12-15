//! Recibos por participante, status, canais e "só admins". O limite da lista de status é de
//! unidade, em `src/nativo.rs`, porque o limite é interno.

use zap_api::Recibo;
use zap_historico::{CONVERSA_STATUS, ErroHistorico, Historico, Mensagem};

use crate::apoio::{abrir_teste, contato, conversa, mensagem, msg, salvar};

fn recibo(participante: &str, nome: &str, estado: &str, em: i64) -> Recibo {
    Recibo {
        participante: participante.to_owned(),
        nome: nome.to_owned(),
        estado: estado.to_owned(),
        em,
    }
}

#[test]
fn recibos_por_participante() {
    let b = abrir_teste();
    salvar(
        &b.db,
        &Mensagem {
            de_mim: true,
            ..msg("A1", "oi")
        },
    );
    b.db.salvar_contato(&contato("111@lid", "5562911110000", "Push da Ana"), false)
        .expect("contato");
    b.db.salvar_contato(
        &contato("5562911110000@s.whatsapp.net", "5562911110000", "Ana"),
        true,
    )
    .expect("contato");
    b.db.salvar_contato(
        &contato("5562922220000@s.whatsapp.net", "5562922220000", "Bia"),
        true,
    )
    .expect("contato");
    let passos = [
        ("111@lid", "entregue", 100),
        ("111@lid", "lida", 150),
        ("111@lid", "entregue", 160), // atrasado: não rebaixa
        ("5562922220000@s.whatsapp.net", "entregue", 120),
        ("5562922220000@s.whatsapp.net", "tocada", 300),
        ("5562922220000@s.whatsapp.net", "lida", 310), // tocada vale mais que lida
        ("333@lid", "entregue", 90),
    ];
    let a1 = ["A1".to_owned()];
    for (participante, estado, em) in passos {
        b.db.salvar_recibo("g1@g.us", &a1, participante, estado, em)
            .expect("recibo");
    }
    assert_eq!(
        b.db.listar_recibos("g1@g.us", "A1").expect("recibos"),
        [
            recibo("333@lid", "333", "entregue", 90),
            recibo("111@lid", "Ana", "lida", 150),
            recibo("5562922220000@s.whatsapp.net", "Bia", "tocada", 300),
        ]
    );
    assert!(
        b.db.listar_recibos("g1@g.us", "XX")
            .expect("recibos")
            .is_empty(),
        "mensagem sem recibos"
    );
    assert!(
        matches!(
            b.db.salvar_recibo("g1@g.us", &a1, "111@lid", "estranho", 1),
            Err(ErroHistorico::EstadoReciboDesconhecido(_))
        ),
        "estado desconhecido deveria falhar"
    );
    // Apagar a mensagem leva os recibos junto.
    b.db.remover_mensagem("g1@g.us", "A1").expect("remover");
    assert!(
        b.db.listar_recibos("g1@g.us", "A1")
            .expect("recibos")
            .is_empty(),
        "recibos de mensagem apagada"
    );
}

fn status_de(db: &Historico, id: &str, remetente: &str, em: i64) {
    salvar(
        db,
        &mensagem(
            CONVERSA_STATUS,
            id,
            remetente,
            em,
            "texto",
            &format!("status {id}"),
        ),
    );
}

#[test]
fn listar_status_agrupa_por_autor() {
    let b = abrir_teste();
    b.db.salvar_contato(&contato("111@lid", "5562911110000", "Push da Ana"), false)
        .expect("contato");
    b.db.salvar_contato(
        &contato("5562911110000@s.whatsapp.net", "5562911110000", "Ana"),
        true,
    )
    .expect("contato");
    b.db.definir_foto("5562911110000@s.whatsapp.net", "fotoAna", 1)
        .expect("foto");
    status_de(&b.db, "S0", "111@lid", 900); // mais de 24 h: fica de fora
    status_de(&b.db, "S1", "111@lid", 1000); // pelo @lid
    status_de(&b.db, "S2", "5562911110000@s.whatsapp.net", 1300);
    status_de(&b.db, "S3", "222@lid", 1200);
    status_de(&b.db, "S4", "222@lid", 1250);
    salvar(
        &b.db,
        &mensagem("g1@g.us", "G1", "222@lid", 1400, "texto", "fora"),
    );
    b.db.apagar_mensagem(CONVERSA_STATUS, "S4").expect("apagar");
    let cs = b.db.listar_status(1000).expect("status");
    assert_eq!(cs.len(), 2, "contatos: {cs:?}");
    let (ana, outro) = (&cs[0], &cs[1]);
    assert_eq!(
        (
            ana.jid.as_str(),
            ana.nome.as_str(),
            ana.foto_id.as_str(),
            ana.ultima_em
        ),
        ("5562911110000@s.whatsapp.net", "Ana", "fotoAna", 1300),
        "Ana (o @lid e o telefone viram um autor só)"
    );
    let mensagens: Vec<(&str, &str)> = ana
        .mensagens
        .iter()
        .map(|m| (m.id.as_str(), m.conversa.as_str()))
        .collect();
    assert_eq!(
        mensagens,
        [("S1", CONVERSA_STATUS), ("S2", CONVERSA_STATUS)],
        "status da Ana em ordem de exibição"
    );
    assert_eq!(
        (
            outro.jid.as_str(),
            outro.nome.as_str(),
            outro.foto_id.as_str(),
            outro.ultima_em,
            outro.mensagens.len()
        ),
        ("222@lid", "222", "", 1200, 1),
        "autor sem agenda (o apagado fica de fora)"
    );
}

#[test]
fn listar_canais() {
    let b = abrir_teste();
    assert!(
        b.db.listar_canais().expect("canais").is_empty(),
        "sem canais"
    );
    salvar(
        &b.db,
        &mensagem(
            "1@newsletter",
            "N1",
            "1@newsletter",
            100,
            "texto",
            "novidade",
        ),
    );
    b.db.salvar_conversa(&conversa("2@newsletter", "Canal sem mensagem", "", ""))
        .expect("conversa");
    b.db.salvar_conversa(&conversa("1@newsletter", "Canal Um", "", ""))
        .expect("conversa");
    salvar(&b.db, &msg("A1", "grupo fica de fora"));
    let cs = b.db.listar_canais().expect("canais");
    assert_eq!(cs.len(), 2, "canais: {cs:?}");
    assert_eq!(
        (
            cs[0].jid.as_str(),
            cs[0].nome.as_str(),
            cs[0].ultima_texto.as_str(),
            cs[1].jid.as_str()
        ),
        ("1@newsletter", "Canal Um", "novidade", "2@newsletter"),
        "canais com mensagem mais recente primeiro"
    );
}

#[test]
fn definir_so_admins() {
    let b = abrir_teste();
    salvar(&b.db, &msg("A1", "oi"));
    b.db.definir_so_admins("g1@g.us", true).expect("só admins");
    assert!(
        b.db.resumo_de("g1@g.us").expect("resumo").so_admins,
        "só admins"
    );
    b.db.definir_so_admins("g1@g.us", false).expect("todos");
    assert!(
        !b.db.resumo_de("g1@g.us").expect("resumo").so_admins,
        "todos enviam"
    );
}
