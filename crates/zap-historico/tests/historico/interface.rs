//! Consultas da interface: lista de conversas, mensagens com paginação, não lidas, contatos,
//! busca, nomes, comunidade e álbum.

use waproto::protobuf::{Message as _, MessageField};
use waproto::whatsapp as wa;
use waproto::whatsapp::message::ImageMessage;

use zap_api::{Reacao, ResumoConversa};
use zap_historico::{ErroHistorico, Grupo, Mensagem};

use crate::apoio::{abrir_teste, contato, conversa, mensagem, salvar};

fn nomes(cs: &[ResumoConversa]) -> Vec<&str> {
    cs.iter().map(|c| c.nome.as_str()).collect()
}

fn minha(conversa: &str, id: &str, em: i64, texto: &str) -> Mensagem {
    Mensagem {
        de_mim: true,
        ..mensagem(conversa, id, "eu@s.whatsapp.net", em, "texto", texto)
    }
}

#[test]
fn listar_conversas_ordem_e_nao_lidas() {
    let b = abrir_teste();
    for (j, n) in [
        ("a@g.us", "A"),
        ("b@g.us", "B"),
        ("c@g.us", "C"),
        ("d@g.us", "D"),
    ] {
        b.db.salvar_conversa(&conversa(j, n, "grupo", ""))
            .expect("conversa");
    }
    b.db.salvar_conversa(&conversa("9@lid", "", "", "556299990000"))
        .expect("conversa");
    b.db.salvar_contato(
        &contato("556299990000@s.whatsapp.net", "556299990000", "Bruna Lima"),
        true,
    )
    .expect("contato");
    salvar(
        &b.db,
        &mensagem("a@g.us", "1", "x@s.whatsapp.net", 100, "texto", "a"),
    );
    salvar(
        &b.db,
        &mensagem("b@g.us", "2", "x@s.whatsapp.net", 200, "texto", "b"),
    );
    salvar(
        &b.db,
        &mensagem("c@g.us", "3", "x@s.whatsapp.net", 300, "texto", "c"),
    );
    salvar(
        &b.db,
        &mensagem("d@g.us", "4", "x@s.whatsapp.net", 400, "texto", "d"),
    );
    salvar(&b.db, &mensagem("9@lid", "5", "9@lid", 250, "texto", "oi"));
    salvar(&b.db, &minha("9@lid", "6", 260, "oi!"));
    salvar(
        &b.db,
        &mensagem(
            "status@broadcast",
            "7",
            "x@s.whatsapp.net",
            999,
            "texto",
            "status",
        ),
    );
    // Direta sem mensagem não aparece.
    b.db.salvar_conversa(&conversa("sem@s.whatsapp.net", "", "", ""))
        .expect("conversa");
    b.db.salvar_conversa(&conversa("vazio@g.us", "Vazio", "grupo", ""))
        .expect("conversa");
    // Grupo sem mensagem também não, como no WhatsApp.
    b.db.definir_arquivada("vazio@g.us", true)
        .expect("arquivar");
    b.db.definir_fixada("a@g.us", 10).expect("fixar");
    b.db.definir_fixada("b@g.us", 20).expect("fixar");
    b.db.definir_arquivada("d@g.us", true).expect("arquivar");
    b.db.avancar_lida("c@g.us", 300).expect("lida");

    let cs = b.db.listar_conversas(false).expect("lista");
    assert_eq!(nomes(&cs), ["B", "A", "C", "Bruna Lima"], "ordem");
    assert_eq!(
        (cs[0].fixada_em, cs[2].nao_lidas, cs[1].nao_lidas),
        (20, 0, 1),
        "fixada/não lidas: {:?}",
        &cs[..3]
    );
    assert_eq!(
        (cs[3].nao_lidas, cs[3].tipo.as_str(), cs[3].numero.as_str()),
        (1, "direta", "556299990000"),
        "minhas mensagens não contam como não lidas: {:?}",
        cs[3]
    );
    let arq = b.db.listar_conversas(true).expect("arquivadas");
    assert_eq!(nomes(&arq), ["D"], "arquivadas: {arq:?}");
    assert!(arq[0].arquivada, "arquivadas: {arq:?}");
    assert_eq!(
        b.db.contar_arquivadas().expect("contar"),
        1,
        "ContarArquivadas"
    );
    assert_eq!(
        b.db.resumo_de("9@lid").expect("resumo").nome,
        "Bruna Lima",
        "ResumoDe"
    );
}

