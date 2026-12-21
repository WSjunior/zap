//! A fila, o envio idempotente e a mídia dos pedidos.

use std::sync::Arc;

use axum::body::{Body, Bytes};
use axum::http::Request;

use zap_historico::Mensagem;
use zap_motor_contrato::{ErroMotor, ResultadoEnvio};

use super::{AmbienteAgente, CONTA_AGENTE};
use crate::apoio::{TELEFONE_PROPRIO, jid, politica, texto};

const CLIENTE: &str = "5511999999999@s.whatsapp.net";

/// Pedido de texto do cliente, gravado como mensagem nova (entra na fila do agente).
fn pedido_do_cliente(id: &str, em: i64) -> Mensagem {
    Mensagem {
        conversa: CLIENTE.to_owned(),
        remetente: CLIENTE.to_owned(),
        id: id.to_owned(),
        tipo: "texto".to_owned(),
        texto: "pedido".to_owned(),
        em,
        ..Mensagem::default()
    }
}

#[tokio::test]
async fn pendencias_paginadas_nao_escondem_comando_apos_cem_mensagens() {
    let a = AmbienteAgente::novo();
    a.autorizar(&[CLIENTE]);
    for n in 1..=101 {
        a.base
            .historico
            .salvar_mensagem_nova(
                &pedido_do_cliente(&n.to_string(), 100),
                &politica(&[CLIENTE]),
            )
            .expect("salvar pedido");
    }

    let r = a.get("/agente/pendentes?depois=100").await;

    assert_eq!(r.status, 200, "{r:?}");
    let entradas = r.json();
    let ids: Vec<&str> = entradas
        .as_array()
        .expect("lista de entradas")
        .iter()
        .map(|e| e["id"].as_str().expect("id"))
        .collect();
    assert_eq!(
        ids,
        ["101"],
        "a página seguinte não alcançou a mensagem 101"
    );
}

#[tokio::test]
async fn revogacao_durante_upload_impede_envio_do_arquivo() {
    let a = AmbienteAgente::novo();
    a.autorizar(&["5511999999999"]);
    let raiz = a.raiz();
    // O primeiro pedaço do corpo revoga a permissão antes de ser entregue.
    let corpo = futures_util::stream::once(async move {
        zap_sock::gravar_conta(&raiz, CONTA_AGENTE, &politica(&[])).expect("revogar");
        Ok::<_, std::io::Error>(Bytes::from_static(b"arquivo"))
    });
    let pedido = Request::builder()
        .method("POST")
        .uri("/agente/arquivo?para=5511999999999%40s.whatsapp.net&chave=arquivo1&tipo=documento&nome=teste.txt")
        .body(Body::from_stream(corpo))
        .expect("pedido");

    let r = a.pedir(pedido).await;

    assert_eq!(r.status, 403, "{r:?}");
    assert_eq!(a.envios(), 0, "permissão revogada durante o upload enviou");
}

#[tokio::test]
async fn ponte_recusa_envio_para_quem_nao_pode_conversar_com_o_agente() {
    let a = AmbienteAgente::novo();
    a.autorizar(&["5511999999999"]);

    let r = a
        .post(
            "/agente/enviar",
            r#"{"chave":"resposta-1","para":"5511888888888@s.whatsapp.net","texto":"oi"}"#,
        )
        .await;

    assert_eq!(r.status, 403, "{r:?}");
    assert_eq!(
        r.texto(),
        "{\"erro\":\"destino não autorizado para o agente\"}\n"
    );
    assert_eq!(a.envios(), 0);
}

#[tokio::test]
async fn ponte_nao_baixa_midia_sem_pedido_assumido_e_autorizado() {
    let a = AmbienteAgente::novo();

    let r = a.get("/agente/midia?seq=1&gateway=outro").await;

    assert_eq!(r.status, 403, "{r:?}");
    assert_eq!(r.texto(), "{\"erro\":\"mídia não autorizada\"}\n");
    assert!(a.base.chamadas("baixar_midia").is_empty(), "baixou a mídia");
}

#[tokio::test]
async fn ponte_nao_repete_resposta_apos_perder_confirmacao() {
    let a = AmbienteAgente::novo();
    a.autorizar(&["5511999999999"]);
    a.base.motor.programar(
        "enviar",
        Ok::<_, ErroMotor>(ResultadoEnvio {
            id: "R1".to_owned(),
            para: jid(CLIENTE),
            remetente: jid(TELEFONE_PROPRIO),
            mensagem: Arc::new(texto("oi")),
        }),
    );

    for tentativa in 0..2 {
        let r = a
            .post(
                "/agente/enviar",
                r#"{"chave":"resposta-1","para":"5511999999999@s.whatsapp.net","texto":"oi"}"#,
            )
            .await;
        assert_eq!(r.status, 200, "tentativa {tentativa}: {r:?}");
        // 1000 s, o relógio do ambiente, em São Paulo.
        assert_eq!(
            r.texto(),
            "{\"id\":\"R1\",\"em\":\"1969-12-31T21:16:40-03:00\"}\n"
        );
        assert_eq!(r.cabecalho("cache-control"), "no-store");
    }
    assert_eq!(a.envios(), 1, "a resposta foi enviada mais de uma vez");
}

