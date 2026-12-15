//! A mídia do pedido assumido e o envio de arquivo pela ponte: os caminhos de sucesso e os
//! limites.

use axum::body::{Body, Bytes};
use axum::http::Request;
use sha2::{Digest, Sha256};
use waproto::protobuf::{Message as _, MessageField};
use waproto::whatsapp as wa;

use zap_historico::Mensagem;
use zap_motor_contrato::{ErroMotor, MidiaEnviada};

use super::AmbienteAgente;
use crate::apoio::{DownloadFalso, politica};

const CLIENTE: &str = "5511999999999@s.whatsapp.net";

/// O limite da mídia e do arquivo: 100 MB.
const LIMITE: usize = 100 << 20;

/// Um MB de zeros, para montar corpos grandes sem guardá-los.
static MEGA: [u8; 1 << 20] = [0; 1 << 20];

/// O documento do cliente com o tamanho declarado, gravado e assumido por `gateway-1` (seq 1).
fn documento_assumido(a: &AmbienteAgente, declarado: u64) {
    let mut documento = wa::message::DocumentMessage::default();
    documento.direct_path = Some("/v/documento".to_owned());
    documento.mimetype = Some("application/pdf".to_owned());
    documento.file_length = Some(declarado);
    documento.file_sha256 = Some(vec![3; 32]);
    documento.file_enc_sha256 = Some(vec![7; 32]);
    documento.media_key = Some(vec![9; 32]);
    let mut bruto = wa::Message::default();
    bruto.document_message = MessageField::some(documento);
    let h = &a.base.historico;
    let p = politica(&[CLIENTE]);
    h.salvar_mensagem_nova(
        &Mensagem {
            conversa: CLIENTE.to_owned(),
            remetente: CLIENTE.to_owned(),
            id: "DOC".to_owned(),
            tipo: "documento".to_owned(),
            em: 1000,
            bruto: bruto.encode_to_vec(),
            ..Mensagem::default()
        },
        &p,
    )
    .expect("salvar documento");
    h.assumir_agente(&p, 1, "gateway-1").expect("assumir");
}

#[tokio::test]
async fn midia_do_pedido_assumido_sai_como_anexo() {
    let a = AmbienteAgente::novo();
    a.autorizar(&[CLIENTE]);
    let dados = b"%PDF-1.7 conteudo".to_vec();
    let mut documento = wa::message::DocumentMessage::default();
    documento.direct_path = Some("/v/documento".to_owned());
    documento.mimetype = Some("application/pdf".to_owned());
    documento.file_name = Some("pasta/relatório final.pdf".to_owned());
    documento.file_length = Some(dados.len() as u64);
    documento.file_sha256 = Some(Sha256::digest(&dados).to_vec());
    documento.file_enc_sha256 = Some(vec![7; 32]);
    documento.media_key = Some(vec![9; 32]);
    let mut bruto = wa::Message::default();
    bruto.document_message = MessageField::some(documento);
    let h = &a.base.historico;
    let p = politica(&[CLIENTE]);
    h.salvar_mensagem_nova(
        &Mensagem {
            conversa: CLIENTE.to_owned(),
            remetente: CLIENTE.to_owned(),
            id: "DOC".to_owned(),
            tipo: "documento".to_owned(),
            em: 1000,
            bruto: bruto.encode_to_vec(),
            ..Mensagem::default()
        },
        &p,
    )
    .expect("salvar documento");
    h.assumir_agente(&p, 1, "gateway-1").expect("assumir");
    a.base
        .motor
        .programar("baixar_midia", DownloadFalso::grava(&dados));

    let r = a.get("/agente/midia?seq=1&gateway=gateway-1").await;

    assert_eq!(r.status, 200, "{r:?}");
    assert_eq!(r.corpo, dados);
    assert_eq!(r.cabecalho("content-type"), "application/pdf");
    assert_eq!(
        r.cabecalho("content-disposition"),
        "attachment; filename*=utf-8''relat%C3%B3rio%20final.pdf"
    );
    assert_eq!(r.cabecalho("content-length"), dados.len().to_string());
    assert_eq!(r.cabecalho("cache-control"), "no-store");
    let outro = a.get("/agente/midia?seq=1&gateway=gateway-2").await;
    assert_eq!(outro.status, 403, "outro gateway baixou: {outro:?}");
}

