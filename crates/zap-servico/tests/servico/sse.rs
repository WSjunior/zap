//! O fluxo de eventos (SSE) pelo roteador em memória: a ida e volta dos eventos, o ping, o
//! assinante lento, o aviso da última aba fechada e o pedido de abrir a janela.

use std::time::Duration;

use axum::body::Body;
use axum::http::Request;
use http_body_util::BodyExt as _;

use zap_api::{Evento, Foco, SoJid};
use zap_servico::Assinatura;

use crate::apoio::GRUPO;
use crate::rotas::AmbienteRotas;

/// Teto da espera por um quadro que já deveria ter chegado.
const TETO: Duration = Duration::from_secs(5);

/// O próximo pedaço do fluxo, em texto; `None` quando o fluxo terminou.
async fn quadro(corpo: &mut Body) -> Option<String> {
    let quadro = tokio::time::timeout(TETO, corpo.frame())
        .await
        .expect("quadro do fluxo")?
        .expect("quadro sem erro");
    let dados = quadro.into_data().expect("quadro de dados");
    Some(String::from_utf8(dados.to_vec()).expect("SSE em UTF-8"))
}

async fn abrir(ambiente: &AmbienteRotas, caminho: &str) -> Body {
    let resposta = ambiente
        .abrir(Request::get(caminho).body(Body::empty()).expect("pedido"))
        .await;
    assert_eq!(resposta.status(), 200);
    let cabecalhos = resposta.headers();
    assert_eq!(cabecalhos["content-type"], "text/event-stream");
    assert_eq!(cabecalhos["cache-control"], "no-store");
    assert_eq!(cabecalhos["x-accel-buffering"], "no");
    let mut corpo = resposta.into_body();
    assert_eq!(quadro(&mut corpo).await.as_deref(), Some(": conectado\n\n"));
    corpo
}

#[tokio::test]
async fn sse_ida_e_volta() {
    let ambiente = AmbienteRotas::novo();
    for caminho in ["/api/eventos", "/eventos"] {
        let mut corpo = abrir(&ambiente, caminho).await;

        ambiente
            .base
            .servico
            .eventos()
            .publicar(Evento::Conversa(SoJid {
                jid: "g@g.us".to_owned(),
            }));

        assert_eq!(
            quadro(&mut corpo).await.as_deref(),
            Some("event: conversa\ndata: {\"jid\":\"g@g.us\"}\n\n"),
            "{caminho}"
        );
    }
}

#[tokio::test]
async fn sse_eventos_e_abrir() {
    let ambiente = AmbienteRotas::novo();
    let mut corpo = abrir(&ambiente, "/eventos").await;

    let r = ambiente
        .post("/abrir", &format!(r#"{{"conversa":"{GRUPO}"}}"#))
        .await;

    assert_eq!((r.status, r.texto().trim()), (200, r#"{"ok":true}"#));
    assert_eq!(
        quadro(&mut corpo).await,
        Some(format!("event: abrir\ndata: {{\"jid\":\"{GRUPO}\"}}\n\n"))
    );
    for corpo in ["{}", r#"{"conversa":"#] {
        let r = ambiente.post("/abrir", corpo).await;
        assert_eq!(
            (r.status, r.texto()),
            (400, "{\"erro\":\"informe a conversa\"}\n".to_owned())
        );
    }
}

#[tokio::test(start_paused = true)]
async fn sse_ping_a_cada_25_segundos() {
    let ambiente = AmbienteRotas::novo();
    let mut corpo = abrir(&ambiente, "/api/eventos").await;

    let antes = tokio::time::timeout(Duration::from_secs(24), corpo.frame()).await;
    assert!(antes.is_err(), "ping antes dos 25 s");
    assert_eq!(quadro(&mut corpo).await.as_deref(), Some(": ping\n\n"));
    let antes = tokio::time::timeout(Duration::from_secs(24), corpo.frame()).await;
    assert!(antes.is_err(), "o segundo ping vem 25 s depois do primeiro");
    assert_eq!(quadro(&mut corpo).await.as_deref(), Some(": ping\n\n"));
}

#[tokio::test]
async fn sse_assinante_lento_e_desligado() {
    let ambiente = AmbienteRotas::novo();
    let mut corpo = abrir(&ambiente, "/api/eventos").await;

    for n in 0..300 {
        ambiente
            .base
            .servico
            .eventos()
            .publicar(Evento::Conversa(SoJid {
                jid: format!("{n}@g.us"),
            }));
    }

    let mut eventos = 0;
    while let Some(texto) = quadro(&mut corpo).await {
        assert!(texto.starts_with("event: conversa\n"), "{texto:?}");
        eventos += 1;
    }
    assert_eq!(
        eventos, 256,
        "entrega o buffer e fecha o fluxo para a aba reconectar"
    );
}

/// Os eventos de foco publicados até agora, sem esperar.
fn focos(eventos: &mut Assinatura) -> Vec<(String, bool)> {
    let mut focos = Vec::new();
    while let Some(evento) = eventos.tentar_receber() {
        if let Evento::Foco(Foco { conversa, focada }) = evento.as_ref() {
            focos.push((conversa.clone(), *focada));
        }
    }
    focos
}

#[tokio::test]
async fn sse_ultima_aba_fechada_avisa() {
    let ambiente = AmbienteRotas::novo();
    let mut eventos = ambiente.base.servico.eventos().assinar(100);
    let primeira = abrir(&ambiente, "/api/eventos").await;
    let segunda = abrir(&ambiente, "/api/eventos").await;
    let tray = abrir(&ambiente, "/eventos").await;
    let r = ambiente
        .post(
            "/api/foco",
            &format!(r#"{{"conversa":"{GRUPO}","focada":true}}"#),
        )
        .await;
    assert_eq!(r.status, 200);
    assert_eq!(focos(&mut eventos), [(GRUPO.to_owned(), true)]);
    presenca(&ambiente, 1).await;

    drop(primeira);
    assert_eq!(focos(&mut eventos), [], "com outra aba aberta não avisa");
    drop(tray);
    assert_eq!(
        focos(&mut eventos),
        [],
        "o fluxo do tray não conta como aba"
    );
    drop(segunda);

    assert_eq!(
        focos(&mut eventos),
        [(String::new(), false)],
        "ao fechar a última aba zera o foco"
    );
    assert_eq!(presenca(&ambiente, 2).await, ["Disponivel", "Indisponivel"]);
}

/// As chamadas ao `definir_presenca` do motor, esperando chegarem `quantas` (o foco manda a
/// presença numa tarefa própria).
async fn presenca(ambiente: &AmbienteRotas, quantas: usize) -> Vec<String> {
    tokio::time::timeout(TETO, async {
        loop {
            let chamadas = ambiente.base.chamadas("definir_presenca");
            if chamadas.len() >= quantas {
                return chamadas;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{quantas} chamada(s) ao definir_presenca"))
}
