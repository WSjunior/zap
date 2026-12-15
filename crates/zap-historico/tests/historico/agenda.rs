//! Mídia da conversa, busca dentro dela e agendamentos.

use zap_api::Agendamento;
use zap_historico::Mensagem;

use crate::apoio::{abrir_teste, mensagem, salvar};

#[test]
fn listar_midias_da_conversa() {
    let b = abrir_teste();
    let casos = [
        ("F", "imagem", "", true),
        ("V", "video", "", true),
        ("Velha", "imagem", "", false),
        ("D", "documento", "nota.pdf", true),
        ("L", "texto", "olha https://exemplo.com", false),
        ("T", "texto", "sem link", false),
    ];
    for ((id, tipo, texto, com_bruto), em) in casos.into_iter().zip(10..) {
        let m = Mensagem {
            bruto: if com_bruto { vec![1] } else { Vec::new() },
            ..mensagem("g@g.us", id, "x@s.whatsapp.net", em, tipo, texto)
        };
        salvar(&b.db, &m);
    }
    let ids = |categoria: &str| -> String {
        b.db.listar_midias("g@g.us", categoria, 50)
            .expect(categoria)
            .iter()
            .map(|m| format!("{} ", m.id))
            .collect()
    };
    assert_eq!(
        ids("midia"),
        "V F ",
        "mídia (só baixável, mais recente primeiro)"
    );
    assert_eq!(ids("documentos"), "D ", "documentos");
    assert_eq!(ids("links"), "L ", "links");
    assert_eq!(
        b.db.contar_midias("g@g.us").expect("contar"),
        4,
        "contagem de mídia, links e docs"
    );
}

#[test]
fn buscar_na_conversa() {
    let b = abrir_teste();
    salvar(
        &b.db,
        &mensagem(
            "a@g.us",
            "1",
            "x@s.whatsapp.net",
            1,
            "texto",
            "reunião amanhã",
        ),
    );
    salvar(
        &b.db,
        &mensagem(
            "b@g.us",
            "2",
            "x@s.whatsapp.net",
            2,
            "texto",
            "reunião hoje",
        ),
    );
    let rs =
        b.db.buscar_na_conversa("a@g.us", "reuniao", 10)
            .expect("buscar");
    assert_eq!(
        rs.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
        ["1"],
        "{rs:?}"
    );
}

#[test]
fn agendamentos() {
    let b = abrir_teste();
    let mut a = Agendamento {
        conversa: "g@g.us".to_owned(),
        tipo: "enquete".to_owned(),
        texto: "Vai ao jogo?".to_owned(),
        opcoes: vec!["Sim".to_owned(), "Não".to_owned()],
        multipla: false,
        repeticao: "semanal".to_owned(),
        dias: vec![1, 3],
        hora: "09:00".to_owned(),
        ativo: true,
        proxima: 1000,
        ..Agendamento::default()
    };
    let id = b.db.salvar_agendamento(&a).expect("criar");
    assert_ne!(id, 0, "ID do agendamento novo");
    a.id = id;
    a.hora = "10:30".to_owned();
    b.db.salvar_agendamento(&a).expect("atualizar");
    let lista = b.db.listar_agendamentos().expect("lista");
    assert_eq!(lista.len(), 1, "lista: {lista:?}");
    let l = &lista[0].agendamento;
    assert_eq!(
        (l.hora.as_str(), l.opcoes.len(), l.dias.len()),
        ("10:30", 2, 2),
        "lista: {l:?}"
    );
    assert!(!l.conversa_nome.is_empty(), "lista: {l:?}");
    assert!(
        b.db.agendamentos_vencidos(999)
            .expect("vencidos")
            .is_empty(),
        "ainda não venceu"
    );
    assert_eq!(
        b.db.agendamentos_vencidos(1000).expect("vencidos").len(),
        1,
        "venceu"
    );
    b.db.reservar_agendamento(id, 3000, true).expect("reservar");
    b.db.registrar_sucesso(id, 1000, "3EB0").expect("sucesso");
    b.db.registrar_falha(id, "sem conexão", 2000, 1000)
        .expect("falha");
    let g = b.db.agendamento_por_id(id).expect("por ID");
    assert_eq!(
        (
            g.agendamento.ultima,
            g.agendamento.ultima_mensagem.as_str(),
            g.agendamento.ultimo_erro.as_str(),
            g.agendamento.proxima,
            g.previsto,
            g.agendamento.ativo
        ),
        (1000, "3EB0", "sem conexão", 2000, 1000, true),
        "execução"
    );
    b.db.apagar_agendamento(id).expect("apagar");
    assert!(
        b.db.listar_agendamentos().expect("lista").is_empty(),
        "apagado"
    );
}
