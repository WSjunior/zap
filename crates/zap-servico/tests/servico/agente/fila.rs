//! As rotas da fila (configuração, início, estado e conclusão) e as garantias do envio
//! idempotente: a reserva incerta antes do envio e a chave disputada.

use std::sync::{Arc, Mutex};

use serde_json::json;
use zap_historico::Mensagem;
use zap_servico::Conta;

use super::AmbienteAgente;
use crate::apoio::{DONO_AGENTE, GRUPO_AGENTE, politica};

const CLIENTE: &str = "5511999999999@s.whatsapp.net";

/// Um pedido do cliente autorizado, gravado como mensagem nova (seq 1 no banco vazio).
fn pedido(a: &AmbienteAgente) {
    a.base
        .historico
        .salvar_mensagem_nova(
            &Mensagem {
                conversa: CLIENTE.to_owned(),
                remetente: CLIENTE.to_owned(),
                id: "P1".to_owned(),
                tipo: "texto".to_owned(),
                texto: "pedido".to_owned(),
                em: 1000,
                ..Mensagem::default()
            },
            &politica(&[CLIENTE]),
        )
        .expect("salvar pedido");
}

/// A conta de agente com o [`CLIENTE`] autorizado.
fn ambiente() -> AmbienteAgente {
    let a = AmbienteAgente::novo();
    a.autorizar(&[CLIENTE]);
    a
}

#[tokio::test]
async fn reserva_incerta_ja_gravada_quando_o_motor_recebe_o_envio() {
    let a = ambiente();
    let (historico, vistas) = (Arc::clone(&a.base.historico), Arc::new(Mutex::new(None)));
    let anotar = Arc::clone(&vistas);
    a.base.motor.ao_chamar("enviar", move || {
        let estado = historico.estado_agente().expect("estado no envio");
        *anotar.lock().expect("trava") = Some(estado.respostas_incertas);
    });

    let r = a
        .post(
            "/agente/enviar",
            r#"{"chave":"reservada","para":"5511999999999@s.whatsapp.net","texto":"oi"}"#,
        )
        .await;

    assert_eq!(r.status, 200, "{r:?}");
    assert_eq!(
        *vistas.lock().expect("trava"),
        Some(1),
        "o motor recebeu o envio antes da reserva incerta"
    );
    let estado = a.base.historico.estado_agente().expect("estado");
    assert_eq!(
        estado.respostas_incertas, 0,
        "a confirmação não foi gravada"
    );
}

#[tokio::test]
async fn duas_chamadas_simultaneas_com_a_mesma_chave_enviam_uma_vez() {
    let a = ambiente();
    let corpo = r#"{"chave":"disputada","para":"5511999999999@s.whatsapp.net","texto":"oi"}"#;

    let (primeira, segunda) = tokio::join!(
        a.post("/agente/enviar", corpo),
        a.post("/agente/enviar", corpo)
    );

    assert_eq!(a.envios(), 1, "a mesma chave enviou duas vezes");
    let mut status = [primeira.status, segunda.status];
    status.sort_unstable();
    assert!(
        status == [200, 200] || status == [200, 409],
        "{primeira:?} / {segunda:?}"
    );
}

#[tokio::test]
async fn configuracao_devolve_a_politica_do_conta_toml() {
    let a = ambiente();

    let r = a.get("/agente/configuracao").await;

    assert_eq!(r.status, 200, "{r:?}");
    assert_eq!(r.cabecalho("cache-control"), "no-store");
    assert_eq!(
        r.json(),
        json!({
            "dono": DONO_AGENTE,
            "autorizados": [DONO_AGENTE, CLIENTE],
            "grupos": [GRUPO_AGENTE],
        })
    );
}

