//! Mídia e fotos pela API: a foto, as rotas da mídia, o envio pela rota (com o MIME na query),
//! a mídia que nunca vira página ou script e as fotos do grupo e do perfil, que só aceitam
//! imagem.

use axum::body::Body;
use axum::http::Request;
use waproto::protobuf::{Message as _, MessageField};
use waproto::whatsapp as wa;

use zap_historico::Mensagem;
use zap_motor_contrato::{ErroMotor, MidiaEnviada};

use super::AmbienteRotas;
use crate::apoio::{DownloadFalso, GRUPO, MARCOS};

/// Documento recebido com o tipo e o nome dados; `hash` distingue o arquivo no cache.
fn documento(ambiente: &AmbienteRotas, id: &str, mime: &str, nome: &str, hash: u8) {
    let mut doc = wa::message::DocumentMessage::default();
    doc.mimetype = Some(mime.to_owned());
    doc.file_name = Some(nome.to_owned());
    doc.direct_path = Some(format!("/v/{id}"));
    doc.file_enc_sha256 = Some(vec![hash; 32]);
    doc.media_key = Some(vec![1; 32]);
    doc.jpeg_thumbnail = Some(b"\xff\xd8\xff\xe0miniatura".to_vec());
    let mut mensagem = wa::Message::default();
    mensagem.document_message = MessageField::some(doc);
    salvar(ambiente, id, "documento", &mensagem);
}

/// Imagem recebida com a miniatura dada.
fn imagem(ambiente: &AmbienteRotas, id: &str, miniatura: &[u8], hash: u8) {
    let mut img = wa::message::ImageMessage::default();
    img.mimetype = Some("image/jpeg".to_owned());
    img.direct_path = Some(format!("/v/{id}"));
    img.file_enc_sha256 = Some(vec![hash; 32]);
    img.media_key = Some(vec![1; 32]);
    img.jpeg_thumbnail = Some(miniatura.to_vec());
    let mut mensagem = wa::Message::default();
    mensagem.image_message = MessageField::some(img);
    salvar(ambiente, id, "imagem", &mensagem);
}

fn salvar(ambiente: &AmbienteRotas, id: &str, tipo: &str, mensagem: &wa::Message) {
    ambiente.base.salvar(Mensagem {
        conversa: GRUPO.to_owned(),
        id: id.to_owned(),
        remetente: MARCOS.to_owned(),
        em: 1,
        tipo: tipo.to_owned(),
        bruto: mensagem.encode_to_vec(),
        ..Mensagem::default()
    });
}

fn subida() -> MidiaEnviada {
    MidiaEnviada {
        url: "https://mmg.whatsapp.net/v/enviado".to_owned(),
        direct_path: "/v/enviado".to_owned(),
        chave: [1; 32],
        sha256_cifrado: [2; 32],
        sha256: [3; 32],
        tamanho: 8,
        chave_em: 1,
    }
}

fn midia(id: &str) -> String {
    format!("/api/conversas/{GRUPO}/mensagens/{id}/midia")
}

#[tokio::test]
async fn rota_foto() {
    let ambiente = AmbienteRotas::novo();
    let foto = format!("/api/conversas/{GRUPO}/foto");
    ambiente
        .base
        .historico
        .definir_foto(GRUPO, "", 1000)
        .expect("sem foto");

    let r = ambiente.get(&foto).await;
    assert_eq!(
        (r.status, r.texto(), r.cabecalho("cache-control")),
        (404, "sem foto\n".to_owned(), "private, max-age=3600"),
        "sem foto"
    );

    std::fs::create_dir_all(ambiente.pasta.join("fotos")).expect("pasta das fotos");
    std::fs::write(ambiente.pasta.join("fotos").join("F1.jpg"), b"\xff\xd8jpg").expect("foto");
    ambiente
        .base
        .historico
        .definir_foto(GRUPO, "F1", 1000)
        .expect("foto");
    let r = ambiente.get(&format!("{foto}?v=F1")).await;
    assert_eq!(r.status, 200, "{r:?}");
    assert_eq!(r.corpo, b"\xff\xd8jpg");
    assert_eq!(r.cabecalho("content-type"), "image/jpeg");
    assert_eq!(r.cabecalho("cache-control"), "private, max-age=604800");

    let r = ambiente
        .get("/api/conversas/120363000000000077@g.us/foto")
        .await;
    assert_eq!(
        (r.status, r.texto(), r.cabecalho("cache-control")),
        (404, "foto sendo buscada\n".to_owned(), "no-store"),
        "foto ainda não buscada"
    );
}