#[tokio::test]
async fn arquivo_autorizado_sai_uma_vez_pela_chave() {
    let a = AmbienteAgente::novo();
    a.autorizar(&["5511999999999"]);
    a.base.motor.programar(
        "subir_midia",
        Ok::<_, ErroMotor>(MidiaEnviada {
            url: "https://mmg.whatsapp.net/v/enviado".to_owned(),
            direct_path: "/v/enviado".to_owned(),
            chave: [1; 32],
            sha256_cifrado: [2; 32],
            sha256: [3; 32],
            tamanho: 8,
            chave_em: 1,
        }),
    );
    let caminho = "/agente/arquivo?para=5511999999999%40s.whatsapp.net&chave=arquivo1&tipo=documento&mime=text%2Fplain&nome=pasta%2Fteste.txt";

    for tentativa in 0..2 {
        let r = a
            .pedir(crate::rotas::pedido(
                "POST",
                caminho,
                "application/octet-stream",
                b"conteudo".to_vec(),
            ))
            .await;
        assert_eq!(r.status, 200, "tentativa {tentativa}: {r:?}");
        assert_eq!(r.json()["id"], "NOVA1");
    }

    let enviadas = a.base.enviadas();
    assert_eq!(enviadas.len(), 1, "o arquivo saiu mais de uma vez");
    let documento = enviadas[0]
        .document_message
        .as_option()
        .expect("documento enviado");
    assert_eq!(documento.file_name.as_deref(), Some("teste.txt"));
    assert_eq!(documento.mimetype.as_deref(), Some("text/plain"));

    let r = a
        .pedir(crate::rotas::pedido(
            "POST",
            "/agente/arquivo?para=5511999999999%40s.whatsapp.net&chave=arquivo2&tipo=figurinha",
            "application/octet-stream",
            b"conteudo".to_vec(),
        ))
        .await;
    assert_eq!(r.status, 400, "{r:?}");
    assert_eq!(r.texto(), "{\"erro\":\"tipo de mídia inválido\"}\n");
}

#[tokio::test]
async fn midia_declarada_maior_que_o_limite_da_413_sem_baixar() {
    let a = AmbienteAgente::novo();
    a.autorizar(&[CLIENTE]);
    documento_assumido(&a, LIMITE as u64 + 1);

    let r = a.get("/agente/midia?seq=1&gateway=gateway-1").await;

    assert_eq!(r.status, 413, "{r:?}");
    assert_eq!(
        r.texto(),
        "{\"erro\":\"mídia ausente ou maior que 100 MB\"}\n"
    );
    assert!(a.base.chamadas("baixar_midia").is_empty(), "baixou");
}

#[tokio::test]
async fn midia_baixada_maior_que_o_limite_da_413() {
    let a = AmbienteAgente::novo();
    a.autorizar(&[CLIENTE]);
    documento_assumido(&a, 10);
    a.base
        .motor
        .programar("baixar_midia", DownloadFalso::grava(&vec![0; LIMITE + 1]));

    let r = a.get("/agente/midia?seq=1&gateway=gateway-1").await;

    assert_eq!(r.status, 413, "{r:?}");
    assert_eq!(r.texto(), "{\"erro\":\"arquivo maior que 100 MB\"}\n");
}

#[tokio::test]
async fn arquivo_maior_que_o_limite_ou_vazio_da_413_sem_enviar() {
    let a = AmbienteAgente::novo();
    a.autorizar(&["5511999999999"]);
    let caminho = "/agente/arquivo?para=5511999999999%40s.whatsapp.net&chave=grande&tipo=documento&nome=a.bin";
    let declarado = Request::builder()
        .method("POST")
        .uri(caminho)
        .header("content-length", (LIMITE + 1).to_string())
        .body(Body::from("pouco"))
        .expect("pedido");
    let pedacos =
        (0..=LIMITE / MEGA.len()).map(|_| Ok::<_, std::io::Error>(Bytes::from_static(&MEGA)));
    let corpo_grande = Request::builder()
        .method("POST")
        .uri(caminho)
        .body(Body::from_stream(futures_util::stream::iter(pedacos)))
        .expect("pedido");
    let vazio = Request::builder()
        .method("POST")
        .uri(caminho)
        .body(Body::empty())
        .expect("pedido");

    let mut respostas = Vec::new();
    for (caso, pedido) in [
        ("Content-Length", declarado),
        ("corpo grande", corpo_grande),
        ("corpo vazio", vazio),
    ] {
        let r = a.pedir(pedido).await;
        respostas.push((caso, r.status, r.texto()));
    }

    let esperado = |caso, erro| (caso, 413, format!("{{\"erro\":\"{erro}\"}}\n"));
    assert_eq!(
        respostas,
        [
            esperado("Content-Length", "arquivo maior que 100 MB"),
            esperado("corpo grande", "arquivo vazio ou maior que 100 MB"),
            esperado("corpo vazio", "arquivo vazio ou maior que 100 MB"),
        ]
    );
    assert_eq!(a.envios(), 0, "enviou arquivo fora do limite");
    assert!(
        a.base.chamadas("subir_midia").is_empty(),
        "subiu arquivo fora do limite"
    );
}
