//! Estado das conversas: resolução por número e pelo `@lid`, leitura, entrega, edição, reações,
//! `meta`, votos e grupos.

use std::collections::BTreeMap;

use jiff::Timestamp;
use waproto::protobuf::{Message as _, MessageField};
use waproto::whatsapp as wa;
use waproto::whatsapp::message::{PollCreationMessage, poll_creation_message};

use zap_api::{Reacao, Voto};
use zap_historico::{Grupo, Mensagem};

use crate::apoio::{abrir_teste, contato, conversa, linha, mensagem, msg, salvar};

/// Instante fixo dos avisos de sistema.
const AGORA: Timestamp = Timestamp::constant(1_700_000_000, 0);

fn jids(lista: &[&str]) -> Vec<String> {
    lista.iter().map(|j| (*j).to_owned()).collect()
}

fn grupo(jid: &str, nome: &str) -> Grupo {
    Grupo {
        jid: jid.to_owned(),
        nome: nome.to_owned(),
        ..Grupo::default()
    }
}

fn voto(votante: &str, opcoes: &[&str], em: i64) -> Voto {
    Voto {
        votante: votante.to_owned(),
        opcoes: jids(opcoes),
        em,
        ..Voto::default()
    }
}

#[test]
fn resolver_conversa_por_numero() {
    let b = abrir_teste();
    b.db.salvar_conversa(&conversa("1@lid", "", "", "556299990000"))
        .expect("salvar");
    assert_eq!(
        b.db.resolver_conversa(&["556299990000@s.whatsapp.net", "1@lid"]),
        "1@lid",
        "pelo LID existente"
    );
    assert_eq!(
        b.db.resolver_conversa(&["556299990000@s.whatsapp.net"]),
        "1@lid",
        "pelo telefone de uma conversa @lid"
    );
    assert_eq!(
        b.db.resolver_conversa(&["5511@s.whatsapp.net", "9@lid"]),
        "5511@s.whatsapp.net",
        "sem conversa existente deveria ficar o primeiro"
    );
}

#[test]
fn estado_conversa() {
    let b = abrir_teste();
    for j in ["a@g.us", "b@g.us", "c@g.us"] {
        b.db.salvar_conversa(&conversa(j, "", "", ""))
            .expect("salvar");
    }
    b.db.definir_arquivada("a@g.us", true).expect("arquivar");
    b.db.definir_fixada("b@g.us", 1234).expect("fixar");
    b.db.definir_silenciada("c@g.us", -1).expect("silenciar");
    b.db.definir_favoritas(&jids(&["a@g.us", "b@g.us"]))
        .expect("favoritas");
    b.db.definir_favoritas(&jids(&["b@g.us", "c@g.us"]))
        .expect("favoritas");
    let got = linha(
        &b.db,
        "SELECT group_concat(jid || ':' || arquivada || ':' || COALESCE(fixada_em, '-') || ':' ||
		COALESCE(silenciada_ate, '-') || ':' || favorita, ' ') FROM (SELECT * FROM conversas ORDER BY jid)",
    );
    assert_eq!(
        got,
        ["a@g.us:1:-:-:0 b@g.us:0:1234:-:1 c@g.us:0:-:-1:1"],
        "estado"
    );
    b.db.definir_arquivada("a@g.us", false)
        .expect("desarquivar");
    b.db.definir_fixada("b@g.us", 0).expect("desafixar");
    b.db.definir_silenciada("c@g.us", 0).expect("reativar");
    let got = linha(
        &b.db,
        "SELECT group_concat(jid || ':' || arquivada || ':' || COALESCE(fixada_em, '-') || ':' ||
		COALESCE(silenciada_ate, '-'), ' ') FROM (SELECT * FROM conversas ORDER BY jid)",
    );
    assert_eq!(
        got,
        ["a@g.us:0:-:- b@g.us:0:-:- c@g.us:0:-:-"],
        "desfazer estado"
    );
}

#[test]
fn estado_em_conversa_inexistente_cria_conversa() {
    let b = abrir_teste();
    b.db.definir_arquivada("novo@g.us", true).expect("arquivar");
    assert_eq!(
        linha(
            &b.db,
            "SELECT tipo, arquivada FROM conversas WHERE jid = 'novo@g.us'"
        ),
        ["grupo", "1"]
    );
}

