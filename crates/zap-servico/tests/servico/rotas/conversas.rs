//! Consultas da página: lista, resumo e mensagens das conversas, busca, comunidade, favoritas,
//! recibos, status, canais, contatos e as consultas ao WhatsApp (bloqueados, número e convite).

use wacore_binary::Jid;

use zap_api::{Contato, Recibo};
use zap_historico::{Conversa, Grupo, Mensagem};
use zap_motor_contrato::{ErroMotor, ResultadoNumero};

use super::AmbienteRotas;
use crate::acoes::recebida;
use crate::apoio::{GRUPO, MARCOS, jid};

const COMUNIDADE: &str = "120363000000000009@g.us";
const AVISOS: &str = "120363000000000002@g.us";

fn com_texto(mut m: Mensagem, texto: &str) -> Mensagem {
    m.texto = texto.to_owned();
    m
}

fn grupo(ambiente: &AmbienteRotas, jid: &str, nome: &str, comunidade: &str) {
    ambiente
        .base
        .historico
        .salvar_grupo(&Grupo {
            jid: jid.to_owned(),
            nome: nome.to_owned(),
            comunidade: comunidade.to_owned(),
            ..Grupo::default()
        })
        .expect("salvar grupo");
}

#[tokio::test]
async fn rota_listar_conversas_e_arquivadas() {
    let ambiente = AmbienteRotas::novo();
    grupo(&ambiente, GRUPO, "Grupo", "");
    ambiente
        .base
        .salvar(com_texto(recebida(GRUPO, "A1", MARCOS, 10), "oi"));
    ambiente
        .base
        .historico
        .definir_arquivada(GRUPO, true)
        .expect("arquivar");

    let r = ambiente.get("/api/conversas?arquivadas=1").await;

    assert_eq!(r.status, 200, "{r:?}");
    let corpo = r.json();
    assert_eq!(corpo["arquivadas"], 1, "{corpo}");
    assert_eq!(corpo["conversas"].as_array().map(Vec::len), Some(1));
    assert_eq!(corpo["conversas"][0]["jid"], GRUPO);
    let r = ambiente.get("/api/conversas").await;
    assert_eq!(r.json()["conversas"], serde_json::json!([]), "{r:?}");
    assert_eq!(
        r.cabecalho("content-type"),
        "application/json; charset=utf-8"
    );
    assert_eq!(r.cabecalho("cache-control"), "no-store");

    let r = ambiente.get(&format!("/api/conversas/{GRUPO}")).await;
    assert!(
        r.status == 200 && r.texto().contains(r#""nome":"Grupo""#),
        "resumo: {r:?}"
    );
    let r = ambiente.get("/api/conversas/120363999999999999@g.us").await;
    assert_eq!(
        (r.status, r.texto()),
        (404, "{\"erro\":\"conversa não encontrada\"}\n".to_owned())
    );
}

#[tokio::test]
async fn rota_mensagens_limite_e_antes() {
    let ambiente = AmbienteRotas::novo();
    for n in 1..=250 {
        ambiente
            .base
            .salvar(recebida(GRUPO, &format!("M{n:03}"), MARCOS, n));
    }
    let quantas = |r: &super::Resposta| {
        assert_eq!(r.status, 200, "{r:?}");
        r.json()["mensagens"].as_array().map_or(0, Vec::len)
    };

    let r = ambiente
        .get(&format!("/api/conversas/{GRUPO}/mensagens?limite=5000"))
        .await;
    assert_eq!(quantas(&r), 200, "limite cortado em 200");
    let r = ambiente
        .get(&format!("/api/conversas/{GRUPO}/mensagens"))
        .await;
    assert_eq!(quantas(&r), 50, "limite padrão");
    let r = ambiente
        .get(&format!(
            "/api/conversas/{GRUPO}/mensagens?antes=77&limite=5000"
        ))
        .await;
    assert_eq!(quantas(&r), 76, "só as anteriores à 77");

    let r = ambiente
        .get(&format!("/api/conversas/{GRUPO}/mensagens?antes=abc"))
        .await;
    assert_eq!(
        (r.status, r.texto()),
        (400, "{\"erro\":\"antes inválido\"}\n".to_owned())
    );
}

#[tokio::test]
async fn rota_comunidade() {
    let ambiente = AmbienteRotas::novo();
    grupo(&ambiente, AVISOS, "Avisos", COMUNIDADE);

    let r = ambiente
        .get(&format!("/api/comunidades/{COMUNIDADE}"))
        .await;

    assert!(
        r.status == 200 && r.texto().contains(r#""nome":"Avisos""#),
        "{r:?}"
    );
}

#[tokio::test]
async fn rota_busca_geral_e_na_conversa() {
    let ambiente = AmbienteRotas::novo();
    ambiente.base.salvar(com_texto(
        recebida(GRUPO, "A1", MARCOS, 10),
        "viagem de férias",
    ));

    let r = ambiente.get("/api/busca?q=viagem").await;
    assert!(
        r.status == 200 && r.texto().contains(r#""id":"A1""#),
        "busca: {r:?}"
    );
    let r = ambiente
        .get(&format!("/api/busca?q=viagem&conversa={GRUPO}"))
        .await;
    assert!(
        r.status == 200 && r.texto().contains(r#""id":"A1""#),
        "busca na conversa: {r:?}"
    );
    let r = ambiente
        .get("/api/busca?q=viagem&conversa=120363999999999999@g.us")
        .await;
    assert_eq!(r.json()["mensagens"], serde_json::json!([]), "{r:?}");
}

#[tokio::test]
async fn rota_resumo_expoe_temporarias() {
    let ambiente = AmbienteRotas::novo();
    ambiente
        .base
        .historico
        .salvar_conversa(&Conversa {
            jid: MARCOS.to_owned(),
            nome: "Marcos".to_owned(),
            ..Conversa::default()
        })
        .expect("salvar conversa");
    ambiente
        .base
        .historico
        .definir_temporarias(MARCOS, 86_400)
        .expect("temporárias");

    let r = ambiente.get(&format!("/api/conversas/{MARCOS}")).await;

    assert!(
        r.status == 200 && r.texto().contains(r#""temporarias":86400"#),
        "{r:?}"
    );
}

#[tokio::test]
async fn rota_foco_e_contatos() {
    let ambiente = AmbienteRotas::novo();
    ambiente
        .base
        .historico
        .salvar_contato(
            &Contato {
                jid: MARCOS.to_owned(),
                nome: "ana".to_owned(),
                numero: "556299990000".to_owned(),
                ..Default::default()
            },
            true,
        )
        .expect("contato");

    let r = ambiente
        .post(
            "/api/foco",
            &format!(r#"{{"conversa":"{GRUPO}","focada":true}}"#),
        )
        .await;
    assert_eq!(
        (r.status, r.texto()),
        (200, "{\"ok\":true}\n".to_owned()),
        "foco"
    );
    let r = ambiente.get("/api/contatos?q=ana").await;
    assert!(
        r.status == 200 && r.texto().contains(r#""nome":"ana""#),
        "contatos: {r:?}"
    );
    let r = ambiente.get("/api/contatos?q=ana&conta=pessoal").await;
    assert!(
        r.texto().contains(r#""nome":"ana""#),
        "conta pessoal: {r:?}"
    );
}

#[tokio::test]
async fn rota_get_do_cliente_nativo() {
    let ambiente = AmbienteRotas::novo();
    ambiente
        .base
        .salvar(com_texto(recebida(GRUPO, "F1", MARCOS, 10), "guardar"));
    ambiente
        .base
        .historico
        .definir_mensagem_favorita(GRUPO, "F1", true)
        .expect("favoritar");

    let r = ambiente.get("/api/favoritas").await;
    let corpo = r.json();
    assert!(
        r.status == 200
            && corpo["total"] == 1
            && corpo["mensagens"][0]["id"] == "F1"
            && r.texto().contains(r#""favorita":true"#),
        "favoritas: {r:?}"
    );

    ambiente.motor().programar(
        "lista_de_bloqueio",
        Ok::<Vec<Jid>, ErroMotor>(vec![jid("1@s.whatsapp.net")]),
    );
    let r = ambiente.get("/api/bloqueados").await;
    assert_eq!(
        (r.status, r.texto().trim()),
        (200, r#"{"jids":["1@s.whatsapp.net"]}"#),
        "bloqueados"
    );

    ambiente.motor().programar(
        "numeros_no_whatsapp",
        Ok::<_, ErroMotor>(vec![ResultadoNumero {
            jid: jid("5511999990000@s.whatsapp.net"),
            telefone: None,
            lid: None,
            registrado: true,
        }]),
    );
    let r = ambiente.get("/api/numero?n=5511999990000").await;
    assert_eq!(
        (r.status, r.texto().trim()),
        (200, r#"{"jid":"5511999990000@s.whatsapp.net"}"#),
        "número com WhatsApp"
    );
    ambiente.motor().programar(
        "numeros_no_whatsapp",
        Ok::<_, ErroMotor>(Vec::<ResultadoNumero>::new()),
    );
    let r = ambiente.get("/api/numero?n=5511000000000").await;
    assert_eq!(
        (r.status, r.texto().trim()),
        (200, r#"{"jid":""}"#),
        "número sem WhatsApp"
    );
    let r = ambiente.get("/api/numero?n=abc").await;
    assert!(
        r.status == 400 && r.texto().contains(r#""erro""#),
        "número inválido: {r:?}"
    );

    ambiente.motor().programar(
        "link_de_convite",
        Ok::<_, ErroMotor>("https://chat.whatsapp.com/ABC".to_owned()),
    );
    let r = ambiente
        .get(&format!("/api/conversas/{GRUPO}/convite"))
        .await;
    assert_eq!(
        (r.status, r.texto().trim()),
        (200, r#"{"link":"https://chat.whatsapp.com/ABC"}"#),
        "convite"
    );
    let r = ambiente
        .get("/api/conversas/1@s.whatsapp.net/convite")
        .await;
    assert!(
        r.status == 400 && r.texto().contains("só grupos"),
        "convite de conversa individual: {r:?}"
    );
}

#[tokio::test]
async fn rota_recibos_status_e_canais() {
    let ambiente = AmbienteRotas::novo();
    ambiente.base.salvar(Mensagem {
        de_mim: true,
        ..recebida(GRUPO, "A1", crate::apoio::TELEFONE_PROPRIO, 10)
    });
    ambiente
        .base
        .historico
        .salvar_contato(
            &Contato {
                jid: "1@lid".to_owned(),
                nome: "Ana".to_owned(),
                numero: String::new(),
                ..Default::default()
            },
            true,
        )
        .expect("contato");
    ambiente
        .base
        .historico
        .salvar_recibo(GRUPO, &["A1".to_owned()], "1@lid", "lida", 10)
        .expect("recibo");

    let r = ambiente
        .get(&format!("/api/conversas/{GRUPO}/mensagens/A1/recibos"))
        .await;
    let recibos: Vec<Recibo> =
        serde_json::from_value(r.json()["recibos"].clone()).expect("recibos");
    assert!(
        r.status == 200
            && recibos.len() == 1
            && recibos[0].participante == "1@lid"
            && recibos[0].estado == "lida",
        "recibos: {r:?}"
    );
    let r = ambiente
        .get(&format!("/api/conversas/{GRUPO}/mensagens/SEM/recibos"))
        .await;
    assert_eq!(
        (r.status, r.texto().trim()),
        (200, r#"{"recibos":[]}"#),
        "sem recibos"
    );

    ambiente.base.relogio.definir(100_000);
    for (id, em) in [("S1", 99_000), ("S0", 100_000 - 24 * 3600 - 1)] {
        ambiente.base.salvar(Mensagem {
            conversa: "status@broadcast".to_owned(),
            ..recebida("status@broadcast", id, MARCOS, em)
        });
    }
    let r = ambiente.get("/api/status").await;
    let corpo = r.json();
    assert!(
        r.status == 200
            && corpo["contatos"].as_array().map(Vec::len) == Some(1)
            && corpo["contatos"][0]["jid"] == MARCOS
            && corpo["contatos"][0]["mensagens"].as_array().map(Vec::len) == Some(1)
            && corpo["contatos"][0]["mensagens"][0]["id"] == "S1",
        "status das últimas 24 horas: {r:?}"
    );

    ambiente
        .base
        .historico
        .salvar_conversa(&Conversa {
            jid: "1@newsletter".to_owned(),
            nome: "Canal".to_owned(),
            ..Conversa::default()
        })
        .expect("canal");
    let r = ambiente.get("/api/canais").await;
    let corpo = r.json();
    assert!(
        r.status == 200 && corpo["conversas"][0]["jid"] == "1@newsletter",
        "canais: {r:?}"
    );
}

#[tokio::test]
async fn rota_desconhecida_responde_404() {
    let ambiente = AmbienteRotas::novo();

    let r = ambiente.get("/api/nada").await;
    assert_eq!(
        (r.status, r.texto(), r.cabecalho("content-type")),
        (
            404,
            "404 page not found\n".to_owned(),
            "text/plain; charset=utf-8"
        ),
        "o 404 padrão em texto"
    );
    assert_eq!(ambiente.get("/").await.status, 404, "a página saiu");
    assert_eq!(ambiente.get("/entrar").await.status, 404, "a entrada saiu");
    assert_eq!(ambiente.post("/entrada", "{}").await.status, 404);
    assert_eq!(ambiente.post("/api/estado", "{}").await.status, 405);
}