#[tokio::test]
async fn rota_de_midia() {
    let ambiente = AmbienteRotas::novo();
    documento(&ambiente, "M1", "application/pdf", "nota fiscal.pdf", 0xaa);
    imagem(&ambiente, "velha", b"", 0xbb);
    ambiente
        .base
        .salvar(crate::acoes::recebida(GRUPO, "sem", MARCOS, 2));
    ambiente
        .motor()
        .programar("baixar_midia", DownloadFalso::grava(b"0123456789"));

    let r = ambiente.get(&midia("M1")).await;
    assert_eq!(r.status, 200, "{r:?}");
    assert_eq!(r.corpo, b"0123456789");
    assert_eq!(r.cabecalho("content-type"), "application/pdf");
    assert_eq!(
        r.cabecalho("cache-control"),
        "private, max-age=31536000, immutable"
    );
    assert_eq!(r.cabecalho("accept-ranges"), "bytes");
    assert_eq!(r.cabecalho("content-disposition"), "", "PDF é exibido");

    let parcial = ambiente
        .pedir(
            Request::get(midia("M1"))
                .header("range", "bytes=2-4")
                .body(Body::empty())
                .expect("pedido"),
        )
        .await;
    assert_eq!(
        (parcial.status, parcial.corpo.as_slice()),
        (206, b"234".as_slice()),
        "Range (áudio e vídeo)"
    );
    assert_eq!(parcial.cabecalho("content-range"), "bytes 2-4/10");
    let fora = ambiente
        .pedir(
            Request::get(midia("M1"))
                .header("range", "bytes=20-")
                .body(Body::empty())
                .expect("pedido"),
        )
        .await;
    assert_eq!(fora.status, 416, "Range fora do arquivo");

    let r = ambiente.get(&format!("{}?baixar=1", midia("M1"))).await;
    assert_eq!(
        r.cabecalho("content-disposition"),
        "attachment; filename*=UTF-8''nota%20fiscal.pdf",
        "baixar"
    );

    ambiente.motor().programar(
        "baixar_midia",
        DownloadFalso::falha(ErroMotor::MidiaVencida),
    );
    let r = ambiente.get(&midia("velha")).await;
    assert_eq!(
        (r.status, r.texto()),
        (410, "{\"erro\":\"Mídia indisponível\"}\n".to_owned()),
        "vencida"
    );
    let r = ambiente.get(&midia("sem")).await;
    assert_eq!(
        (r.status, r.texto()),
        (404, "{\"erro\":\"mensagem sem mídia\"}\n".to_owned()),
        "sem mídia"
    );
    ambiente.motor().programar(
        "baixar_midia",
        DownloadFalso::falha(ErroMotor::Motor("CDN fora".to_owned())),
    );
    documento(&ambiente, "M2", "application/pdf", "b.pdf", 0xcc);
    let r = ambiente.get(&midia("M2")).await;
    assert_eq!(
        (r.status, r.texto()),
        (
            502,
            "{\"erro\":\"não foi possível baixar a mídia\"}\n".to_owned()
        ),
        "falha do download"
    );

    let r = ambiente
        .get(&format!("/api/conversas/{GRUPO}/mensagens/M1/miniatura"))
        .await;
    assert_eq!(
        (r.status, r.cabecalho("content-type")),
        (200, "image/jpeg"),
        "miniatura"
    );
    assert_eq!(r.corpo, b"\xff\xd8\xff\xe0miniatura");
    let r = ambiente
        .get(&format!("/api/conversas/{GRUPO}/mensagens/sem/miniatura"))
        .await;
    assert_eq!(r.status, 404, "sem miniatura: {r:?}");
    let r = ambiente
        .get(&format!("/api/conversas/{GRUPO}/mensagens/M1/previa"))
        .await;
    assert_eq!(r.status, 404, "prévia do que não é vídeo: {r:?}");
}