#[test]
fn leitura() {
    let b = abrir_teste();
    let mut m = msg("A1", "oi");
    m.em = 100;
    salvar(&b.db, &m);
    b.db.marcar_nao_lida("g1@g.us").expect("não lida");
    assert_eq!(
        linha(&b.db, "SELECT lida_ate, marcada_nao_lida FROM conversas"),
        ["0", "1"],
        "marcada não lida"
    );
    b.db.marcar_lida("g1@g.us").expect("lida");
    assert_eq!(
        linha(&b.db, "SELECT lida_ate, marcada_nao_lida FROM conversas"),
        ["100", "0"],
        "marcada lida"
    );
    b.db.avancar_lida("g1@g.us", 50).expect("avançar");
    assert_eq!(
        linha(&b.db, "SELECT lida_ate FROM conversas"),
        ["100"],
        "AvancarLida não pode retroceder"
    );
    b.db.avancar_lida("g1@g.us", 150).expect("avançar");
    assert_eq!(
        linha(&b.db, "SELECT lida_ate FROM conversas"),
        ["150"],
        "AvancarLida"
    );
}

#[test]
fn estado_entrega_so_avanca() {
    let b = abrir_teste();
    for id in ["A1", "A2"] {
        let mut m = msg(id, "oi");
        m.de_mim = true;
        m.estado = "enviada".to_owned();
        salvar(&b.db, &m);
    }
    let mudaram = [
        b.db.atualizar_estado("g1@g.us", &jids(&["A1", "A2"]), "lida")
            .expect("lida"),
        b.db.atualizar_estado("g1@g.us", &jids(&["A1"]), "entregue")
            .expect("entregue"),
        b.db.atualizar_estado("g1@g.us", &jids(&["A2"]), "erro")
            .expect("erro"),
    ];
    assert_eq!(mudaram, [2, 0, 0], "só conta a mensagem que mudou");
    assert_eq!(
        linha(
            &b.db,
            "SELECT group_concat(id || ':' || estado, ' ') FROM (SELECT * FROM mensagens ORDER BY id)"
        ),
        ["A1:lida A2:lida"],
        "estado não pode regredir"
    );
    let mut m = msg("A3", "oi");
    m.de_mim = true;
    m.estado = "enviada".to_owned();
    salvar(&b.db, &m);
    b.db.atualizar_estado("g1@g.us", &jids(&["A3"]), "erro")
        .expect("erro");
    assert_eq!(
        linha(&b.db, "SELECT estado FROM mensagens WHERE id = 'A3'"),
        ["erro"],
        "erro vale a partir de enviada"
    );
}

#[test]
fn editar_e_apagar() {
    let b = abrir_teste();
    salvar(&b.db, &msg("A1", "reunião amanhã"));
    salvar(&b.db, &msg("A2", "segredo"));
    b.db.editar_mensagem("g1@g.us", "A1", "reunião cancelada")
        .expect("editar");
    b.db.apagar_mensagem("g1@g.us", "A2").expect("apagar");
    assert_eq!(
        linha(
            &b.db,
            "SELECT texto, editada FROM mensagens WHERE id = 'A1'"
        ),
        ["reunião cancelada", "1"],
        "edição"
    );
    assert_eq!(
        linha(
            &b.db,
            "SELECT texto IS NULL, apagada FROM mensagens WHERE id = 'A2'"
        ),
        ["1", "1"],
        "revogação"
    );
    assert_eq!(
        linha(
            &b.db,
            "SELECT count(*) FROM mensagens_fts WHERE mensagens_fts MATCH 'cancelada'"
        ),
        ["1"],
        "FTS deveria achar o texto editado"
    );
    assert_eq!(
        linha(
            &b.db,
            "SELECT count(*) FROM mensagens_fts WHERE mensagens_fts MATCH 'segredo'"
        ),
        ["0"],
        "FTS não pode achar mensagem apagada"
    );
}

#[test]
fn reacoes() {
    let b = abrir_teste();
    let mut r = Reacao {
        remetente: "x@s.whatsapp.net".to_owned(),
        emoji: "a".to_owned(),
        em: 10,
    };
    b.db.salvar_reacao("g1@g.us", "A1", &r).expect("reagir");
    r.emoji = "b".to_owned();
    r.em = 20;
    b.db.salvar_reacao("g1@g.us", "A1", &r).expect("reagir");
    assert_eq!(
        linha(&b.db, "SELECT count(*), max(emoji), max(em) FROM reacoes"),
        ["1", "b", "20"],
        "troca de reação"
    );
    r.emoji = String::new();
    b.db.salvar_reacao("g1@g.us", "A1", &r).expect("remover");
    assert_eq!(
        linha(&b.db, "SELECT count(*) FROM reacoes"),
        ["0"],
        "emoji vazio remove"
    );
}

