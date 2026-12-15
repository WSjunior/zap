//! As rotas do socket pelo roteador em memória: envio, estatísticas, status, lida, modo anônimo
//! e a foto de perfil dos agentes.

use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;

use zap_api::PedidoEnvio;
use zap_motor_contrato::{ConsultaFoto, ErroMotor, EventoMotor, InfoFoto, MidiaEnviada};
use zap_servico::{Conta, Papel, PerfilAgentes};

use super::{AmbienteRotas, DownloadDeFoto};
use crate::acoes::AmbienteAcoes;
use crate::apoio::{GRUPO, LID_PROPRIO, MARCOS, TELEFONE_PROPRIO};

fn agentes() -> AmbienteRotas {
    AmbienteRotas::sobre(
        AmbienteAcoes::novo(),
        Conta::nova("agentes", Papel::Agente),
        |api, _, _| api,
    )
}

fn json(pedido: &PedidoEnvio) -> String {
    serde_json::to_string(pedido).expect("pedido em JSON")
}

#[tokio::test]
async fn socket_rejeita_tipo_desconhecido() {
    let ambiente = agentes();

    let r = ambiente
        .post(
            "/enviar",
            r#"{"para":"5511999999999@s.whatsapp.net","texto":"Aviso","tipo":"inexistente"}"#,
        )
        .await;

    assert_eq!(
        (r.status, r.texto()),
        (400, "{\"erro\":\"pedido de envio inválido\"}\n".to_owned())
    );
    assert_eq!(r.cabecalho("content-type"), "application/json");
    for corpo in [
        r#"{"para":"5511999999999","texto":"x","tipo":"aprovacao"}"#,
        r#"{"para":"5511999999999","texto":"x","origem":"outra"}"#,
        r#"{"para":"","texto":"x"}"#,
        r#"{"para":"5511999999999","texto":""}"#,
    ] {
        let r = ambiente.post("/enviar", corpo).await;
        assert_eq!(r.status, 400, "{corpo}: {r:?}");
    }
    let r = ambiente.post("/enviar", r#"{"para":"#).await;
    assert!(
        r.status == 400 && r.texto().starts_with(r#"{"erro":"pedido inválido: "#),
        "{r:?}"
    );
    assert!(ambiente.base.enviadas().is_empty());
}

#[tokio::test]
async fn socket_estatisticas_e_contatos_indisponiveis_na_pessoal() {
    let ambiente = AmbienteRotas::novo();

    let r = ambiente.get("/estatisticas").await;
    assert_eq!(
        (r.status, r.texto()),
        (
            503,
            "{\"erro\":\"estatísticas indisponíveis\"}\n".to_owned()
        )
    );
    let r = ambiente.get("/contatos?q=ana").await;
    assert_eq!(
        (r.status, r.texto()),
        (503, "{\"erro\":\"contatos indisponíveis\"}\n".to_owned())
    );

    let agentes = agentes();
    let r = agentes.get("/estatisticas").await;
    assert_eq!(r.status, 200, "{r:?}");
    assert_eq!(r.json()["hoje"]["enviados"], 0, "{r:?}");
    let r = agentes.get("/contatos?q=ana").await;
    assert_eq!((r.status, r.texto().trim()), (200, r#"{"contatos":[]}"#));
}

#[tokio::test]
async fn socket_repassa_arquivo_do_aviso_com_legenda_opcional() {
    let ambiente = agentes();
    ambiente.motor().programar(
        "subir_midia",
        Ok::<_, ErroMotor>(MidiaEnviada {
            url: "https://mmg.whatsapp.net/v/enviado".to_owned(),
            direct_path: "/v/enviado".to_owned(),
            chave: [1; 32],
            sha256_cifrado: [2; 32],
            sha256: [3; 32],
            tamanho: 10,
            chave_em: 1,
        }),
    );
    let video = b"\x00\x00\x00\x18ftypmp42 conte\xc3\xbado do v\xc3\xaddeo".to_vec();

    let r = ambiente
        .post(
            "/enviar",
            &json(&PedidoEnvio {
                para: "5511999999999".to_owned(),
                tipo: "video".to_owned(),
                origem: "aviso".to_owned(),
                arquivo: STANDARD.encode(&video),
                mime: "video/mp4".to_owned(),
                nome: "demo.mp4".to_owned(),
                ..PedidoEnvio::default()
            }),
        )
        .await;

    assert_eq!(r.status, 200, "vídeo sem legenda: {r:?}");
    assert_eq!(r.json()["id"], "NOVA1");
    assert_eq!(r.json()["em"], "1969-12-31T21:16:40-03:00");
    let enviada = ambiente.base.enviadas().pop().expect("enviada");
    let v = enviada.video_message.as_option().expect("vídeo");
    assert_eq!(v.mimetype.as_deref(), Some("video/mp4"));
    assert!(ambiente.base.chamadas("subir_midia")[0].contains("Video"));
}

#[tokio::test]
async fn socket_recusa_midia_sem_arquivo() {
    let ambiente = agentes();

    for tipo in ["video", "imagem", "documento", "audio"] {
        let r = ambiente
            .post(
                "/enviar",
                &json(&PedidoEnvio {
                    para: "5511999999999".to_owned(),
                    texto: "legenda".to_owned(),
                    tipo: tipo.to_owned(),
                    origem: "aviso".to_owned(),
                    ..PedidoEnvio::default()
                }),
            )
            .await;
        assert_eq!(r.status, 400, "{tipo} sem arquivo: {r:?}");
    }
    assert!(
        ambiente.base.chamadas("enviar").is_empty(),
        "pedido inválido chegou ao motor"
    );
}

#[tokio::test]
async fn socket_envio_da_pessoal_so_de_texto() {
    let ambiente = AmbienteRotas::novo();

    let r = ambiente
        .post(
            "/enviar",
            r#"{"para":"120363000000000001@g.us","texto":"oi"}"#,
        )
        .await;
    assert_eq!(
        (r.status, r.texto().trim()),
        (200, r#"{"id":"NOVA1","em":"1969-12-31T21:16:40-03:00"}"#)
    );
    let r = ambiente
        .post(
            "/enviar",
            r#"{"para":"120363000000000001@g.us","texto":"Pizza?","tipo":"enquete","opcoes":["a","b"]}"#,
        )
        .await;
    assert_eq!(
        (r.status, r.texto()),
        (
            400,
            "{\"erro\":\"envio de enquete indisponível\"}\n".to_owned()
        )
    );
    ambiente.motor().programar(
        "enviar",
        Err::<zap_motor_contrato::ResultadoEnvio, _>(ErroMotor::Motor("sem conexão".to_owned())),
    );
    let r = ambiente
        .post(
            "/enviar",
            r#"{"para":"120363000000000001@g.us","texto":"oi"}"#,
        )
        .await;
    assert_eq!(r.status, 502, "{r:?}");
}

#[tokio::test]
async fn socket_status_lida_e_modo_anonimo() {
    let ambiente = AmbienteRotas::novo();

    let r = ambiente.get("/status").await;
    let status = |sincronizado: bool| {
        format!(
            r#"{{"conectado":true,"sincronizado":{sincronizado},"jid":"{TELEFONE_PROPRIO}","lid":"{LID_PROPRIO}"}}"#
        )
    };
    assert_eq!((r.status, r.texto().trim()), (200, status(false).as_str()));
    ambiente
        .base
        .gravador
        .tratar(EventoMotor::SincronizacaoOfflineConcluida { quantidade: 0 })
        .await;
    let r = ambiente.get("/status").await;
    assert_eq!((r.status, r.texto().trim()), (200, status(true).as_str()));

    ambiente
        .base
        .salvar(crate::acoes::recebida(GRUPO, "A1", MARCOS, 1));
    let r = ambiente
        .post("/lida", &format!(r#"{{"conversa":"{GRUPO}"}}"#))
        .await;
    assert_eq!((r.status, r.texto().trim()), (200, r#"{"ok":true}"#));
    assert!(
        ambiente
            .base
            .chamadas("marcar_lidas")
            .last()
            .is_some_and(|c| c.contains("120363000000000001")),
        "lida chegou ao motor"
    );
    for corpo in ["{}", r#"{"conversa":"#] {
        let r = ambiente.post("/lida", corpo).await;
        assert_eq!(
            (r.status, r.texto()),
            (400, "{\"erro\":\"informe a conversa\"}\n".to_owned())
        );
    }

    let r = ambiente.post("/anonimo", r#"{"ligado":true}"#).await;
    assert_eq!(
        (r.status, r.texto().trim()),
        (200, r#"{"ligado":true}"#),
        "ligar"
    );
    let r = ambiente.get("/anonimo").await;
    assert_eq!(
        (r.status, r.texto().trim()),
        (200, r#"{"ligado":true}"#),
        "ler ligado"
    );
    let r = ambiente.post("/anonimo", r#"{"ligado":false}"#).await;
    assert_eq!(
        (r.status, r.texto().trim()),
        (200, r#"{"ligado":false}"#),
        "desligar"
    );
    assert!(!ambiente.base.acoes.modo_anonimo());
    let r = ambiente.post("/anonimo", "{}").await;
    assert_eq!(
        (r.status, r.texto()),
        (400, "{\"erro\":\"informe ligado\"}\n".to_owned())
    );
}

#[tokio::test]
async fn socket_perfil_somente_com_a_foto_dos_agentes() {
    let sem = AmbienteRotas::novo();
    let r = sem.get("/perfil/foto").await;
    assert_eq!(r.status, 404, "sem o perfil: {r:?}");

    let ambiente = AmbienteRotas::sobre(
        AmbienteAcoes::novo(),
        Conta::nova("agentes", Papel::Agente),
        |api, base, raiz| {
            api.com_perfil(
                PerfilAgentes::novo(base.servico.clone(), raiz.join("perfil-backups"))
                    .com_baixador(Arc::new(DownloadDeFoto)),
            )
        },
    );
    ambiente.motor().programar(
        "buscar_foto",
        Err::<ConsultaFoto, _>(ErroMotor::FotoNaoDefinida),
    );
    let r = ambiente.get("/perfil/foto").await;
    assert_eq!((r.status, r.corpo.len()), (404, 0), "sem foto: {r:?}");

    ambiente.motor().programar(
        "buscar_foto",
        Ok::<_, ErroMotor>(ConsultaFoto::Encontrada(InfoFoto {
            id: "F9".to_owned(),
            url: "https://pps.whatsapp.net/f9".to_owned(),
            direct_path: None,
        })),
    );
    let r = ambiente.get("/perfil/foto").await;
    assert_eq!(r.status, 200, "{r:?}");
    assert_eq!(r.corpo, b"\xff\xd8\xff\xe0foto");
    assert_eq!(r.cabecalho("content-type"), "image/jpeg");
    assert_eq!(r.cabecalho("x-profile-picture-id"), "F9");

    ambiente.motor().programar(
        "buscar_foto",
        Err::<ConsultaFoto, _>(ErroMotor::Motor("fora".to_owned())),
    );
    let r = ambiente.get("/perfil/foto").await;
    assert_eq!(r.status, 502, "{r:?}");

    let r = ambiente
        .enviar("PUT", "/perfil/foto", "image/jpeg", vec![0; (2 << 20) + 1])
        .await;
    assert_eq!(
        (r.status, r.texto()),
        (400, "foto excede 2 MB\n".to_owned())
    );
    let r = ambiente
        .enviar("PUT", "/perfil/foto", "image/jpeg", b"nada".to_vec())
        .await;
    assert_eq!(
        (r.status, r.texto()),
        (
            400,
            "JPEG quadrado de 96 a 640 pixels obrigatório\n".to_owned()
        )
    );
    assert!(ambiente.base.chamadas("definir_foto").is_empty());
}

/// O envio com chave da conta dos agentes, para o número dos testes.
fn com_chave(chave: &str, texto: &str) -> String {
    format!(r#"{{"para":"5511999999999","texto":"{texto}","chave":"{chave}"}}"#)
}

#[tokio::test]
async fn socket_envio_com_chave_sai_uma_vez_so() {
    let ambiente = agentes();

    let r = ambiente.post("/enviar", &com_chave("aviso:1", "oi")).await;
    assert_eq!(
        (r.status, r.texto().trim()),
        (
            200,
            r#"{"id":"NOVA1","em":"1969-12-31T21:16:40-03:00","estado":"enviada","repetida":false}"#
        )
    );
    let r = ambiente.post("/enviar", &com_chave("aviso:1", "oi")).await;
    assert_eq!(
        (r.status, r.texto().trim()),
        (
            200,
            r#"{"id":"NOVA1","em":"1969-12-31T21:16:40-03:00","estado":"enviada","repetida":true}"#
        )
    );
    let r = ambiente
        .post("/enviar", &com_chave("aviso:1", "outro"))
        .await;
    assert_eq!(r.status, 409, "a mesma chave com outro texto: {r:?}");
    assert_eq!(ambiente.base.enviadas().len(), 1);

    let r = ambiente.post("/enviar", &com_chave("aviso:2", "oi")).await;
    assert_eq!(r.json()["repetida"], false, "outra chave envia: {r:?}");
    assert_eq!(ambiente.base.enviadas().len(), 2);

    let longa = "x".repeat(201);
    let r = ambiente.post("/enviar", &com_chave(&longa, "oi")).await;
    assert_eq!(r.status, 400, "{r:?}");
}

#[tokio::test]
async fn socket_envio_com_chave_incerto_nao_repete() {
    let ambiente = agentes();
    ambiente.motor().programar(
        "enviar",
        Err::<zap_motor_contrato::ResultadoEnvio, _>(ErroMotor::Motor("caiu".to_owned())),
    );

    let r = ambiente.post("/enviar", &com_chave("aviso:1", "oi")).await;
    assert_eq!(r.status, 502, "{r:?}");
    let r = ambiente.post("/enviar", &com_chave("aviso:1", "oi")).await;
    assert_eq!(
        (r.status, r.texto().trim()),
        (
            200,
            r#"{"id":"","em":"","estado":"incerta","repetida":true}"#
        )
    );
    assert_eq!(ambiente.base.chamadas("enviar").len(), 1);
}

#[tokio::test]
async fn socket_falha_certa_libera_a_chave() {
    let ambiente = agentes();
    ambiente.motor().programar(
        "enviar",
        Err::<zap_motor_contrato::ResultadoEnvio, _>(ErroMotor::NumeroSemWhatsApp),
    );

    let r = ambiente.post("/enviar", &com_chave("aviso:1", "oi")).await;
    assert_eq!(r.status, 400, "{r:?}");
    let r = ambiente.post("/enviar", &com_chave("aviso:1", "oi")).await;
    assert_eq!(
        (r.status, &r.json()["estado"], &r.json()["repetida"]),
        (200, &"enviada".into(), &false.into()),
        "{r:?}"
    );
}

#[tokio::test]
async fn socket_envio_com_chave_da_pessoal_leva_as_mencoes() {
    let ambiente = AmbienteRotas::novo();

    let r = ambiente
        .post(
            "/enviar",
            r#"{"para":"120363000000000001@g.us","texto":"oi @5511999999999","mencoes":["5511999999999@s.whatsapp.net"],"chave":"a"}"#,
        )
        .await;

    assert_eq!((r.status, &r.json()["id"]), (200, &"NOVA1".into()), "{r:?}");
    let enviada = ambiente.base.enviadas().pop().expect("enviada");
    let texto = enviada.extended_text_message.as_option().expect("texto");
    let contexto = texto.context_info.as_option().expect("contexto");
    assert_eq!(contexto.mentioned_jid, ["5511999999999@s.whatsapp.net"]);
}