#[tokio::test]
async fn rota_midia_nunca_vira_pagina_ou_script() {
    let ambiente = AmbienteRotas::novo();
    for (n, (id, mime)) in [
        ("html", "text/html"),
        ("js", "text/javascript"),
        ("svg", "image/svg+xml"),
        ("quebrado", "não é tipo"),
    ]
    .into_iter()
    .enumerate()
    {
        documento(&ambiente, id, mime, "", u8::try_from(n).expect("n") + 1);
        ambiente.motor().programar(
            "baixar_midia",
            DownloadFalso::grava(b"<script>alert(1)</script>"),
        );
        let r = ambiente.get(&midia(id)).await;
        assert_eq!(r.status, 200, "{id}: {r:?}");
        assert_eq!(
            (
                r.cabecalho("content-type"),
                r.cabecalho("content-disposition")
            ),
            (
                "application/octet-stream",
                "attachment; filename*=UTF-8''arquivo"
            ),
            "{id}: tipo perigoso vira download"
        );
        assert_eq!(
            r.cabecalho("content-security-policy"),
            "sandbox; default-src 'none'",
            "{id}"
        );
    }
    imagem(
        &ambiente,
        "foto",
        b"<html><script>alert(1)</script></html>",
        9,
    );
    ambiente
        .motor()
        .programar("baixar_midia", DownloadFalso::grava(b"\xff\xd8jpeg"));
    let r = ambiente.get(&midia("foto")).await;
    assert_eq!(r.cabecalho("content-type"), "image/jpeg", "foto normal");
    let r = ambiente
        .get(&format!("/api/conversas/{GRUPO}/mensagens/foto/miniatura"))
        .await;
    assert_eq!(r.status, 404, "miniatura que não é imagem: {r:?}");
}

#[tokio::test]
async fn rota_enviar_midia() {
    let ambiente = AmbienteRotas::novo();
    ambiente
        .base
        .salvar(crate::acoes::recebida(GRUPO, "Q1", MARCOS, 1));
    ambiente
        .motor()
        .programar("subir_midia", Ok::<_, ErroMotor>(subida()));

    let r = ambiente
        .enviar(
            "POST",
            &format!(
                "/api/conversas/{GRUPO}/midia?tipo=documento&nome=nota%20fiscal.pdf&legenda=segue&citaId=Q1"
            ),
            "application/pdf",
            b"%PDF-1.7".to_vec(),
        )
        .await;

    assert_eq!(r.status, 200, "{r:?}");
    assert_eq!(r.json()["tipo"], "documento");
    let enviada = ambiente.base.enviadas().pop().expect("enviada");
    let doc = enviada.document_message.as_option().expect("documento");
    assert_eq!(doc.file_name.as_deref(), Some("nota fiscal.pdf"));
    assert_eq!(doc.caption.as_deref(), Some("segue"));
    assert_eq!(doc.mimetype.as_deref(), Some("application/pdf"));
    assert_eq!(
        doc.context_info
            .as_option()
            .and_then(|c| c.stanza_id.as_deref()),
        Some("Q1")
    );
    assert!(ambiente.base.chamadas("subir_midia")[0].contains("Documento"));
}