#[test]
fn meta() {
    let b = abrir_teste();
    assert_eq!(b.db.meta("x").expect("ausente"), "");
    b.db.definir_meta("x", "1").expect("definir");
    b.db.definir_meta("x", "2").expect("definir");
    assert_eq!(b.db.meta("x").expect("meta"), "2");
}

#[test]
fn definir_foto() {
    let b = abrir_teste();
    b.db.definir_foto("g1@g.us", "F1", 99).expect("foto");
    assert_eq!(
        linha(&b.db, "SELECT foto_id, foto_buscada_em FROM conversas"),
        ["F1", "99"],
        "foto"
    );
    b.db.definir_foto("g1@g.us", "", 100).expect("foto");
    assert_eq!(
        linha(
            &b.db,
            "SELECT foto_id IS NULL, foto_buscada_em FROM conversas"
        ),
        ["1", "100"],
        "sem foto"
    );
    b.db.definir_foto("g1@g.us", "F2", 100).expect("foto");
    b.db.invalidar_foto("g1@g.us").expect("invalidar");
    assert_eq!(
        linha(&b.db, "SELECT foto_id, foto_buscada_em FROM conversas"),
        ["F2", "0"],
        "invalidar mantém a foto atual até a nova busca"
    );
}

#[test]
fn auxiliares_das_acoes() {
    let b = abrir_teste();
    let mut m = msg("A1", "oi");
    m.bruto = vec![9];
    salvar(&b.db, &m);
    assert_eq!(
        b.db.bruto_de("g1@g.us", "A1").expect("bruto"),
        Some(vec![9]),
        "BrutoDe"
    );
    assert_eq!(
        b.db.bruto_de("g1@g.us", "nada").expect("bruto"),
        None,
        "BrutoDe inexistente"
    );
    for j in ["a@g.us", "b@g.us"] {
        salvar(&b.db, &mensagem(j, "x", "y@s.whatsapp.net", 1, "texto", ""));
    }
    b.db.definir_fixada("a@g.us", 1).expect("fixar");
    b.db.definir_fixada("b@g.us", 2).expect("fixar");
    b.db.definir_arquivada("b@g.us", true).expect("arquivar");
    assert_eq!(b.db.contar_fixadas().expect("contar"), 2, "ContarFixadas");
    assert_eq!(
        b.db.foto_de("zz@g.us").expect("foto"),
        (String::new(), 0),
        "FotoDe sem conversa"
    );
    b.db.definir_foto("g1@g.us", "F1", 50).expect("foto");
    assert_eq!(
        b.db.foto_de("g1@g.us").expect("foto"),
        ("F1".to_owned(), 50),
        "FotoDe"
    );
}

#[test]
fn resolver_prefere_conversa_com_mensagem() {
    let b = abrir_teste();
    b.db.salvar_conversa(&conversa("1@lid", "", "", "556299990000"))
        .expect("salvar");
    salvar(&b.db, &mensagem("1@lid", "A", "1@lid", 10, "texto", ""));
    // Linha vazia criada por evento anterior.
    b.db.salvar_conversa(&conversa("556299990000@s.whatsapp.net", "", "", ""))
        .expect("salvar");
    assert_eq!(
        b.db.resolver_conversa(&["556299990000@s.whatsapp.net", "1@lid"]),
        "1@lid",
        "a linha com mensagens (visível) deve vencer"
    );
    assert_eq!(
        b.db.resolver_conversa(&["556299990000@s.whatsapp.net"]),
        "1@lid",
        "pelo telefone, a conversa @lid com mensagens deve vencer a linha vazia"
    );
}

#[test]
fn contar_fixadas_so_visiveis() {
    let b = abrir_teste();
    b.db.definir_fixada("vazia@s.whatsapp.net", 5)
        .expect("fixar");
    salvar(&b.db, &msg("A1", "oi"));
    b.db.definir_fixada("g1@g.us", 6).expect("fixar");
    assert_eq!(
        b.db.contar_fixadas().expect("contar"),
        1,
        "linha sem mensagem não conta no limite de fixadas"
    );
}