#[tokio::test]
async fn conta_sem_conta_toml_nega_a_fila_com_503() {
    let a = ambiente();
    pedido(&a);
    a.desmarcar();

    for (metodo, caminho, corpo) in [
        ("GET", "/agente/configuracao", ""),
        ("GET", "/agente/pendentes", ""),
        ("POST", "/agente/assumir", r#"{"seq":1,"gateway":"g"}"#),
    ] {
        let r = if metodo == "GET" {
            a.get(caminho).await
        } else {
            a.post(caminho, corpo).await
        };
        assert_eq!(r.status, 503, "{caminho}: {r:?}");
        assert_eq!(
            r.texto(),
            "{\"erro\":\"configuração da conta de agente indisponível\"}\n"
        );
    }
    let r = a
        .post(
            "/agente/enviar",
            r#"{"chave":"sem-conta","para":"5511999999999@s.whatsapp.net","texto":"oi"}"#,
        )
        .await;
    assert_eq!(r.status, 403, "{r:?}");
    assert_eq!(a.envios(), 0);
}

#[tokio::test]
async fn conta_principal_nao_tem_as_rotas_da_ponte() {
    let mut a = ambiente();
    a.remontar(&Conta::principal());

    for caminho in ["/agente/configuracao", "/agente/pendentes", "/conta"] {
        let r = a.get(caminho).await;
        assert_eq!(r.status, 404, "{caminho}: {r:?}");
    }
}

#[tokio::test]
async fn iniciar_marca_como_incerto_o_pedido_de_outro_gateway() {
    let a = ambiente();
    pedido(&a);
    a.base
        .historico
        .assumir_agente(&politica(&[CLIENTE]), 1, "gateway-velho")
        .expect("assumir");

    let r = a
        .post("/agente/iniciar", r#"{"gateway":"gateway-novo"}"#)
        .await;

    assert_eq!(r.status, 200, "{r:?}");
    assert_eq!(r.texto(), "{\"ok\":true}\n");
    let estado = a.base.historico.estado_agente().expect("estado");
    assert_eq!(estado.contagens.get("incerto"), Some(&1), "{estado:?}");
}

#[tokio::test]
async fn iniciar_guarda_o_nome_do_agente_e_recusa_o_longo_demais() {
    let a = ambiente();

    let r = a
        .post("/agente/iniciar", r#"{"gateway":"g","nome":"Assistente"}"#)
        .await;
    assert_eq!(r.status, 200, "{r:?}");
    let longo = format!(r#"{{"gateway":"g","nome":"{}"}}"#, "x".repeat(41));
    let r = a.post("/agente/iniciar", &longo).await;
    assert_eq!(r.status, 400, "{r:?}");
    assert_eq!(r.texto(), "{\"erro\":\"nome do agente longo demais\"}\n");

    let r = a
        .post(
            "/agente/enviar",
            r#"{"chave":"nomeado","para":"5511999999999@s.whatsapp.net","texto":"oi"}"#,
        )
        .await;
    assert_eq!(r.status, 200, "{r:?}");
    let envios = a
        .base
        .historico
        .consultar("SELECT agente FROM envios", 10)
        .expect("envios");
    assert_eq!(
        envios.linhas,
        vec![vec!["Assistente".to_owned()]],
        "o envio não levou o nome do agente (o longo não pode trocá-lo)"
    );
}

#[tokio::test]
async fn estado_grava_quando_o_gateway_foi_visto_e_o_erro() {
    let a = ambiente();

    let r = a
        .post("/agente/estado", r#"{"erro":"modelo indisponível"}"#)
        .await;

    assert_eq!(r.status, 200, "{r:?}");
    let estado = a.base.historico.estado_agente().expect("estado");
    assert_eq!(estado.agente_visto, "1000");
    assert_eq!(estado.agente_erro, "modelo indisponível");
}

#[tokio::test]
async fn concluir_so_pelo_gateway_que_assumiu_e_com_estado_valido() {
    let a = ambiente();
    pedido(&a);
    a.base
        .historico
        .assumir_agente(&politica(&[CLIENTE]), 1, "gateway")
        .expect("assumir");

    for corpo in [
        r#"{"seq":1,"gateway":"outro","estado":"concluida","erro":""}"#,
        r#"{"seq":1,"gateway":"gateway","estado":"inventado","erro":""}"#,
    ] {
        let r = a.post("/agente/concluir", corpo).await;
        assert_eq!(r.status, 409, "{corpo}: {r:?}");
    }
    let r = a
        .post(
            "/agente/concluir",
            r#"{"seq":1,"gateway":"gateway","estado":"concluida","erro":""}"#,
        )
        .await;

    assert_eq!(r.status, 200, "{r:?}");
    let estado = a.base.historico.estado_agente().expect("estado");
    assert_eq!(estado.contagens.get("concluida"), Some(&1), "{estado:?}");
}

#[tokio::test]
async fn cursor_de_pendencias_invalido_da_400() {
    let a = AmbienteAgente::novo();

    for cursor in ["abc", "-1"] {
        let r = a.get(&format!("/agente/pendentes?depois={cursor}")).await;
        assert_eq!(r.status, 400, "{cursor}: {r:?}");
        assert_eq!(r.texto(), "{\"erro\":\"cursor de pendências inválido\"}\n");
    }
}