#[tokio::test]
async fn rota_enviar_midia_com_mime_na_query() {
    let ambiente = AmbienteRotas::novo();
    ambiente
        .motor()
        .programar("subir_midia", Ok::<_, ErroMotor>(subida()));

    let r = ambiente
        .enviar(
            "POST",
            &format!("/api/conversas/{GRUPO}/midia?tipo=documento&nome=log.txt&mime=text%2Fplain"),
            "application/octet-stream",
            b"linha".to_vec(),
        )
        .await;

    assert_eq!(r.status, 200, "{r:?}");
    let enviada = ambiente.base.enviadas().pop().expect("enviada");
    assert_eq!(
        enviada
            .document_message
            .as_option()
            .and_then(|d| d.mimetype.as_deref()),
        Some("text/plain")
    );
}

#[tokio::test]
async fn rota_enviar_midia_grande_demais() {
    let ambiente = AmbienteRotas::novo();

    let r = ambiente
        .enviar(
            "POST",
            &format!("/api/conversas/{GRUPO}/midia?tipo=documento&nome=a.bin"),
            "application/octet-stream",
            vec![0; (100 << 20) + 1],
        )
        .await;

    assert_eq!(
        (r.status, r.texto()),
        (
            413,
            "{\"erro\":\"arquivo grande demais (máximo de 100 MB)\"}\n".to_owned()
        )
    );
    assert!(ambiente.base.chamadas("subir_midia").is_empty());
}

#[tokio::test]
async fn rota_foto_do_grupo_so_aceita_imagem() {
    let ambiente = AmbienteRotas::novo();
    ambiente
        .motor()
        .programar("definir_foto", Ok::<_, ErroMotor>("999".to_owned()));
    let foto = format!("/api/conversas/{GRUPO}/grupo/foto");
    let png = b"\x89PNG\r\n\x1a\n0000000000000".to_vec();

    let r = ambiente
        .enviar("POST", &foto, "application/octet-stream", png.clone())
        .await;
    assert_eq!((r.status, r.texto().trim()), (200, r#"{"ok":true}"#));
    let pedidos = ambiente.base.chamadas("definir_foto");
    assert_eq!(pedidos.len(), 1, "{pedidos:?}");
    assert!(pedidos[0].contains("120363000000000001"), "{pedidos:?}");

    let r = ambiente
        .enviar(
            "POST",
            &foto,
            "application/octet-stream",
            "<html>não é imagem</html>".into(),
        )
        .await;
    assert_eq!(
        (r.status, r.texto()),
        (400, "{\"erro\":\"escolha uma imagem\"}\n".to_owned())
    );
    let r = ambiente
        .enviar(
            "POST",
            &foto,
            "application/octet-stream",
            vec![b'G'; (20 << 20) + 1],
        )
        .await;
    assert_eq!(
        (r.status, r.texto()),
        (
            413,
            "{\"erro\":\"imagem grande demais (máximo de 20 MB)\"}\n".to_owned()
        )
    );
    assert_eq!(ambiente.base.chamadas("definir_foto").len(), 1);
}

#[tokio::test]
async fn rota_foto_do_perfil_so_aceita_imagem() {
    let ambiente = AmbienteRotas::novo();
    ambiente
        .motor()
        .programar("definir_foto", Ok::<_, ErroMotor>("999".to_owned()));
    let jpeg = b"\xff\xd8\xff\xe0\x00\x10JFIF\x00000000000".to_vec();

    let r = ambiente
        .enviar("POST", "/api/perfil/foto", "application/octet-stream", jpeg)
        .await;
    assert_eq!((r.status, r.texto().trim()), (200, r#"{"ok":true}"#));
    assert_eq!(ambiente.base.chamadas("definir_foto").len(), 1);

    let r = ambiente
        .enviar(
            "POST",
            "/api/perfil/foto",
            "application/octet-stream",
            "<html>não é imagem</html>".into(),
        )
        .await;
    assert_eq!(r.status, 400, "deveria recusar o que não é imagem: {r:?}");
    assert_eq!(ambiente.base.chamadas("definir_foto").len(), 1);
}