#[test]
fn ultima_mensagem_na_lista() {
    let b = abrir_teste();
    b.db.salvar_conversa(&conversa("g@g.us", "Grupo", "grupo", ""))
        .expect("conversa");
    b.db.salvar_contato(&contato("5562@s.whatsapp.net", "5562", "Marcos"), true)
        .expect("contato");
    salvar(
        &b.db,
        &mensagem("g@g.us", "1", "5562@s.whatsapp.net", 100, "imagem", "praia"),
    );
    let u = b.db.listar_conversas(false).expect("lista").remove(0);
    assert_eq!(
        (
            u.ultima_autor.as_str(),
            u.ultima_tipo.as_str(),
            u.ultima_texto.as_str(),
            u.ultima_de_mim
        ),
        ("Marcos", "imagem", "praia", false),
        "última de outro: {u:?}"
    );
    let m = Mensagem {
        estado: "enviada".to_owned(),
        ..minha("g@g.us", "2", 200, "linda")
    };
    salvar(&b.db, &m);
    b.db.atualizar_estado("g@g.us", &["2".to_owned()], "lida")
        .expect("estado");
    let u = b.db.listar_conversas(false).expect("lista").remove(0);
    assert_eq!(
        (
            u.ultima_de_mim,
            u.ultima_estado.as_str(),
            u.ultima_texto.as_str()
        ),
        (true, "lida", "linda"),
        "última minha: {u:?}"
    );
    b.db.apagar_mensagem("g@g.us", "2").expect("apagar");
    let u = b.db.listar_conversas(false).expect("lista").remove(0);
    assert!(u.ultima_apagada, "última apagada: {u:?}");
}

#[test]
fn listar_mensagens_paginacao() {
    let b = abrir_teste();
    b.db.salvar_contato(&contato("5562@s.whatsapp.net", "5562", "Marcos"), true)
        .expect("contato");
    // Inseridas fora de ordem, como no histórico inicial: a paginação segue o horário.
    let c = Mensagem {
        cita_id: "a".to_owned(),
        ..mensagem(
            "g@g.us",
            "c",
            "5562@s.whatsapp.net",
            300,
            "texto",
            "terceira",
        )
    };
    salvar(&b.db, &c);
    salvar(&b.db, &minha("g@g.us", "a", 100, "primeira"));
    salvar(
        &b.db,
        &mensagem(
            "g@g.us",
            "b",
            "5562@s.whatsapp.net",
            200,
            "texto",
            "segunda",
        ),
    );
    let r = Reacao {
        remetente: "eu@s.whatsapp.net".to_owned(),
        emoji: "x".to_owned(),
        em: 301,
    };
    b.db.salvar_reacao("g@g.us", "c", &r).expect("reação");

    let ms =
        b.db.listar_mensagens("g@g.us", 0, 2)
            .expect("primeira página");
    let ids: Vec<&str> = ms.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, ["c", "b"], "primeira página");
    assert_eq!(ms[0].autor, "Marcos", "citação/autor");
    let cita = ms[0].cita.as_ref().expect("citação");
    assert_eq!(
        (cita.texto.as_str(), cita.de_mim),
        ("primeira", true),
        "citação/autor: {cita:?}"
    );
    let emojis: Vec<&str> = ms[0].reacoes.iter().map(|r| r.emoji.as_str()).collect();
    assert_eq!(emojis, ["x"], "reações");
    let ms2 =
        b.db.listar_mensagens("g@g.us", ms[1].seq, 2)
            .expect("segunda página");
    let ids2: Vec<(&str, &str)> = ms2
        .iter()
        .map(|m| (m.id.as_str(), m.autor.as_str()))
        .collect();
    assert_eq!(ids2, [("a", "Você")], "segunda página");
    assert_eq!(
        b.db.mensagem_por_id("g@g.us", "b")
            .expect("MensagemPorID")
            .texto,
        "segunda"
    );
    assert!(
        matches!(
            b.db.mensagem_por_id("g@g.us", "zz"),
            Err(ErroHistorico::NaoEncontrado)
        ),
        "mensagem inexistente deveria dar erro"
    );
}