#[test]
fn votos() {
    let b = abrir_teste();
    salvar(
        &b.db,
        &mensagem("g@g.us", "E1", "x@s.whatsapp.net", 1, "enquete", "Pizza?"),
    );
    b.db.salvar_contato(&contato("a@s.whatsapp.net", "a", "Ana"), true)
        .expect("contato");
    b.db.salvar_voto("g@g.us", "E1", &voto("a@s.whatsapp.net", &["Sim"], 10))
        .expect("votar");
    b.db.salvar_voto(
        "g@g.us",
        "E1",
        &voto("b@s.whatsapp.net", &["Sim", "Talvez"], 11),
    )
    .expect("votar");
    b.db.salvar_voto("g@g.us", "E1", &voto("a@s.whatsapp.net", &["Não"], 12))
        .expect("votar");
    let m = b.db.mensagem_por_id("g@g.us", "E1").expect("mensagem");
    assert_eq!(m.votos.len(), 2, "votos: {:?}", m.votos);
    let por_votante: BTreeMap<&str, &[String]> = m
        .votos
        .iter()
        .map(|v| (v.votante.as_str(), v.opcoes.as_slice()))
        .collect();
    assert_eq!(por_votante["a@s.whatsapp.net"], ["Não"], "voto trocado");
    let nomes: BTreeMap<&str, &str> = m
        .votos
        .iter()
        .map(|v| (v.votante.as_str(), v.nome.as_str()))
        .collect();
    assert_eq!(nomes["a@s.whatsapp.net"], "Ana", "nomes de quem votou");
    assert_eq!(nomes["b@s.whatsapp.net"], "+b", "nomes de quem votou");
    b.db.salvar_voto("g@g.us", "E1", &voto("b@s.whatsapp.net", &[], 13))
        .expect("retirar");
    let m = b.db.mensagem_por_id("g@g.us", "E1").expect("mensagem");
    assert_eq!(m.votos.len(), 2, "voto retirado: {:?}", m.votos);
    assert!(m.votos[1].opcoes.is_empty(), "voto retirado: {:?}", m.votos);
}

#[test]
fn votos_em_enquete_gravada_como_outro() {
    let b = abrir_teste();
    let mut enquete = PollCreationMessage::default();
    enquete.name = Some("x".to_owned());
    enquete.options = ["Sim", "Não"]
        .iter()
        .map(|n| {
            let mut o = poll_creation_message::Option::default();
            o.option_name = Some((*n).to_owned());
            o
        })
        .collect();
    let mut bruta = wa::Message::default();
    bruta.poll_creation_message_v3 = MessageField::some(enquete);
    let m = Mensagem {
        bruto: bruta.encode_to_vec(),
        ..mensagem("g@g.us", "E0", "x@s.whatsapp.net", 1, "outro", "x")
    };
    salvar(&b.db, &m);
    b.db.salvar_voto("g@g.us", "E0", &voto("a@s.whatsapp.net", &["Sim"], 2))
        .expect("votar");
    let m = b.db.mensagem_por_id("g@g.us", "E0").expect("mensagem");
    assert_eq!(
        m.votos.len(),
        1,
        "enquete antiga (tipo outro) também mostra votos: {:?}",
        m.votos
    );
}

#[test]
fn saiu_do_grupo() {
    let b = abrir_teste();
    b.db.salvar_grupo(&grupo("g@g.us", "Futebol"))
        .expect("grupo");
    b.db.salvar_aviso("g@g.us", "Você criou o grupo \"Futebol\"", 100, AGORA)
        .expect("aviso");
    b.db.definir_saiu("g@g.us", true).expect("saiu");
    assert!(
        b.db.resumo_de("g@g.us").expect("resumo").saiu,
        "deveria marcar a saída"
    );
    b.db.definir_saiu("g@g.us", false).expect("voltou");
    assert!(
        !b.db.resumo_de("g@g.us").expect("resumo").saiu,
        "deveria voltar a participar"
    );
}

#[test]
fn aviso_de_sistema_faz_o_grupo_aparecer() {
    let b = abrir_teste();
    b.db.salvar_grupo(&grupo("g@g.us", "Novo")).expect("grupo");
    assert!(
        b.db.listar_conversas(false).expect("lista").is_empty(),
        "grupo sem mensagem não aparece"
    );
    b.db.salvar_aviso("g@g.us", "Você criou o grupo \"Novo\"", 100, AGORA)
        .expect("aviso");
    let cs = b.db.listar_conversas(false).expect("lista");
    assert_eq!(cs.len(), 1, "aviso: {cs:?}");
    assert_eq!(cs[0].ultima_tipo, "sistema");
    assert_eq!(cs[0].ultima_texto, "Você criou o grupo \"Novo\"");
    assert_eq!(cs[0].nao_lidas, 0);
}