#[tokio::test]
async fn resposta_incerta_permanece_identificavel_no_painel() {
    let a = AmbienteAgente::novo();
    a.autorizar(&["5511999999999"]);
    a.base.motor.programar(
        "enviar",
        Err::<ResultadoEnvio, _>(ErroMotor::Motor("confirmação perdida".to_owned())),
    );

    let r = a
        .post(
            "/agente/enviar",
            r#"{"chave":"resposta-incerta","para":"5511999999999@s.whatsapp.net","texto":"Resultado importante"}"#,
        )
        .await;

    assert_eq!(r.status, 502, "{r:?}");
    let estado = a.base.historico.estado_agente().expect("estado");
    assert_eq!(estado.respostas_incertas, 1);
    let ocorrencia = estado
        .ocorrencias
        .iter()
        .find(|o| o.identidade == "resposta-incerta")
        .expect("resposta incerta oculta no painel");
    assert!(
        ocorrencia.erro.contains("confirmação perdida"),
        "{ocorrencia:?}"
    );
    assert!(
        ocorrencia.descricao.contains("Resultado importante"),
        "{ocorrencia:?}"
    );
}

/// A recusa que com certeza não deixou a mensagem sair fica como falha, não como incerta; responde
/// 400, como o `/enviar`, e a mesma chave não envia de novo.
#[tokio::test]
async fn falha_que_nao_saiu_nao_conta_como_incerta_nem_repete() {
    let a = AmbienteAgente::novo();
    a.autorizar(&["5511999999999"]);
    a.base.motor.programar(
        "enviar",
        Err::<ResultadoEnvio, _>(ErroMotor::NumeroSemWhatsApp),
    );
    let corpo = r#"{"chave":"resposta-falha","para":"5511999999999@s.whatsapp.net","texto":"oi"}"#;

    let primeira = a.post("/agente/enviar", corpo).await;
    let segunda = a.post("/agente/enviar", corpo).await;

    assert_eq!(primeira.status, 400, "{primeira:?}");
    assert_eq!(
        primeira.texto(),
        "{\"erro\":\"este número não tem WhatsApp\"}\n"
    );
    assert_eq!(segunda.status, 409, "{segunda:?}");
    assert_eq!(
        segunda.texto(),
        "{\"erro\":\"resultado do envio incerto ou falho; confira antes de repetir\"}\n"
    );
    assert_eq!(a.envios(), 1);
    let estado = a.base.historico.estado_agente().expect("estado");
    assert_eq!(estado.respostas_incertas, 0);
    // A falha continua visível no painel, com o erro e o texto da resposta.
    let ocorrencia = estado
        .ocorrencias
        .iter()
        .find(|o| o.origem == "Resposta" && o.identidade == "resposta-falha")
        .unwrap_or_else(|| panic!("a falha sumiu do painel: {estado:?}"));
    assert_eq!(ocorrencia.erro, "este número não tem WhatsApp");
    assert_eq!(ocorrencia.destino, CLIENTE);
    assert!(ocorrencia.descricao.contains("oi"), "{ocorrencia:?}");
}

/// O nack do WhatsApp prova que a mensagem não saiu: a resposta fica como falha, com o código.
#[tokio::test]
async fn envio_recusado_pelo_whatsapp_fica_como_falha() {
    let a = AmbienteAgente::novo();
    a.autorizar(&["5511999999999"]);
    a.base.motor.programar(
        "enviar",
        Err::<ResultadoEnvio, _>(ErroMotor::EnvioRecusado("463".to_owned())),
    );

    let r = a
        .post(
            "/agente/enviar",
            r#"{"chave":"resposta-recusada","para":"5511999999999@s.whatsapp.net","texto":"oi"}"#,
        )
        .await;

    assert_eq!(r.status, 400, "{r:?}");
    assert_eq!(
        r.texto(),
        "{\"erro\":\"o WhatsApp recusou a mensagem: código 463\"}\n"
    );
    let estado = a.base.historico.estado_agente().expect("estado");
    assert_eq!(estado.respostas_incertas, 0, "{estado:?}");
    assert!(
        estado
            .ocorrencias
            .iter()
            .any(|o| o.identidade == "resposta-recusada" && o.erro.contains("463")),
        "{estado:?}"
    );
}

/// Sem conexão nada é pedido ao WhatsApp: o status diz que não saiu (503, não o 502 de quando pode
/// ter saído) e a resposta fica como falha.
#[tokio::test]
async fn envio_sem_conexao_nao_responde_como_se_pudesse_ter_saido() {
    let a = AmbienteAgente::novo();
    a.autorizar(&["5511999999999"]);
    for _ in 0..4 {
        a.base.motor.programar("conectado", false);
    }
    a.base.motor.programar("esperar_conexao", false);

    let r = a
        .post(
            "/agente/enviar",
            r#"{"chave":"sem-conexao","para":"5511999999999@s.whatsapp.net","texto":"oi"}"#,
        )
        .await;

    assert_eq!(r.status, 503, "{r:?}");
    assert_eq!(a.envios(), 0);
    let estado = a.base.historico.estado_agente().expect("estado");
    assert_eq!(estado.respostas_incertas, 0, "{estado:?}");
}

#[tokio::test]
async fn ponte_lista_pendencias_e_revalida_autorizacao_ao_assumir() {
    let a = AmbienteAgente::novo();
    a.autorizar(&["5511999999999"]);
    a.base
        .historico
        .salvar_mensagem_nova(
            &Mensagem {
                conversa: CLIENTE.to_owned(),
                id: "N1".to_owned(),
                em: 100,
                tipo: "texto".to_owned(),
                texto: "olá".to_owned(),
                ..Mensagem::default()
            },
            &politica(&[CLIENTE]),
        )
        .expect("salvar pedido");

    let r = a.get("/agente/pendentes").await;
    assert_eq!(r.status, 200, "{r:?}");
    assert_eq!(r.json()[0]["id"], "N1", "pendência não recuperável: {r:?}");

    a.autorizar(&[]);
    let r = a
        .post("/agente/assumir", r#"{"seq":1,"gateway":"gateway-1"}"#)
        .await;
    assert_eq!(r.status, 409, "remetente revogado ainda assumiu: {r:?}");
}