#[test]
fn nao_lidas_de_e_ultima() {
    let b = abrir_teste();
    salvar(
        &b.db,
        &mensagem("g@g.us", "1", "x@s.whatsapp.net", 100, "texto", ""),
    );
    salvar(
        &b.db,
        &mensagem("g@g.us", "2", "y@s.whatsapp.net", 200, "texto", ""),
    );
    salvar(&b.db, &minha("g@g.us", "3", 300, ""));
    b.db.avancar_lida("g@g.us", 100).expect("lida");
    let ks = b.db.nao_lidas_de("g@g.us").expect("NaoLidasDe");
    let got: Vec<(&str, &str)> = ks
        .iter()
        .map(|k| (k.id.as_str(), k.remetente.as_str()))
        .collect();
    assert_eq!(got, [("2", "y@s.whatsapp.net")], "NaoLidasDe");
    let u =
        b.db.ultima_mensagem("g@g.us")
            .expect("UltimaMensagem")
            .expect("tem última");
    assert_eq!((u.id.as_str(), u.de_mim), ("3", true), "UltimaMensagem");
    assert!(
        b.db.ultima_mensagem("nada@g.us").expect("vazia").is_none(),
        "conversa vazia não tem última"
    );
}

#[test]
fn buscar_contatos() {
    let b = abrir_teste();
    b.db.salvar_contato(
        &contato("556299990000@s.whatsapp.net", "556299990000", "João Silva"),
        true,
    )
    .expect("contato");
    b.db.salvar_contato(
        &contato("551188887777@s.whatsapp.net", "551188887777", "Ana"),
        true,
    )
    .expect("contato");
    let cs = b.db.buscar_contatos("joao", 10).expect("buscar");
    assert_eq!(
        cs.iter().map(|c| c.nome.as_str()).collect::<Vec<_>>(),
        ["João Silva"],
        "por nome sem acento"
    );
    let cs = b.db.buscar_contatos("8888", 10).expect("buscar");
    assert_eq!(
        cs.iter().map(|c| c.nome.as_str()).collect::<Vec<_>>(),
        ["Ana"],
        "por número"
    );
    assert_eq!(
        b.db.buscar_contatos("", 1).expect("buscar").len(),
        1,
        "limite"
    );
}

/// O grupo traz quantas pessoas tem, contando a conta; o contato e o grupo de tamanho que o zap
/// ainda não sabe ficam sem o número.
#[test]
fn buscar_contatos_traz_os_participantes_do_grupo() {
    let b = abrir_teste();
    for (jid, nome, membros) in [
        ("120363000000000101@g.us", "Família", 4),
        ("120363000000000102@g.us", "Família antiga", 0),
    ] {
        b.db.salvar_grupo(&Grupo {
            jid: jid.to_owned(),
            nome: nome.to_owned(),
            membros,
            ..Grupo::default()
        })
        .expect("grupo");
    }
    b.db.salvar_contato(
        &contato(
            "556299990000@s.whatsapp.net",
            "556299990000",
            "Família Silva",
        ),
        true,
    )
    .expect("contato");

    let mut achados: Vec<(String, i64)> =
        b.db.buscar_contatos("familia", 10)
            .expect("buscar")
            .into_iter()
            .map(|c| (c.nome, c.participantes))
            .collect();
    achados.sort();

    assert_eq!(
        achados,
        [
            ("Família".to_owned(), 5),
            ("Família Silva".to_owned(), 0),
            ("Família antiga".to_owned(), 0),
        ]
    );
}

#[test]
fn mensagem_traz_midia() {
    let b = abrir_teste();
    let mut imagem = ImageMessage::default();
    imagem.width = Some(10);
    imagem.direct_path = Some("/v".to_owned());
    let mut bruta = wa::Message::default();
    bruta.image_message = MessageField::some(imagem);
    let i = Mensagem {
        bruto: bruta.encode_to_vec(),
        ..mensagem("g@g.us", "I", "x@s.whatsapp.net", 1, "imagem", "")
    };
    salvar(&b.db, &i);
    salvar(
        &b.db,
        &mensagem("g@g.us", "T", "x@s.whatsapp.net", 2, "texto", "oi"),
    );
    let ms = b.db.listar_mensagens("g@g.us", 0, 10).expect("mensagens");
    let midia = ms[1].midia.as_ref().expect("mídia da imagem");
    assert_eq!(
        (midia.tipo.as_str(), midia.largura),
        ("imagem", 10),
        "mídia: {midia:?}"
    );
    assert!(ms[0].midia.is_none(), "texto sem mídia: {:?}", ms[0].midia);
}