#[test]
fn ultima_mensagem_ignora_aviso_de_sistema() {
    let b = abrir_teste();
    salvar(
        &b.db,
        &mensagem("g@g.us", "REAL", "a@s.whatsapp.net", 10, "texto", "oi"),
    );
    b.db.salvar_aviso("g@g.us", "Você saiu", 20, AGORA)
        .expect("aviso");
    let k = b.db.ultima_mensagem("g@g.us").expect("última");
    assert_eq!(
        k.map(|k| k.id).as_deref(),
        Some("REAL"),
        "o aviso local não existe no WhatsApp"
    );
}

#[test]
fn conciliar_grupos() {
    let b = abrir_teste();
    for j in ["a@g.us", "b@g.us", "c@g.us"] {
        b.db.salvar_grupo(&grupo(j, "")).expect("grupo");
    }
    b.db.definir_saiu("c@g.us", true).expect("saiu");
    b.db.salvar_conversa(&conversa("5511@s.whatsapp.net", "", "direta", ""))
        .expect("conversa");
    b.db.conciliar_grupos(&jids(&["a@g.us", "c@g.us"]))
        .expect("conciliar");
    for (j, quer) in [
        ("a@g.us", false),
        ("b@g.us", true),
        ("c@g.us", false),
        ("5511@s.whatsapp.net", false),
    ] {
        assert_eq!(b.db.resumo_de(j).expect("resumo").saiu, quer, "{j}");
    }
}

#[test]
fn unificar_conversas_lid() {
    let b = abrir_teste();
    let (lid, pn) = ("100000000000031@lid", "551190000031@s.whatsapp.net");
    b.db.salvar_conversa(&conversa(pn, "", "direta", "551190000031"))
        .expect("conversa");
    b.db.salvar_conversa(&conversa(lid, "", "direta", "551190000031"))
        .expect("conversa");
    salvar(&b.db, &mensagem(pn, "A", pn, 10, "texto", "antiga"));
    salvar(
        &b.db,
        &Mensagem {
            de_mim: true,
            ..mensagem(lid, "B", "eu@s.whatsapp.net", 20, "texto", "Ja pedi")
        },
    );
    salvar(&b.db, &mensagem(lid, "A", lid, 10, "texto", "antiga")); // repetida
    let r = Reacao {
        remetente: lid.to_owned(),
        emoji: "x".to_owned(),
        em: 21,
    };
    b.db.salvar_reacao(lid, "B", &r).expect("reação");
    b.db.definir_fixada(lid, 5).expect("fixar");
    assert_eq!(b.db.unificar_conversas_lid().expect("unificar"), 1);
    let cs = b.db.listar_conversas(false).expect("lista");
    assert_eq!(cs.len(), 1, "lista: {cs:?}");
    assert_eq!(cs[0].jid, pn);
    assert_eq!(cs[0].ultima_texto, "Ja pedi");
    assert_ne!(cs[0].fixada_em, 0);
    let ms = b.db.listar_mensagens(pn, 0, 10).expect("mensagens");
    assert_eq!(ms.len(), 2, "mensagens unidas: {ms:?}");
    assert_eq!(ms[0].reacoes.len(), 1, "mensagens unidas: {ms:?}");
    assert_eq!(
        b.db.unificar_conversas_lid().expect("unificar"),
        0,
        "segunda passada não deveria achar nada"
    );
}

#[test]
fn resolver_conversa_pelo_lid_acha_o_telefone() {
    let b = abrir_teste();
    b.db.salvar_contato(&contato("1332@lid", "551190000031", "Lia"), true)
        .expect("contato");
    salvar(
        &b.db,
        &mensagem("551190000031@s.whatsapp.net", "A", "x", 10, "texto", "oi"),
    );
    assert_eq!(
        b.db.resolver_conversa(&["1332@lid"]),
        "551190000031@s.whatsapp.net",
        "app state pelo @lid deveria cair no telefone"
    );
}

#[test]
fn ler_pelo_celular_nao_esconde_a_nao_lida_do_mesmo_segundo() {
    let b = abrir_teste();
    for (id, em) in [("A", 100), ("B", 200), ("C", 200), ("D", 300)] {
        salvar(
            &b.db,
            &Mensagem {
                em,
                ..msg(id, "oi")
            },
        );
    }
    // Duas não lidas no celular: D e C; B, lida, é do mesmo segundo de C.
    b.db.ler_pelo_celular("g1@g.us", 2, 300).expect("ler");
    let nao_lidas = b.db.resumo_de("g1@g.us").expect("resumo").nao_lidas;
    // A leitura vai em segundos: B, do segundo de C, volta junto, e nenhuma não lida some.
    assert_eq!(nao_lidas, 3, "B, C e D");
}