#[test]
fn buscar() {
    let b = abrir_teste();
    b.db.salvar_conversa(&conversa("g@g.us", "Viagem", "grupo", ""))
        .expect("conversa");
    b.db.salvar_contato(&contato("5562@s.whatsapp.net", "5562", "Marcos"), true)
        .expect("contato");
    let de = "5562@s.whatsapp.net";
    salvar(
        &b.db,
        &mensagem(
            "g@g.us",
            "1",
            de,
            100,
            "texto",
            "a passagem de avião chegou",
        ),
    );
    salvar(
        &b.db,
        &mensagem("g@g.us", "2", de, 200, "texto", "Avião atrasou"),
    );
    salvar(
        &b.db,
        &mensagem("g@g.us", "3", de, 300, "texto", "nada a ver"),
    );
    salvar(
        &b.db,
        &mensagem("status@broadcast", "4", de, 400, "texto", "aviao no status"),
    );
    let rs = b.db.buscar("aviao", 10).expect("buscar");
    let ids: Vec<&str> = rs.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(
        ids,
        ["2", "1"],
        "busca sem acento, mais recentes primeiro, sem status"
    );
    assert_eq!(
        (rs[0].conversa_nome.as_str(), rs[0].autor.as_str()),
        ("Viagem", "Marcos"),
        "resultado: {:?}",
        rs[0]
    );
    assert!(!rs[0].texto.is_empty(), "resultado: {:?}", rs[0]);
    assert_eq!(
        b.db.buscar("\"(av*", 10).expect("especiais").len(),
        2,
        "caracteres especiais não quebram a busca e o prefixo vale"
    );
    assert!(
        b.db.buscar("  ", 10).expect("vazia").is_empty(),
        "busca vazia"
    );
}

#[test]
fn nome_de() {
    let b = abrir_teste();
    b.db.salvar_contato(&contato("9@lid", "5562", "push"), false)
        .expect("contato");
    b.db.salvar_contato(
        &contato("5562@s.whatsapp.net", "5562", "Marcos Agenda"),
        true,
    )
    .expect("contato");
    assert_eq!(
        b.db.nome_de("9@lid"),
        "Marcos Agenda",
        "agenda vence o push name do @lid"
    );
    assert_eq!(
        b.db.nome_de("5511@s.whatsapp.net"),
        "+5511",
        "desconhecido mostra o número"
    );
}

#[test]
fn comunidade() {
    let b = abrir_teste();
    let grupos = [
        Grupo {
            jid: "com@g.us".to_owned(),
            nome: "Clube do Livro".to_owned(),
            eh_comunidade: true,
            ..Grupo::default()
        },
        Grupo {
            jid: "avisos@g.us".to_owned(),
            nome: "Avisos".to_owned(),
            comunidade: "com@g.us".to_owned(),
            eh_avisos: true,
            so_admins: true,
            ..Grupo::default()
        },
        Grupo {
            jid: "gerais@g.us".to_owned(),
            nome: "Comunicados do Clube".to_owned(),
            comunidade: "com@g.us".to_owned(),
            so_admins: true,
            sou_admin: false,
            ..Grupo::default()
        },
        Grupo {
            jid: "lid@g.us".to_owned(),
            nome: "Liderança".to_owned(),
            comunidade: "com@g.us".to_owned(),
            sou_admin: true,
            ..Grupo::default()
        },
    ];
    for g in &grupos {
        b.db.salvar_grupo(g).expect("grupo");
    }
    salvar(
        &b.db,
        &mensagem("gerais@g.us", "1", "x@s.whatsapp.net", 100, "texto", "oi"),
    );
    salvar(
        &b.db,
        &mensagem("com@g.us", "2", "x@s.whatsapp.net", 200, "texto", "mãe"),
    );
    let r = b.db.resumo_de("gerais@g.us").expect("resumo");
    assert_eq!(
        (
            r.comunidade.as_str(),
            r.comunidade_nome.as_str(),
            r.so_admins,
            r.sou_admin
        ),
        ("com@g.us", "Clube do Livro", true, false),
        "resumo: {r:?}"
    );
    let cs = b.db.listar_conversas(false).expect("lista");
    assert!(
        cs.iter().all(|c| c.jid != "com@g.us"),
        "a comunidade-mãe não aparece na lista, como no WhatsApp"
    );
    let gs = b.db.grupos_da_comunidade("com@g.us").expect("grupos");
    assert_eq!(
        gs.len(),
        3,
        "grupos da comunidade (avisos primeiro): {gs:?}"
    );
    assert_eq!(
        gs[0].jid, "avisos@g.us",
        "grupos da comunidade (avisos primeiro): {gs:?}"
    );
    let gerais = Grupo {
        jid: "gerais@g.us".to_owned(),
        nome: "Comunicados do Clube".to_owned(),
        comunidade: "com@g.us".to_owned(),
        ..Grupo::default()
    };
    b.db.salvar_grupo(&gerais).expect("grupo");
    assert!(
        !b.db.resumo_de("gerais@g.us").expect("resumo").so_admins,
        "atualização desliga só admins"
    );
}

/// Foto do álbum `album` (fora de álbum, vazio).
fn foto(id: &str, album: &str, em: i64) -> Mensagem {
    let mut bruto = wa::Message::default();
    bruto.image_message = MessageField::some(ImageMessage::default());
    if !album.is_empty() {
        let mut pai = wa::MessageKey::default();
        pai.id = Some(album.to_owned());
        let mut associacao = wa::MessageAssociation::default();
        associacao.association_type = Some(wa::message_association::AssociationType::MEDIA_ALBUM);
        associacao.parent_message_key = MessageField::some(pai);
        let mut contexto = wa::MessageContextInfo::default();
        contexto.message_association = MessageField::some(associacao);
        bruto.message_context_info = MessageField::some(contexto);
    }
    Mensagem {
        bruto: bruto.encode_to_vec(),
        ..mensagem("g@g.us", id, "5562@s.whatsapp.net", em, "imagem", "")
    }
}

#[test]
fn itens_do_album_levam_o_album_e_a_reacao_dada_a_ele() {
    let b = abrir_teste();
    salvar(&b.db, &foto("f2", "ALB1", 101));
    salvar(&b.db, &foto("f1", "ALB1", 100));
    salvar(&b.db, &foto("f3", "ALB2", 102));
    salvar(&b.db, &foto("solta", "", 103));
    let reacao = |remetente: &str, emoji: &str, em: i64| Reacao {
        remetente: remetente.to_owned(),
        emoji: emoji.to_owned(),
        em,
    };
    b.db.salvar_reacao("g@g.us", "ALB1", &reacao("5562@s.whatsapp.net", "x", 110))
        .expect("reação ao álbum");
    b.db.salvar_reacao("g@g.us", "f2", &reacao("5563@s.whatsapp.net", "y", 111))
        .expect("reação à foto");

    assert_eq!(
        b.db.itens_do_album("g@g.us", "ALB1").expect("itens"),
        ["f1", "f2"]
    );
    assert!(
        b.db.itens_do_album("g@g.us", "solta")
            .expect("sem álbum")
            .is_empty()
    );
    let lidas: Vec<(String, String, Vec<String>)> =
        b.db.listar_mensagens("g@g.us", 0, 10)
            .expect("página")
            .into_iter()
            .map(|m| {
                let emojis = m.reacoes.into_iter().map(|r| r.emoji).collect();
                (m.id, m.album, emojis)
            })
            .collect();
    let esperada = |id: &str, album: &str, emojis: &[&str]| {
        let emojis = emojis.iter().map(|e| (*e).to_owned()).collect();
        (id.to_owned(), album.to_owned(), emojis)
    };
    assert_eq!(
        lidas,
        [
            esperada("solta", "", &[]),
            esperada("f3", "ALB2", &[]),
            esperada("f2", "ALB1", &["x", "y"]),
            esperada("f1", "ALB1", &["x"]),
        ]
    );
}
